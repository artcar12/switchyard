//! Reading `opencode.db` (R1 opencode.md §2, §6): opened read-only in place, never written.
//!
//! - With `-wal` and `-shm` present (opencode keeps both, even with no process running):
//!   `file:<db>?mode=ro&readonly_shm=1`. It takes short shared WAL read locks (`fcntl`, which
//!   write nothing); no transaction stays open between reads (every query here is its own
//!   statement). `readonly_shm` opens `-shm` read-only: a plain `mode=ro` reader rebuilds a stale
//!   wal-index *into* opencode's `-shm` (seen on the Mac after opencode had exited: the file's
//!   mtime moved), where this one builds it in its own memory.
//! - Otherwise: `mode=ro&immutable=1`, because a plain `mode=ro` open would create `-wal` and
//!   `-shm` next to someone else's store with some SQLite builds, and fail with others. Without
//!   `-shm` that ignores a `-wal`'s frames until `-shm` is back (never seen: opencode keeps it).
//!
//! The connection is reopened when the file is replaced or the mode changes.
//!
//! Only the columns and JSON fields the rules need are selected (`json_extract`), so tool outputs
//! never leave SQLite. `account`, `control_account` and `credential` are never touched.

use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Row};

use crate::providers::ProviderError;

/// How long a read waits on a lock (WAL readers rarely wait; recovery after a crash may).
const BUSY_TIMEOUT: Duration = Duration::from_millis(250);

pub(crate) fn sql_error(e: rusqlite::Error) -> ProviderError {
    ProviderError::Format(format!("opencode.db: {e}"))
}

/// An open read-only connection and what it was opened against.
pub(crate) struct Db {
    pub(crate) conn: Connection,
    dev: u64,
    ino: u64,
    immutable: bool,
}

/// A connection kept between reads, reopened when the file is replaced or `-wal`/`-shm` come or
/// go.
#[derive(Default)]
pub(crate) struct DbSlot {
    db: Option<Db>,
}

impl std::fmt::Debug for DbSlot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DbSlot")
            .field("open", &self.db.is_some())
            .finish()
    }
}

impl DbSlot {
    /// The connection to `path`, or `None` when there is no store (opencode not installed).
    pub(crate) fn get(&mut self, path: &Path) -> Result<Option<&Connection>, ProviderError> {
        let md = match std::fs::metadata(path) {
            Ok(md) => md,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.db = None;
                return Ok(None);
            }
            Err(e) => return Err(e.into()),
        };
        if !md.is_file() {
            self.db = None;
            return Ok(None);
        }
        let immutable = !(sibling(path, "-wal").exists() && sibling(path, "-shm").exists());
        let current = self
            .db
            .as_ref()
            .is_some_and(|d| d.dev == md.dev() && d.ino == md.ino() && d.immutable == immutable);
        if !current {
            self.db = None;
            let conn = open(path, immutable)?;
            self.db = Some(Db {
                conn,
                dev: md.dev(),
                ino: md.ino(),
                immutable,
            });
        }
        Ok(self.db.as_ref().map(|d| &d.conn))
    }
}

/// `<db>-wal`, `<db>-shm`.
fn sibling(db: &Path, suffix: &str) -> PathBuf {
    let mut s = db.as_os_str().to_owned();
    s.push(suffix);
    PathBuf::from(s)
}

/// Open `path` read-only (see the module docs).
pub(crate) fn open(path: &Path, immutable: bool) -> Result<Connection, ProviderError> {
    let mut uri = format!("file:{}?mode=ro", uri_path(path));
    uri.push_str(if immutable {
        "&immutable=1"
    } else {
        "&readonly_shm=1"
    });
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(uri, flags).map_err(sql_error)?;
    conn.busy_timeout(BUSY_TIMEOUT).map_err(sql_error)?;
    Ok(conn)
}

/// A path as a `file:` URI path: bytes outside the unreserved set and `/` are %-escaped, so `?`,
/// `#` and `%` in a directory name can't end the path or start a parameter.
fn uri_path(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt as _;
    let mut out = String::new();
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// An integer column, leniently: a JSON number stored as a real reads truncated; anything else
/// (text, null, a blob) is `None`.
fn int(row: &Row<'_>, i: usize) -> rusqlite::Result<Option<i64>> {
    Ok(match row.get_ref(i)? {
        ValueRef::Integer(v) => Some(v),
        #[allow(clippy::cast_possible_truncation)]
        ValueRef::Real(v) if v.is_finite() => Some(v as i64),
        _ => None,
    })
}

/// A text column, leniently: anything but text is `None`.
fn text(row: &Row<'_>, i: usize) -> rusqlite::Result<Option<String>> {
    Ok(match row.get_ref(i)? {
        ValueRef::Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
        _ => None,
    })
}

/// JSON truthiness as `json_extract` returns it (`true` is 1).
fn truthy(row: &Row<'_>, i: usize) -> rusqlite::Result<bool> {
    Ok(match row.get_ref(i)? {
        ValueRef::Integer(v) => v != 0,
        ValueRef::Real(v) => v != 0.0,
        ValueRef::Text(t) => !t.is_empty(),
        ValueRef::Null | ValueRef::Blob(_) => false,
    })
}

/// The `session` columns the provider uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Head {
    pub(crate) id: String,
    pub(crate) parent_id: Option<String>,
    pub(crate) directory: String,
    pub(crate) title: String,
    pub(crate) time_created: i64,
    pub(crate) time_updated: i64,
    pub(crate) time_compacting: Option<i64>,
    pub(crate) time_archived: Option<i64>,
}

const HEAD_COLS: &str = "id, parent_id, directory, title, time_created, time_updated, \
                         time_compacting, time_archived";

fn head(row: &Row<'_>) -> rusqlite::Result<Head> {
    Ok(Head {
        id: row.get(0)?,
        parent_id: text(row, 1)?,
        directory: text(row, 2)?.unwrap_or_default(),
        title: text(row, 3)?.unwrap_or_default(),
        time_created: int(row, 4)?.unwrap_or(0),
        time_updated: int(row, 5)?.unwrap_or(0),
        time_compacting: int(row, 6)?.filter(|&t| t != 0),
        time_archived: int(row, 7)?.filter(|&t| t != 0),
    })
}

/// Every session row (sub-agent sessions too).
pub(crate) fn heads(conn: &Connection) -> rusqlite::Result<Vec<Head>> {
    let mut st = conn.prepare_cached(&format!("SELECT {HEAD_COLS} FROM session"))?;
    st.query_map([], head)?.collect()
}

pub(crate) fn head_of(conn: &Connection, id: &str) -> rusqlite::Result<Option<Head>> {
    let mut st = conn.prepare_cached(&format!("SELECT {HEAD_COLS} FROM session WHERE id = ?1"))?;
    st.query_row([id], head).optional()
}

/// Sub-agent sessions of `id`.
pub(crate) fn children(conn: &Connection, id: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare_cached("SELECT id FROM session WHERE parent_id = ?1 ORDER BY id")?;
    st.query_map([id], |r| r.get(0))?.collect()
}

/// `event_sequence`: the change cursor, one row per session (R1 §5).
pub(crate) fn event_seqs(conn: &Connection) -> rusqlite::Result<Vec<(String, i64)>> {
    let mut st = conn.prepare_cached("SELECT aggregate_id, seq FROM event_sequence")?;
    st.query_map([], |r| Ok((r.get(0)?, int(r, 1)?.unwrap_or(-1))))?
        .collect()
}

/// The `message.data` fields the rules use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Msg {
    pub(crate) id: String,
    pub(crate) user: bool,
    /// `data.time.created`, else the row's `time_created`.
    pub(crate) created: i64,
    /// `data.time.completed`, when set and non-zero.
    pub(crate) completed: Option<i64>,
    pub(crate) finish: Option<String>,
    /// `data.parentID` (an assistant message's user message).
    pub(crate) parent: Option<String>,
    /// `data.error` is present (any value but null).
    pub(crate) error: bool,
    pub(crate) error_name: Option<String>,
    pub(crate) status_code: Option<i64>,
    pub(crate) error_message: Option<String>,
}

const MSG_COLS: &str = "id, json_extract(data, '$.role'), \
     coalesce(json_extract(data, '$.time.created'), time_created), \
     json_extract(data, '$.time.completed'), json_extract(data, '$.finish'), \
     json_extract(data, '$.parentID'), json_type(data, '$.error'), \
     json_extract(data, '$.error.name'), json_extract(data, '$.error.data.statusCode'), \
     json_extract(data, '$.error.data.message')";

fn msg(row: &Row<'_>) -> rusqlite::Result<Msg> {
    Ok(Msg {
        id: row.get(0)?,
        user: text(row, 1)?.as_deref() == Some("user"),
        created: int(row, 2)?.unwrap_or(0),
        completed: int(row, 3)?.filter(|&t| t != 0),
        finish: text(row, 4)?,
        parent: text(row, 5)?,
        error: text(row, 6)?.is_some_and(|t| t != "null"),
        error_name: text(row, 7)?,
        status_code: int(row, 8)?,
        error_message: text(row, 9)?,
    })
}

/// The last message of a session (by `time_created`, then id).
pub(crate) fn last_message(conn: &Connection, sid: &str) -> rusqlite::Result<Option<Msg>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {MSG_COLS} FROM message WHERE session_id = ?1 \
         ORDER BY time_created DESC, id DESC LIMIT 1"
    ))?;
    st.query_row([sid], msg).optional()
}

/// Every message of a session, oldest first.
pub(crate) fn messages(conn: &Connection, sid: &str) -> rusqlite::Result<Vec<Msg>> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {MSG_COLS} FROM message WHERE session_id = ?1 ORDER BY time_created, id"
    ))?;
    st.query_map([sid], msg)?.collect()
}

/// A session's messages newest first, each to `each` until it answers false.
pub(crate) fn messages_newest_first(
    conn: &Connection,
    sid: &str,
    mut each: impl FnMut(Msg) -> rusqlite::Result<bool>,
) -> rusqlite::Result<()> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT {MSG_COLS} FROM message WHERE session_id = ?1 \
         ORDER BY time_created DESC, id DESC"
    ))?;
    for m in st.query_map([sid], msg)? {
        if !each(m?)? {
            break;
        }
    }
    Ok(())
}

/// The `text` parts `texts` gives that hold a turn: not synthetic, not blank (blank as SQLite's
/// `trim` of ASCII whitespace sees it; Rust's `trim` also takes other whitespace, so a count can
/// be a little high).
const TURN_PARTS: &str = "json_extract(data, '$.type') = 'text' \
     AND typeof(json_extract(data, '$.text')) = 'text' \
     AND trim(json_extract(data, '$.text'), ' ' || char(9, 10, 11, 12, 13)) <> '' \
     AND NOT CASE typeof(json_extract(data, '$.synthetic')) \
       WHEN 'null' THEN 0 WHEN 'text' THEN json_extract(data, '$.synthetic') <> '' \
       ELSE json_extract(data, '$.synthetic') <> 0 END";

/// How many turns a session's messages hold (`TURN_PARTS`).
pub(crate) fn text_count(conn: &Connection, sid: &str) -> rusqlite::Result<usize> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT count(*) FROM part WHERE message_id IN \
         (SELECT id FROM message WHERE session_id = ?1) AND {TURN_PARTS}"
    ))?;
    let n: i64 = st.query_row([sid], |r| r.get(0))?;
    Ok(usize::try_from(n).unwrap_or(0))
}

/// How many turns one message holds (`TURN_PARTS`).
pub(crate) fn message_text_count(conn: &Connection, mid: &str) -> rusqlite::Result<usize> {
    let mut st = conn.prepare_cached(&format!(
        "SELECT count(*) FROM part WHERE message_id = ?1 AND {TURN_PARTS}"
    ))?;
    let n: i64 = st.query_row([mid], |r| r.get(0))?;
    Ok(usize::try_from(n).unwrap_or(0))
}

/// A `tool` part's state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolPart {
    pub(crate) tool: String,
    pub(crate) status: String,
    /// `state.time.start` (a `pending` part has none).
    pub(crate) start: Option<i64>,
    /// `state.metadata` is present and not null.
    pub(crate) metadata: bool,
    pub(crate) error: Option<String>,
}

/// The tool parts of a message, in id order.
pub(crate) fn tool_parts(conn: &Connection, mid: &str) -> rusqlite::Result<Vec<ToolPart>> {
    let mut st = conn.prepare_cached(
        "SELECT json_extract(data, '$.tool'), json_extract(data, '$.state.status'), \
         json_extract(data, '$.state.time.start'), json_type(data, '$.state.metadata'), \
         json_extract(data, '$.state.error') \
         FROM part WHERE message_id = ?1 AND json_extract(data, '$.type') = 'tool' ORDER BY id",
    )?;
    st.query_map([mid], |r| {
        Ok(ToolPart {
            tool: text(r, 0)?.unwrap_or_default(),
            status: text(r, 1)?.unwrap_or_default(),
            start: int(r, 2)?,
            metadata: text(r, 3)?.is_some_and(|t| t != "null"),
            error: text(r, 4)?,
        })
    })?
    .collect()
}

/// `texts` with each text's leading ASCII whitespace dropped and the rest cut to `chars`
/// characters in the store, so a huge part is never loaded whole.
pub(crate) fn texts_clipped(
    conn: &Connection,
    mid: &str,
    chars: usize,
) -> rusqlite::Result<Vec<(String, bool)>> {
    let mut st = conn.prepare_cached(
        "SELECT CASE WHEN typeof(json_extract(data, '$.text')) = 'text' THEN \
         substr(ltrim(json_extract(data, '$.text'), ' ' || char(9, 10, 11, 12, 13)), 1, ?2) END, \
         json_extract(data, '$.synthetic') \
         FROM part WHERE message_id = ?1 AND json_extract(data, '$.type') = 'text' ORDER BY id",
    )?;
    let chars = i64::try_from(chars).unwrap_or(i64::MAX);
    st.query_map(rusqlite::params![mid, chars], |r| {
        Ok((text(r, 0)?.unwrap_or_default(), truthy(r, 1)?))
    })?
    .collect()
}

/// The `text` parts of a message, in id order: (text, synthetic).
pub(crate) fn texts(conn: &Connection, mid: &str) -> rusqlite::Result<Vec<(String, bool)>> {
    let mut st = conn.prepare_cached(
        "SELECT json_extract(data, '$.text'), json_extract(data, '$.synthetic') \
         FROM part WHERE message_id = ?1 AND json_extract(data, '$.type') = 'text' ORDER BY id",
    )?;
    st.query_map([mid], |r| {
        Ok((text(r, 0)?.unwrap_or_default(), truthy(r, 1)?))
    })?
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uri_paths_escape_what_would_end_the_path() {
        assert_eq!(
            uri_path(Path::new("/a b/x?y#z%/é.db")),
            "/a%20b/x%3Fy%23z%25/%C3%A9.db"
        );
    }
}
