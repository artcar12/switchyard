//! Local storage (spec §3 Store): rusqlite `bundled`, one DB per machine (`DB_FILE` in the app
//! data dir). Phase 3 keeps the settings and the user meta (pins, done marks, tags, notes); phase 6
//! adds the session search index, FTS5 with the tokenizer `unicode61 tokenchars '-_'` (`search`,
//! migration 2). Per-project flips and topics come through further `MIGRATIONS` entries.
//!
//! - **Summaries** (phase 7): one row per project in `project_summary`: whether summaries are on
//!   (`summary_enabled`, off until turned on) and the last summary made, a `Topic` as JSON
//!   (`put_topic` replaces it).
//!
//! - **Schema version**: the `schema_version` table holds one row, the number of `MIGRATIONS`
//!   applied. `open` applies the missing ones in one transaction; a DB from a newer Switchyard
//!   (a higher version) is refused rather than written.
//! - **Settings**: one row per field, the value as JSON, read over `Settings::default()`. A field
//!   that is missing (added after the DB was written), unknown (dropped since) or no longer valid
//!   keeps its default, and the bad ones are logged, so one bad value can't reset the others.
//! - **User meta**: one row per (kind, ref); `tags` is a JSON array. A row is kept once written,
//!   also when every field is back to its default. `pinned_at` is when it was last pinned (null
//!   while unpinned), so other edits don't reorder the pins. A session's hold (SY-42, migration 6)
//!   is `held_at` (epoch ms, null when not held) and `hold_note`; `clear_resumed_holds` clears
//!   the holds of sessions that got a prompt after them.
//! - **Class flips**: one row per project key that has a per-project flip (spec §2
//!   Classification); clearing the flip deletes the row. The engine applies them over the base
//!   rule (`classify::Rules`) while there is no shared project-classes file; with the file, they
//!   are unused (the owner moves them into it with `switchyard classes migrate`) and kept; a UI
//!   flip of a project, written to the file, is mirrored here (personal stores a personal row,
//!   work deletes the row), so a later migration can't undo it. The CLI reads them read-only (`read_class_overrides`).
//!
//! - **Journal**: WAL with `synchronous = NORMAL` (see `from_conn`).
//!
//! The connection sits behind a mutex, so a `Store` can be shared between threads (the app's
//! command handlers). Errors are returned; the callers log them and fall back to the defaults
//! (`settings_or_default`), so a missing or unreadable DB never stops the app. Problems found on
//! reads are logged once per distinct line (`log_once`): the live view reads on every refresh.

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value};

use crate::classify::ClassFlips;
use crate::engine::Row;
use crate::model::{
    Class, MetaKind, ProviderId, Settings, Topic, UserMeta, parse_session_ref, session_ref,
};

mod search;

pub use search::{SEARCH_VERSION, SNIPPET_CLOSE, SNIPPET_OPEN, SearchSync, SyncReport};

/// The DB's file name in the app data dir.
pub const DB_FILE: &str = "switchyard.db";

/// The schema, one entry per version: entry `n` takes a DB from version `n` to `n + 1`. An entry
/// is never edited once a build has used it (a DB already at that version would never get the
/// change); a change is a new entry.
const MIGRATIONS: &[&str] = &[
    // 1: settings and user meta (phase 3).
    "CREATE TABLE settings (
         key   TEXT PRIMARY KEY,
         value TEXT NOT NULL
     ) WITHOUT ROWID;
     CREATE TABLE user_meta (
         kind    TEXT NOT NULL CHECK (kind IN ('project', 'session')),
         ref     TEXT NOT NULL,
         pinned  INTEGER NOT NULL DEFAULT 0,
         done    INTEGER NOT NULL DEFAULT 0,
         tags    TEXT NOT NULL DEFAULT '[]',
         note    TEXT NOT NULL DEFAULT '',
         updated INTEGER,
         pinned_at INTEGER,
         PRIMARY KEY (kind, ref)
     ) WITHOUT ROWID;
     CREATE INDEX user_meta_pinned ON user_meta (pinned) WHERE pinned;",
    // 2: the session search index (phase 6), as `search::SEARCH_DDL` was at search version 1,
    // and its state. From here on the search tables are derived data that `search` drops and
    // builds again when they are missing or older (see `search`), not migrated.
    "CREATE TABLE search_session (
         n            INTEGER PRIMARY KEY,
         provider     TEXT NOT NULL,
         id           TEXT NOT NULL,
         meta_hash    INTEGER NOT NULL,
         text_hash    INTEGER NOT NULL,
         account      TEXT NOT NULL,
         class        TEXT NOT NULL,
         last         INTEGER,
         title        TEXT,
         first_prompt TEXT,
         last_prompt  TEXT,
         project      TEXT,
         branch       TEXT,
         summary      TEXT,
         tags         TEXT,
         note         TEXT,
         project_tags TEXT,
         project_note TEXT,
         UNIQUE (provider, id)
     );
     CREATE INDEX search_session_id ON search_session (id);
     CREATE INDEX search_session_project ON search_session (project);
     CREATE VIRTUAL TABLE search_fts USING fts5 (
         title, first_prompt, last_prompt, project, branch, summary, tags, note, project_tags,
         project_note,
         content = 'search_session', content_rowid = 'n',
         tokenize = \"unicode61 tokenchars '-_'\"
     );
     CREATE TRIGGER search_session_ai AFTER INSERT ON search_session BEGIN
         INSERT INTO search_fts (rowid, title, first_prompt, last_prompt, project, branch, summary,
                                 tags, note, project_tags, project_note)
         VALUES (new.n, new.title, new.first_prompt, new.last_prompt, new.project, new.branch,
                 new.summary, new.tags, new.note, new.project_tags, new.project_note);
     END;
     CREATE TRIGGER search_session_ad AFTER DELETE ON search_session BEGIN
         INSERT INTO search_fts (search_fts, rowid, title, first_prompt, last_prompt, project,
                                 branch, summary, tags, note, project_tags, project_note)
         VALUES ('delete', old.n, old.title, old.first_prompt, old.last_prompt, old.project,
                 old.branch, old.summary, old.tags, old.note, old.project_tags, old.project_note);
     END;
     CREATE TRIGGER search_session_au
         AFTER UPDATE OF title, first_prompt, last_prompt, project, branch, summary, tags, note,
                         project_tags, project_note
         ON search_session BEGIN
         INSERT INTO search_fts (search_fts, rowid, title, first_prompt, last_prompt, project,
                                 branch, summary, tags, note, project_tags, project_note)
         VALUES ('delete', old.n, old.title, old.first_prompt, old.last_prompt, old.project,
                 old.branch, old.summary, old.tags, old.note, old.project_tags, old.project_note);
         INSERT INTO search_fts (rowid, title, first_prompt, last_prompt, project, branch, summary,
                                 tags, note, project_tags, project_note)
         VALUES (new.n, new.title, new.first_prompt, new.last_prompt, new.project, new.branch,
                 new.summary, new.tags, new.note, new.project_tags, new.project_note);
     END;
     CREATE TABLE search_state (
         key   TEXT PRIMARY KEY,
         value INTEGER NOT NULL
     ) WITHOUT ROWID;
     INSERT INTO search_state (key, value) VALUES ('version', 1);",
    // 3: the per-project class flip (phase 6, spec §2 Classification), by project key.
    "CREATE TABLE IF NOT EXISTS class_override (
         project TEXT PRIMARY KEY,
         class   TEXT NOT NULL CHECK (class IN ('work', 'personal')),
         updated INTEGER NOT NULL
     ) WITHOUT ROWID;",
    // 4 (phase 7): per project, whether summaries are on, and the last summary made (a `Topic`
    // as JSON, null until one is).
    "CREATE TABLE project_summary (
         key     TEXT PRIMARY KEY,
         enabled INTEGER NOT NULL DEFAULT 0,
         topic   TEXT
     ) WITHOUT ROWID;",
    // 5: drops `app_flag`, a table that interim SY-24 builds (never on main) made as their
    // migration 5, so a store one of them opened (at version 5) opens here too.
    "DROP TABLE IF EXISTS app_flag;",
    // 6 (SY-42): a session's hold, when it was set (epoch ms) and its note.
    "ALTER TABLE user_meta ADD COLUMN held_at INTEGER;
     ALTER TABLE user_meta ADD COLUMN hold_note TEXT;",
    // 7 (SY-44.2, plugins P1): session meta keyed `provider:id` (`plugins_migration` moves the
    // bare refs), and one-time steps a migration leaves for the app (`migration_state`).
    "CREATE TABLE migration_state (
         key   TEXT PRIMARY KEY,
         value TEXT NOT NULL
     ) WITHOUT ROWID;",
    // 8 (SY-44.3, plugins P2): the third-party plugin trust store (plugin design §10): per plugin
    // id, the folder approved and the hash of the permissions approved.
    "CREATE TABLE plugin_trust (
         id          TEXT PRIMARY KEY,
         dir         TEXT NOT NULL,
         hash        TEXT NOT NULL,
         approved_at INTEGER NOT NULL
     ) WITHOUT ROWID;",
];

/// The version migration 7 (plugins P1) brings a DB to; a DB below it is backed up first
/// (`PLUGINS_BACKUP`).
const PLUGINS_VERSION: i64 = 7;

/// The `migration_state` key keeping what the plugins migration did to the session refs
/// ("<moved> <copied> <bare>", `read_plugins_report`). Kept: `doctor` reports it.
const PLUGINS_REPORT: &str = "plugins_report";

/// The backup of a pre-plugins DB, next to it: `switchyard.db.pre-plugins` (plugin design §8).
pub const PLUGINS_BACKUP: &str = "pre-plugins";

/// The version migration 8 (plugins P2, the trust store) brings a DB to.
const P2_VERSION: i64 = 8;

/// The backup of a DB from before the P2 trust store, next to it: `switchyard.db.pre-p2` (plugin
/// design §8, §14 P2). Rolling back to P1 means restoring it by hand.
pub const P2_BACKUP: &str = "pre-p2";

/// The backups a migration takes first, by the version it brings a DB to: a DB below that
/// version (and not new) gets that backup, once, before it is migrated.
const BACKUPS: [(i64, &str); 2] = [(PLUGINS_VERSION, PLUGINS_BACKUP), (P2_VERSION, P2_BACKUP)];

/// The `migration_state` key the plugins migration sets on a store it moved (one from before
/// it): the app sets `summary_provider` in the config file to its value, then deletes it.
pub const SUMMARY_PROVIDER_MARKER: &str = "summary_provider";

/// The schema version this build writes.
pub const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

/// The `user_meta` columns `meta_at` reads, in its order.
const META_COLUMNS: &str = "pinned, done, tags, note, updated, held_at, hold_note";

/// How long a write waits for another connection's lock before failing.
const BUSY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

#[derive(Debug)]
pub enum StoreError {
    Sqlite(rusqlite::Error),
    Io(std::io::Error),
    /// The DB was written by a newer Switchyard.
    Newer {
        found: i64,
        known: i64,
    },
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Sqlite(e) => write!(f, "sqlite: {e}"),
            StoreError::Io(e) => write!(f, "i/o error: {e}"),
            StoreError::Newer { found, known } => write!(
                f,
                "schema version {found} is newer than this build's {known}; not touching it"
            ),
        }
    }
}

impl StoreError {
    /// Another connection holds the lock past `BUSY_TIMEOUT` (SQLite's busy or locked).
    pub fn is_busy(&self) -> bool {
        matches!(
            self,
            StoreError::Sqlite(rusqlite::Error::SqliteFailure(e, _))
                if matches!(e.code, rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    }

    /// Whether the store couldn't be opened or written for want of access: read-only, a denied
    /// permission, or a file SQLite couldn't open (a sandbox that doesn't allow the data dir).
    pub fn is_access(&self) -> bool {
        match self {
            StoreError::Sqlite(rusqlite::Error::SqliteFailure(e, _)) => matches!(
                e.code,
                rusqlite::ErrorCode::ReadOnly
                    | rusqlite::ErrorCode::PermissionDenied
                    | rusqlite::ErrorCode::CannotOpen
            ),
            StoreError::Io(e) => matches!(
                e.kind(),
                std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
            ),
            _ => false,
        }
    }

    /// What failed, without SQLite's message (which may quote the statement's text): for logs
    /// next to requests that carry session text.
    pub fn kind(&self) -> String {
        match self {
            StoreError::Sqlite(rusqlite::Error::SqliteFailure(e, _)) => {
                format!("sqlite {:?} ({})", e.code, e.extended_code)
            }
            StoreError::Sqlite(_) => "sqlite error".to_owned(),
            StoreError::Io(e) => format!("i/o error ({:?})", e.kind()),
            StoreError::Newer { .. } => self.to_string(),
        }
    }
}

impl std::error::Error for StoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            StoreError::Sqlite(e) => Some(e),
            StoreError::Io(e) => Some(e),
            StoreError::Newer { .. } => None,
        }
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Sqlite(e)
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Io(e)
    }
}

/// Every meta entry, by (kind, ref).
pub type MetaMap = HashMap<(MetaKind, String), UserMeta>;

/// A project's summary settings and its last summary (`Store::summaries`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredSummary {
    pub enabled: bool,
    pub topic: Option<Topic>,
}

/// How many distinct lines `log_once` remembers before it starts afresh.
const LOGGED_ONCE_MAX: usize = 256;

/// Where `set_log` sends its lines.
type LogSink = Box<dyn Fn(&str) + Send + Sync>;

pub struct Store {
    conn: Mutex<Connection>,
    /// The DB file; `None` in memory.
    path: Option<PathBuf>,
    log: Option<LogSink>,
    /// Lines `log_once` has logged.
    logged: Mutex<HashSet<String>>,
}

impl fmt::Debug for Store {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store").field("path", &self.path).finish()
    }
}

impl Store {
    /// Open (or create) the DB at `path`, creating its directory, and bring the schema up to
    /// `SCHEMA_VERSION`.
    ///
    /// A DB from before the plugins migration is first copied to `<file>.pre-plugins` with
    /// SQLite's online backup API (a consistent snapshot, WAL included), under an exclusive lock
    /// file next to it (`<file>.lock`) that is held through the migration: a second opener (the
    /// app and a hook's CLI starting together) waits, finds the DB migrated and takes no backup.
    /// An existing backup is never overwritten.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let _lock = if !needs_backup(path)?.is_empty() {
            let lock = lock_file(path)?;
            // Another opener may have migrated it while this one waited.
            for suffix in needs_backup(path)? {
                backup(path, suffix)?;
            }
            Some(lock)
        } else {
            None
        };
        let store = Store::from_conn(Connection::open(path)?, Some(path.to_path_buf()))?;
        Ok(store)
    }

    /// A DB in memory (tests, and a caller with nowhere to keep one).
    pub fn open_in_memory() -> Result<Store, StoreError> {
        Store::from_conn(Connection::open_in_memory()?, None)
    }

    fn from_conn(conn: Connection, path: Option<PathBuf>) -> Result<Store, StoreError> {
        conn.busy_timeout(BUSY_TIMEOUT)?;
        // WAL, synced at checkpoints only: a commit appends to the log without an fsync, so the
        // search index's many small writes (a busy session's `last` on every turn) stay cheap.
        // A power cut can lose the last commits, never corrupt the DB. Where WAL can't be had (in
        // memory; a file system without shared memory) the DB keeps its journal, which works too.
        let _ = conn.query_row("PRAGMA journal_mode = WAL", [], |r| r.get::<_, String>(0));
        let _ = conn.execute_batch("PRAGMA synchronous = NORMAL");
        let mut store = Store {
            conn: Mutex::new(conn),
            path,
            log: None,
            logged: Mutex::new(HashSet::new()),
        };
        store.migrate()?;
        Ok(store)
    }

    /// Where problems are reported, one line each (default: nowhere).
    pub fn set_log(&mut self, log: impl Fn(&str) + Send + Sync + 'static) {
        self.log = Some(Box::new(log));
    }

    /// The DB file; `None` in memory.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Report a line to the log set with `set_log` (the api reports store errors here too).
    pub fn log(&self, line: &str) {
        if let Some(log) = &self.log {
            log(line);
        }
    }

    /// `log`, unless this exact line was logged before (problems found on reads, which repeat on
    /// every request until fixed).
    pub fn log_once(&self, line: &str) {
        {
            let mut seen = self.logged.lock().unwrap_or_else(|p| p.into_inner());
            if seen.len() >= LOGGED_ONCE_MAX {
                seen.clear();
            }
            if !seen.insert(line.to_owned()) {
                return;
            }
        }
        self.log(line);
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock leaves the connection usable: every write is one
        // statement or one transaction.
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The schema version the DB is at.
    pub fn schema_version(&self) -> Result<i64, StoreError> {
        Ok(version(&self.conn())?)
    }

    fn migrate(&mut self) -> Result<(), StoreError> {
        let conn = self.conn.get_mut().unwrap_or_else(|p| p.into_inner());
        // Immediate: the write lock is taken before the version is read, so a second opener
        // migrating at once (one that found the backup already taken and so skipped the lock
        // file) waits and then reads the new version, rather than failing on a stale read.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute_batch("CREATE TABLE IF NOT EXISTS schema_version (version INTEGER NOT NULL);")?;
        let found = version(&tx)?;
        if found > SCHEMA_VERSION {
            return Err(StoreError::Newer {
                found,
                known: SCHEMA_VERSION,
            });
        }
        let from = usize::try_from(found).unwrap_or(0);
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(from) {
            tx.execute_batch(sql)?;
            if i as i64 + 1 == PLUGINS_VERSION {
                plugins_migration(&tx, found > 0)?;
            }
        }
        if found != SCHEMA_VERSION {
            tx.execute("DELETE FROM schema_version", [])?;
            tx.execute(
                "INSERT INTO schema_version (version) VALUES (?1)",
                [SCHEMA_VERSION],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// The stored settings over the defaults (see the module docs). Defaults when none are
    /// stored.
    pub fn settings(&self) -> Result<Settings, StoreError> {
        let stored: Vec<(String, String)> = {
            let conn = self.conn();
            let mut st = conn.prepare("SELECT key, value FROM settings ORDER BY key")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        let mut current = settings_object(&Settings::default());
        for (key, text) in stored {
            if !current.contains_key(&key) {
                self.log_once(&format!("[store] settings: unknown field {key:?} ignored"));
                continue;
            }
            let value = match serde_json::from_str::<Value>(&text) {
                Ok(v) => v,
                Err(e) => {
                    self.log_once(&format!(
                        "[store] settings: {key} unreadable ({e}); default kept"
                    ));
                    continue;
                }
            };
            let mut next = current.clone();
            next.insert(key.clone(), value);
            match serde_json::from_value::<Settings>(Value::Object(next.clone())) {
                Ok(s) if s.validate().is_ok() => current = next,
                Ok(s) => {
                    let e = s.validate().err().unwrap_or_default();
                    self.log_once(&format!("[store] settings: {e}; default kept"));
                }
                Err(e) => {
                    self.log_once(&format!(
                        "[store] settings: {key} invalid ({e}); default kept"
                    ));
                }
            }
        }
        // Every field was checked on its own above; the whole is one of those checked objects.
        Ok(serde_json::from_value(Value::Object(current)).unwrap_or_default())
    }

    /// `settings`, or the defaults (logged) when the DB can't be read.
    pub fn settings_or_default(&self) -> Settings {
        self.settings().unwrap_or_else(|e| {
            self.log_once(&format!("[store] settings: {e}; using the defaults"));
            Settings::default()
        })
    }

    /// Replace the stored settings with `s` (every field).
    pub fn put_settings(&self, s: &Settings) -> Result<(), StoreError> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM settings", [])?;
        for (key, value) in settings_object(s) {
            tx.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                params![key, value.to_string()],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// One project's or session's meta; `None` when nothing was ever set.
    pub fn meta(&self, kind: MetaKind, reference: &str) -> Result<Option<UserMeta>, StoreError> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                &format!("SELECT {META_COLUMNS} FROM user_meta WHERE kind = ?1 AND ref = ?2"),
                params![kind_name(kind), reference],
                meta_row,
            )
            .optional()?)
    }

    /// Change one project's or session's meta with `change` (read, changed and written in one
    /// transaction), stamped `updated = now`. Returns the new meta.
    pub fn update_meta(
        &self,
        kind: MetaKind,
        reference: &str,
        now: i64,
        change: impl FnOnce(&mut UserMeta),
    ) -> Result<UserMeta, StoreError> {
        let written = self.update_meta_if(kind, reference, now, |m| {
            change(m);
            true
        })?;
        Ok(written.expect("an unconditional change writes"))
    }

    /// `update_meta`, written only when `change` returns true: otherwise nothing is written (no
    /// `updated` stamp, no search update) and the result is `None`.
    pub fn update_meta_if(
        &self,
        kind: MetaKind,
        reference: &str,
        now: i64,
        change: impl FnOnce(&mut UserMeta) -> bool,
    ) -> Result<Option<UserMeta>, StoreError> {
        let mut conn = self.conn();
        // Immediate: the write lock is taken (waiting up to `BUSY_TIMEOUT`) before the read, so
        // another process's commit in between (the app's, under the CLI's `hold`) can't fail the
        // write as a stale read.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        // A session's first write by `provider:id` takes a bare ref the migration couldn't place
        // (shown as this session's meta until a sync placed it), so it is changed, not stranded.
        if kind == MetaKind::Session
            && let Some((_, id)) = parse_session_ref(reference)
        {
            tx.execute(
                "UPDATE OR IGNORE user_meta SET ref = ?1 WHERE kind = 'session' AND ref = ?2",
                params![reference, id],
            )?;
        }
        let mut meta = tx
            .query_row(
                &format!("SELECT {META_COLUMNS} FROM user_meta WHERE kind = ?1 AND ref = ?2"),
                params![kind_name(kind), reference],
                meta_row,
            )
            .optional()?
            .unwrap_or_default();
        if !change(&mut meta) {
            return Ok(None);
        }
        meta.updated = Some(now);
        let tags = serde_json::to_string(&meta.tags).unwrap_or_else(|_| "[]".to_owned());
        // `pinned_at`: now when newly pinned, kept while pinned, null when unpinned.
        tx.execute(
            "INSERT INTO user_meta (kind, ref, pinned, done, tags, note, updated, pinned_at,
                                    held_at, hold_note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, CASE WHEN ?3 THEN ?7 END, ?8, ?9)
             ON CONFLICT (kind, ref) DO UPDATE SET pinned = excluded.pinned, done = excluded.done,
                 tags = excluded.tags, note = excluded.note, updated = excluded.updated,
                 held_at = excluded.held_at, hold_note = excluded.hold_note,
                 pinned_at = CASE
                     WHEN NOT excluded.pinned THEN NULL
                     WHEN user_meta.pinned THEN user_meta.pinned_at
                     ELSE excluded.pinned_at
                 END",
            params![
                kind_name(kind),
                reference,
                meta.pinned,
                meta.done,
                tags,
                meta.note,
                meta.updated,
                meta.held_at,
                meta.hold_note
            ],
        )?;
        search::meta_changed(&tx, kind, reference, &meta);
        tx.commit()?;
        Ok(Some(meta))
    }

    /// Every meta entry.
    pub fn all_meta(&self) -> Result<MetaMap, StoreError> {
        Ok(self
            .meta_rows(&format!("SELECT kind, ref, {META_COLUMNS} FROM user_meta"))?
            .into_iter()
            .map(|(kind, reference, meta)| ((kind, reference), meta))
            .collect())
    }

    /// The pinned projects and sessions, longest pinned first (then by kind and ref).
    pub fn pinned(&self) -> Result<Vec<(MetaKind, String, UserMeta)>, StoreError> {
        self.meta_rows(&format!(
            "SELECT kind, ref, {META_COLUMNS} FROM user_meta WHERE pinned
             ORDER BY pinned_at, kind, ref"
        ))
    }

    /// Hold the session `reference` (`provider:id`) names as of `now` (`UserMeta::hold`: a fresh
    /// hold; a `note` replaces the old one, `None` keeps it). Returns the new meta.
    pub fn set_hold(
        &self,
        reference: &str,
        note: Option<&str>,
        now: i64,
    ) -> Result<UserMeta, StoreError> {
        self.update_meta(MetaKind::Session, reference, now, |m| m.hold(now, note))
    }

    /// Clear the hold of the session `reference` names. Returns the new meta, or `None` (nothing
    /// written: no `updated` stamp, no search update) when it wasn't held.
    pub fn clear_hold(&self, reference: &str, now: i64) -> Result<Option<UserMeta>, StoreError> {
        self.update_meta_if(MetaKind::Session, reference, now, |m| {
            let held = m.held_at.is_some();
            m.unhold();
            held
        })
    }

    /// Clear the hold of every session in `sessions` (the snapshot's indexed sessions, live and
    /// dormant) that got a prompt after the hold was set (`Session::last_prompt_at`, spec §2
    /// Status, SY-42): the user came back to it. A status change alone (a background shell or a
    /// permission prompt re-stamping a busy turn, a restart) never clears one. A hold set again
    /// since this pass read it is left alone, unwritten. One session's failed write is logged
    /// and the pass goes on. True when a hold was cleared.
    pub fn clear_resumed_holds(&self, sessions: &[Arc<Row>], now: i64) -> Result<bool, StoreError> {
        let held: Vec<(String, i64)> = {
            let conn = self.conn();
            let mut st = conn.prepare(
                "SELECT ref, held_at FROM user_meta WHERE kind = 'session' AND held_at IS NOT NULL",
            )?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        if held.is_empty() {
            return Ok(false);
        }
        // By ref (`provider:id`), and by bare id for a ref not placed yet (any provider's).
        let mut prompted: HashMap<String, i64> = HashMap::new();
        for r in sessions.iter() {
            if let Some(at) = r.session.last_prompt_at {
                let s = &r.session;
                for key in [session_ref(s.provider, &s.id), s.id.clone()] {
                    let e = prompted.entry(key).or_insert(at);
                    *e = (*e).max(at);
                }
            }
        }
        let mut cleared = false;
        for (reference, held_at) in held {
            if prompted.get(&reference).is_none_or(|&at| at <= held_at) {
                continue;
            }
            let wrote = self.update_meta_if(MetaKind::Session, &reference, now, |m| {
                let same = m.held_at == Some(held_at);
                if same {
                    m.unhold();
                }
                same
            });
            match wrote {
                Ok(w) => cleared |= w.is_some(),
                Err(e) => self.log_once(&format!("[holds] clearing a hold: {}", e.kind())),
            }
        }
        Ok(cleared)
    }

    /// The providers the store knows a session `id` under: the search index's rows and the meta
    /// refs (`provider:id`), in registry order; whether a bare ref (not placed yet) has it is the
    /// flag. The CLI's check before it holds a session.
    pub fn session_providers(&self, id: &str) -> Result<(Vec<ProviderId>, bool), StoreError> {
        let conn = self.conn();
        let mut found: std::collections::BTreeSet<ProviderId> = std::collections::BTreeSet::new();
        let mut bare = false;
        {
            let mut st = conn.prepare(
                "SELECT ref FROM user_meta WHERE kind = 'session' AND (ref = ?1 OR ref LIKE ?2 ESCAPE '\\')",
            )?;
            let like = format!("%:{}", like_escape(id));
            let refs = st.query_map(params![id, like], |r| r.get::<_, String>(0))?;
            for r in refs {
                let r = r?;
                match parse_session_ref(&r) {
                    Some((p, rest)) if rest == id => {
                        found.insert(p);
                    }
                    Some(_) => {}
                    None => bare |= r == id,
                }
            }
        }
        // The search tables are rebuilt when missing (`search`): none yet knows nothing.
        if let Ok(mut st) =
            conn.prepare("SELECT DISTINCT provider FROM search_session WHERE id = ?1")
        {
            let providers = st.query_map([id], |r| r.get::<_, String>(0))?;
            for p in providers.flatten() {
                if let Some(p) = ProviderId::new(&p) {
                    found.insert(p);
                }
            }
        }
        Ok((found.into_iter().collect(), bare))
    }

    /// The config file's side of the plugins migration (plugin design §8), which the app runs
    /// when it opens the store: `file`'s legacy keys move into `plugins` (the file as it was kept
    /// as `config.json.pre-plugins`), and on a store the migration moved (its marker)
    /// `summary_provider` is set to the marker's provider unless the file sets one, creating the
    /// file if need be. The marker goes once that is done, so a user who later deletes the key
    /// never gets it back; a failure leaves it for the next start. The lines to log.
    pub fn plugins_config_steps(&self, file: &Path) -> Vec<String> {
        use crate::model::config_migrate::{ensure_summary_provider, migrate_config_file};
        let mut log = Vec::new();
        match migrate_config_file(file) {
            Ok(moved) if moved.is_empty() => {}
            Ok(moved) => log.push(format!("[config] moved {} into plugins", moved.join(", "))),
            Err(e) => log.push(format!("[config] legacy keys not migrated: {e}")),
        }
        let marker = match self.migration_marker(SUMMARY_PROVIDER_MARKER) {
            Ok(Some(m)) => m,
            Ok(None) => return log,
            Err(e) => {
                log.push(format!("[store] migration marker: {e}"));
                return log;
            }
        };
        let done = match ProviderId::new(&marker) {
            None => {
                log.push("[store] migration marker: not a provider id; dropped".into());
                true
            }
            Some(provider) => match ensure_summary_provider(file, provider) {
                Ok(wrote) => {
                    if wrote {
                        log.push(format!("[config] summary_provider set to {provider}"));
                    }
                    true
                }
                Err(e) => {
                    log.push(format!("[config] summary_provider not set: {e}"));
                    false
                }
            },
        };
        if done && let Err(e) = self.clear_migration_marker(SUMMARY_PROVIDER_MARKER) {
            log.push(format!("[store] migration marker: {e}"));
        }
        log
    }

    /// A one-time step a migration left for the app (`migration_state`), by key.
    pub fn migration_marker(&self, key: &str) -> Result<Option<String>, StoreError> {
        Ok(self
            .conn()
            .query_row(
                "SELECT value FROM migration_state WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?)
    }

    /// The step `key` is done: its marker goes.
    pub fn clear_migration_marker(&self, key: &str) -> Result<(), StoreError> {
        self.conn()
            .execute("DELETE FROM migration_state WHERE key = ?1", [key])?;
        Ok(())
    }

    /// SQLite's `data_version` for this connection: it changes when another connection (another
    /// process: the CLI's `hold`) commits to the DB, and not for this connection's own writes.
    pub fn data_version(&self) -> Result<i64, StoreError> {
        Ok(self
            .conn()
            .query_row("PRAGMA data_version", [], |r| r.get(0))?)
    }

    /// Whether summaries are on for the project `key` (off until turned on).
    pub fn summary_enabled(&self, key: &str) -> Result<bool, StoreError> {
        let conn = self.conn();
        Ok(conn
            .query_row(
                "SELECT enabled FROM project_summary WHERE key = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(false))
    }

    /// Turn summaries on or off for the project `key`. Its stored summary stays either way.
    pub fn set_summary_enabled(&self, key: &str, enabled: bool) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT INTO project_summary (key, enabled) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET enabled = excluded.enabled",
            params![key, enabled],
        )?;
        Ok(())
    }

    /// Store `topic` as the project `key`'s summary, replacing the one before.
    pub fn put_topic(&self, key: &str, topic: &Topic) -> Result<(), StoreError> {
        let text = serde_json::to_string(topic).map_err(|e| StoreError::Io(e.into()))?;
        self.conn().execute(
            "INSERT INTO project_summary (key, topic) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET topic = excluded.topic",
            params![key, text],
        )?;
        Ok(())
    }

    /// Every project with a summary row, by key. A stored topic that doesn't parse (written by
    /// another version) reads as none, logged once.
    pub fn summaries(&self) -> Result<HashMap<String, StoredSummary>, StoreError> {
        let rows: Vec<(String, bool, Option<String>)> = {
            let conn = self.conn();
            let mut st = conn.prepare("SELECT key, enabled, topic FROM project_summary")?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<Result<_, _>>()?
        };
        Ok(rows
            .into_iter()
            .map(|(key, enabled, text)| {
                let topic = text.and_then(|t| match serde_json::from_str::<Topic>(&t) {
                    Ok(topic) => Some(topic),
                    // Where and what kind only: serde's message can quote the stored text.
                    Err(e) => {
                        self.log_once(&format!(
                            "[store] summary: a stored topic doesn't read ({:?} error at line {} \
                             column {}); left out",
                            e.classify(),
                            e.line(),
                            e.column()
                        ));
                        None
                    }
                });
                (key, StoredSummary { enabled, topic })
            })
            .collect())
    }

    fn meta_rows(&self, sql: &str) -> Result<Vec<(MetaKind, String, UserMeta)>, StoreError> {
        let rows: Vec<(String, String, UserMeta)> = {
            let conn = self.conn();
            let mut st = conn.prepare(sql)?;
            st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, meta_at(r, 2)?)))?
                .collect::<Result<_, _>>()?
        };
        // The CHECK constraint keeps `kind` to the two names.
        Ok(rows
            .into_iter()
            .filter_map(|(k, reference, meta)| Some((parse_kind(&k)?, reference, meta)))
            .collect())
    }
}

impl Store {
    /// Set (`Some`) or clear (`None`) the per-project class flip of project `key`.
    pub fn set_class_override(
        &self,
        key: &str,
        class: Option<Class>,
        now: i64,
    ) -> Result<(), StoreError> {
        let conn = self.conn();
        match class {
            Some(c) => conn.execute(
                "INSERT INTO class_override (project, class, updated) VALUES (?1, ?2, ?3)
                 ON CONFLICT (project) DO UPDATE SET class = excluded.class,
                     updated = excluded.updated",
                params![key, class_name(c), now],
            )?,
            None => conn.execute("DELETE FROM class_override WHERE project = ?1", [key])?,
        };
        Ok(())
    }

    /// Project `key`'s class flip, if one is set.
    pub fn class_override(&self, key: &str) -> Result<Option<Class>, StoreError> {
        let name: Option<String> = self
            .conn()
            .query_row(
                "SELECT class FROM class_override WHERE project = ?1",
                [key],
                |r| r.get(0),
            )
            .optional()?;
        Ok(name.as_deref().and_then(parse_class))
    }

    /// Every class flip, by project key.
    pub fn class_overrides(&self) -> Result<ClassFlips, StoreError> {
        flips_in(&self.conn())
    }
}

/// The class flips in the DB at `path`, read without creating, migrating or writing it (the
/// CLI's `classes migrate` and `doctor`, which may run beside the app). It is opened read-only, as
/// `providers::opencode` opens opencode's store: `mode=ro&readonly_shm=1` while `-shm` is there
/// (the app's WAL index, read but never written), else `mode=ro&immutable=1` (no `-wal`/`-shm` is
/// made; frames left in a `-wal` without its `-shm`, after a crash, are not seen until the app
/// opens the store again; when `-shm` appears during such a read, the app started meanwhile and
/// may have checkpointed, so the read is done again the first way). An error when there is no DB
/// there or it can't be read.
pub fn read_class_overrides(path: &Path) -> Result<ClassFlips, StoreError> {
    if !path.is_file() {
        return Err(StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{} not found", path.display()),
        )));
    }
    read_ro(path, flips_in)
}

/// What the plugins migration did to the session refs in `user_meta` (`doctor`'s report).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PluginsReport {
    /// Bare refs that became `provider:id` (one provider had the id).
    pub moved: u64,
    /// Bare refs copied to each of several providers that had the id.
    pub copied: u64,
    /// Bare refs no indexed session had, kept bare until a sync sees their session.
    pub bare: u64,
}

/// The plugins migration's report in the DB at `path`, read only, as `read_class_overrides`
/// reads; None for a store the migration found nothing in (new, or not migrated yet).
pub fn read_plugins_report(path: &Path) -> Result<Option<PluginsReport>, StoreError> {
    if !path.is_file() {
        return Ok(None);
    }
    read_ro(path, |conn| {
        let has: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'migration_state')",
            [],
            |r| r.get(0),
        )?;
        if !has {
            return Ok(None);
        }
        let value: Option<String> = conn
            .query_row(
                "SELECT value FROM migration_state WHERE key = ?1",
                [PLUGINS_REPORT],
                |r| r.get(0),
            )
            .optional()?;
        Ok(value.and_then(|v| {
            let n: Vec<u64> = v.split(' ').filter_map(|x| x.parse().ok()).collect();
            match n[..] {
                [moved, copied, bare] => Some(PluginsReport {
                    moved,
                    copied,
                    bare,
                }),
                _ => None,
            }
        }))
    })
}

fn approvals(conn: &Connection) -> Result<Vec<(String, PluginApproval)>, StoreError> {
    let mut st = conn.prepare("SELECT id, dir, hash, approved_at FROM plugin_trust ORDER BY id")?;
    let rows = st
        .query_map([], |r| {
            Ok((
                r.get(0)?,
                PluginApproval {
                    dir: r.get(1)?,
                    hash: r.get(2)?,
                    approved_at: r.get(3)?,
                },
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

/// The plugin approvals in the DB at `path`, read without writing or migrating it (`doctor`):
/// none when there is no DB or it predates the trust store.
pub fn read_plugin_approvals(path: &Path) -> Result<Vec<(String, PluginApproval)>, StoreError> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    read_ro(path, |conn| {
        let has: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'plugin_trust')",
            [],
            |r| r.get(0),
        )?;
        if has { approvals(conn) } else { Ok(Vec::new()) }
    })
}

/// `f` over a read-only connection to the DB at `path` that never writes it: `readonly_shm=1`
/// while it has a `-shm` (a running app), else `immutable=1`, then `readonly_shm=1` if a `-shm`
/// appeared meanwhile.
fn read_ro<T>(
    path: &Path,
    f: impl Fn(&Connection) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
    let mut shm = path.as_os_str().to_owned();
    shm.push("-shm");
    let shm = PathBuf::from(shm);
    if shm.exists() {
        return f(&open_ro(path, false)?);
    }
    // Also when the read failed: a checkpoint under it can make it fail.
    let first = open_ro(path, true).and_then(|c| f(&c));
    if shm.exists() {
        return f(&open_ro(path, false)?);
    }
    first
}

/// A read-only connection, `immutable=1` or `readonly_shm=1`.
fn open_ro(path: &Path, immutable: bool) -> Result<Connection, StoreError> {
    let mode = if immutable {
        "immutable=1"
    } else {
        "readonly_shm=1"
    };
    let uri = format!("file:{}?mode=ro&{mode}", sqlite_uri_path(path));
    let conn = Connection::open_with_flags(
        uri,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY
            | rusqlite::OpenFlags::SQLITE_OPEN_URI
            | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    Ok(conn)
}

/// A path as a `file:` URI path: bytes outside the unreserved set and `/` are %-escaped, so `?`,
/// `#` and `%` in a directory name can't end the path or start a parameter.
pub(crate) fn sqlite_uri_path(path: &Path) -> String {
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

/// Every class flip in `conn`'s DB.
fn flips_in(conn: &Connection) -> Result<ClassFlips, StoreError> {
    let rows: Vec<(String, String)> = {
        let mut st = conn.prepare("SELECT project, class FROM class_override")?;
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?
    };
    // The CHECK constraint keeps `class` to the two names.
    Ok(rows
        .into_iter()
        .filter_map(|(k, c)| Some((k, parse_class(&c)?)))
        .collect())
}

fn class_name(class: Class) -> &'static str {
    match class {
        Class::Work => "work",
        Class::Personal => "personal",
    }
}

fn parse_class(name: &str) -> Option<Class> {
    match name {
        "work" => Some(Class::Work),
        "personal" => Some(Class::Personal),
        _ => None,
    }
}

/// The plugins migration's data step (plugin design §8): each bare session ref in `user_meta`
/// becomes `provider:id` for every provider the search index has that id under (copied when
/// several do); one the index doesn't know stays bare until a sync first sees its session
/// (`search::upsert`). On a store from before it (`moved`), the marker that has the app set
/// `summary_provider` to agy, today's choice, in the same transaction.
fn plugins_migration(tx: &rusqlite::Transaction<'_>, moved: bool) -> rusqlite::Result<()> {
    let indexed: bool = tx.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'search_session')",
        [],
        |r| r.get(0),
    )?;
    // Each bare session ref by how many providers the index has its id under (0, 1, several).
    let (one, several, total): (i64, i64, i64) = if indexed {
        tx.query_row(
            "SELECT COALESCE(SUM(n = 1), 0), COALESCE(SUM(n > 1), 0), COUNT(*) FROM (
                 SELECT (SELECT COUNT(DISTINCT provider) FROM search_session s
                         WHERE s.id = m.ref) AS n
                 FROM user_meta m WHERE m.kind = 'session' AND instr(m.ref, ':') = 0)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
    } else {
        tx.query_row(
            "SELECT 0, 0, COUNT(*) FROM user_meta WHERE kind = 'session' AND instr(ref, ':') = 0",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?
    };
    if indexed {
        tx.execute_batch(
            "INSERT OR IGNORE INTO user_meta (kind, ref, pinned, done, tags, note, updated,
                                              pinned_at, held_at, hold_note)
             SELECT m.kind, s.provider || ':' || m.ref, m.pinned, m.done, m.tags, m.note,
                    m.updated, m.pinned_at, m.held_at, m.hold_note
             FROM user_meta m JOIN (SELECT DISTINCT provider, id FROM search_session) s
                  ON s.id = m.ref
             WHERE m.kind = 'session' AND instr(m.ref, ':') = 0;
             DELETE FROM user_meta
             WHERE kind = 'session' AND instr(ref, ':') = 0
                   AND ref IN (SELECT id FROM search_session);",
        )?;
    }
    if moved {
        tx.execute(
            "INSERT OR REPLACE INTO migration_state (key, value) VALUES (?1, ?2)",
            params![SUMMARY_PROVIDER_MARKER, crate::providers::agy::ID.as_str()],
        )?;
        tx.execute(
            "INSERT OR REPLACE INTO migration_state (key, value) VALUES (?1, ?2)",
            params![
                PLUGINS_REPORT,
                format!("{one} {several} {}", total - one - several)
            ],
        )?;
    }
    Ok(())
}

/// A third-party plugin's approval (plugin design §10): the folder and the permission hash the
/// user approved, and when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginApproval {
    pub dir: String,
    pub hash: String,
    pub approved_at: i64,
}

impl Store {
    /// Every stored plugin approval, by plugin id.
    pub fn plugin_approvals(&self) -> Result<Vec<(String, PluginApproval)>, StoreError> {
        approvals(&self.conn())
    }

    /// Approve plugin `id` in folder `dir` with permission hash `hash`, replacing an earlier
    /// approval.
    pub fn approve_plugin(
        &self,
        id: &str,
        dir: &str,
        hash: &str,
        at: i64,
    ) -> Result<(), StoreError> {
        self.conn().execute(
            "INSERT OR REPLACE INTO plugin_trust (id, dir, hash, approved_at) VALUES (?1, ?2, ?3, ?4)",
            params![id, dir, hash, at],
        )?;
        Ok(())
    }

    /// Drop plugin `id`'s approval. True when there was one.
    pub fn revoke_plugin(&self, id: &str) -> Result<bool, StoreError> {
        Ok(self
            .conn()
            .execute("DELETE FROM plugin_trust WHERE id = ?1", [id])?
            > 0)
    }
}

/// `<file>.<suffix>`, next to `path`.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".");
    name.push(suffix);
    path.with_file_name(name)
}

/// The backups (`BACKUPS` suffixes) the DB at `path` is due before it is migrated: each one whose
/// migration it hasn't had and whose file doesn't exist yet. A missing or empty DB (created now,
/// at the current version) needs none.
fn needs_backup(path: &Path) -> Result<Vec<&'static str>, StoreError> {
    let due: Vec<(i64, &'static str)> = BACKUPS
        .into_iter()
        .filter(|(_, suffix)| !beside(path, suffix).exists())
        .collect();
    if !path.exists() || due.is_empty() {
        return Ok(Vec::new());
    }
    let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(BUSY_TIMEOUT)?;
    let has: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'schema_version')",
        [],
        |r| r.get(0),
    )?;
    if !has {
        return Ok(Vec::new());
    }
    let found = version(&conn)?;
    Ok(due
        .into_iter()
        .filter(|(v, _)| (1..*v).contains(&found))
        .map(|(_, suffix)| suffix)
        .collect())
}

/// The exclusive lock next to `path` (`<file>.lock`), waited for; released when dropped.
fn lock_file(path: &Path) -> Result<std::fs::File, StoreError> {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(beside(path, "lock"))?;
    file.lock()?;
    Ok(file)
}

/// Copy the DB at `path` to `<file>.<suffix>` with the online backup API: to a temporary name,
/// then renamed into place.
fn backup(path: &Path, suffix: &str) -> Result<(), StoreError> {
    let to = beside(path, suffix);
    let tmp = beside(path, &format!("{suffix}.tmp"));
    let _ = std::fs::remove_file(&tmp);
    let from = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    from.busy_timeout(BUSY_TIMEOUT)?;
    from.backup(rusqlite::MAIN_DB, &tmp, None)?;
    drop(from);
    std::fs::rename(&tmp, &to)?;
    Ok(())
}

/// `text` for a LIKE pattern with `\` as its escape.
fn like_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if matches!(c, '%' | '_' | '\\') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn version(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_version",
        [],
        |r| r.get(0),
    )
}

fn settings_object(s: &Settings) -> Map<String, Value> {
    match serde_json::to_value(s) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

fn meta_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<UserMeta> {
    meta_at(r, 0)
}

/// The meta in columns `at..at + 7` (`META_COLUMNS`): pinned, done, tags, note, updated,
/// held_at, hold_note.
fn meta_at(r: &rusqlite::Row<'_>, at: usize) -> rusqlite::Result<UserMeta> {
    Ok(UserMeta {
        pinned: r.get(at)?,
        done: r.get(at + 1)?,
        tags: tags_of(&r.get::<_, String>(at + 2)?),
        note: r.get(at + 3)?,
        updated: r.get(at + 4)?,
        held_at: r.get(at + 5)?,
        hold_note: r.get(at + 6)?,
    })
}

/// A stored tag list; one that doesn't parse reads as no tags.
fn tags_of(text: &str) -> Vec<String> {
    serde_json::from_str(text).unwrap_or_default()
}

fn kind_name(kind: MetaKind) -> &'static str {
    match kind {
        MetaKind::Project => "project",
        MetaKind::Session => "session",
    }
}

fn parse_kind(name: &str) -> Option<MetaKind> {
    match name {
        "project" => Some(MetaKind::Project),
        "session" => Some(MetaKind::Session),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::model::{PanelFont, Skin, TileSize};

    /// A temp dir, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "switchyard-store-{}-{}-{tag}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn logged(store: &mut Store) -> Arc<Mutex<Vec<String>>> {
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        store.set_log(move |l| sink.lock().unwrap().push(l.to_owned()));
        lines
    }

    #[test]
    fn the_flips_are_read_from_a_db_without_making_one() {
        let dir = Dir::new("read-flips");
        let db = dir.0.join(DB_FILE);
        assert!(read_class_overrides(&db).is_err(), "no DB: an error");
        assert!(!db.exists() && !dir.0.exists(), "nothing made");
        let store = Store::open(&db).unwrap();
        store
            .set_class_override("garden", Some(Class::Work), 1)
            .unwrap();
        let flips = read_class_overrides(&db).unwrap();
        assert_eq!(flips.get("garden"), Some(&Class::Work));
    }

    fn sibling(db: &Path, suffix: &str) -> PathBuf {
        let mut s = db.as_os_str().to_owned();
        s.push(suffix);
        PathBuf::from(s)
    }

    /// Each file's length, in order (`None`: not there).
    fn sizes(files: &[&Path]) -> Vec<Option<u64>> {
        files
            .iter()
            .map(|f| std::fs::metadata(f).ok().map(|m| m.len()))
            .collect()
    }

    #[test]
    fn the_flips_are_read_from_a_store_that_cant_be_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = Dir::new("read-only");
        let db = dir.0.join(DB_FILE);
        {
            let store = Store::open(&db).unwrap();
            store
                .set_class_override("garden", Some(Class::Work), 1)
                .unwrap();
        }
        assert!(!sibling(&db, "-wal").exists() && !sibling(&db, "-shm").exists());
        std::fs::set_permissions(&db, std::fs::Permissions::from_mode(0o444)).unwrap();
        let flips = read_class_overrides(&db).unwrap();
        assert_eq!(flips.get("garden"), Some(&Class::Work));
        assert!(
            !sibling(&db, "-wal").exists() && !sibling(&db, "-shm").exists(),
            "nothing made beside it"
        );
    }

    #[test]
    fn reading_the_flips_beside_the_app_leaves_its_wal_alone() {
        let dir = Dir::new("wal");
        let db = dir.0.join(DB_FILE);
        // The app: its connection open, a flip committed to the WAL and not checkpointed.
        let app = Store::open(&db).unwrap();
        app.conn()
            .execute_batch("PRAGMA wal_autocheckpoint = 0")
            .unwrap();
        app.set_class_override("garden", Some(Class::Work), 1)
            .unwrap();
        let (wal, shm) = (sibling(&db, "-wal"), sibling(&db, "-shm"));
        let files = [db.as_path(), wal.as_path(), shm.as_path()];
        let before = sizes(&files);
        assert!(before[1].is_some_and(|n| n > 0), "the flip is in the WAL");
        let (main, wal_bytes) = (std::fs::read(&db).unwrap(), std::fs::read(&wal).unwrap());
        let flips = read_class_overrides(&db).unwrap();
        assert_eq!(flips.get("garden"), Some(&Class::Work), "the WAL is read");
        assert_eq!(sizes(&files), before);
        assert_eq!(std::fs::read(&db).unwrap(), main, "not checkpointed");
        assert_eq!(std::fs::read(&wal).unwrap(), wal_bytes);
    }

    #[test]
    fn a_version_4_store_migrates_and_one_at_the_interim_version_5_opens() {
        let dir = Dir::new("v5");
        std::fs::create_dir_all(&dir.0).unwrap();
        // `extra`: SQL run after migrations 1-4, at `version`.
        let make = |name: &str, version: i64, extra: &str| {
            let path = dir.0.join(name);
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..4] {
                conn.execute_batch(sql).unwrap();
            }
            conn.execute_batch(&format!(
                "CREATE TABLE schema_version (version INTEGER NOT NULL);
                 INSERT INTO schema_version (version) VALUES ({version});
                 INSERT INTO class_override (project, class, updated) VALUES ('garden', 'work', 1);
                 {extra}"
            ))
            .unwrap();
            path
        };
        // Version 4, as main's builds left it: migrated, nothing lost.
        let store = Store::open(&make("v4.db", 4, "")).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(store.class_override("garden").unwrap(), Some(Class::Work));
        // Version 5 with the interim builds' `app_flag`: opens as it is, no longer refused.
        let interim = "CREATE TABLE app_flag (key TEXT PRIMARY KEY, value TEXT NOT NULL);";
        let store = Store::open(&make("v5.db", 5, interim)).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(store.class_override("garden").unwrap(), Some(Class::Work));
    }

    #[test]
    fn a_version_5_store_with_meta_gains_holds_and_keeps_its_meta() {
        let dir = Dir::new("v5-meta");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(DB_FILE);
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..5] {
                conn.execute_batch(sql).unwrap();
            }
            conn.execute_batch(
                "CREATE TABLE schema_version (version INTEGER NOT NULL);
                 INSERT INTO schema_version (version) VALUES (5);
                 INSERT INTO user_meta (kind, ref, pinned, done, tags, note, updated, pinned_at)
                     VALUES ('session', 's1', 1, 0, '[\"x\"]', 'n', 7, 7),
                            ('project', 'garden', 0, 1, '[]', '', 8, NULL);",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        let s1 = store.meta(MetaKind::Session, "s1").unwrap().unwrap();
        assert_eq!(
            s1,
            UserMeta {
                pinned: true,
                tags: vec!["x".into()],
                note: "n".into(),
                updated: Some(7),
                ..UserMeta::default()
            }
        );
        assert!(
            store
                .meta(MetaKind::Project, "garden")
                .unwrap()
                .unwrap()
                .done
        );
        assert_eq!(store.pinned().unwrap().len(), 1);
        // The new columns work, and the pin keeps its place.
        let held = store.set_hold("s1", Some("review"), 20).unwrap();
        assert_eq!(
            (held.held_at, held.hold_note.as_deref()),
            (Some(20), Some("review"))
        );
        assert!(held.pinned);
    }

    #[test]
    fn a_hold_is_fresh_each_time_keeps_its_note_and_clears() {
        let store = Store::open_in_memory().unwrap();
        let m = store.set_hold("s", None, 10).unwrap();
        assert_eq!((m.held_at, m.hold_note.as_deref()), (Some(10), None));
        let m = store.set_hold("s", Some("ticket"), 20).unwrap();
        assert_eq!(
            (m.held_at, m.hold_note.as_deref()),
            (Some(20), Some("ticket"))
        );
        // Held again without a note: a fresh time, the note kept; a blank one clears it.
        let m = store.set_hold("s", None, 30).unwrap();
        assert_eq!(
            (m.held_at, m.hold_note.as_deref()),
            (Some(30), Some("ticket"))
        );
        // A note alone keeps the hold's time.
        let m = store
            .update_meta(MetaKind::Session, "s", 35, |m| m.set_hold_note("review"))
            .unwrap();
        assert_eq!(
            (m.held_at, m.hold_note.as_deref()),
            (Some(30), Some("review"))
        );
        let m = store.set_hold("s", Some("  "), 40).unwrap();
        assert_eq!((m.held_at, m.hold_note.as_deref()), (Some(40), None));
        // Other edits leave it alone.
        let m = store
            .update_meta(MetaKind::Session, "s", 50, |m| m.pinned = true)
            .unwrap();
        assert_eq!(m.held_at, Some(40));
        let m = store.clear_hold("s", 60).unwrap().expect("held");
        assert_eq!((m.held_at, m.hold_note, m.pinned), (None, None, true));
        let m = store.meta(MetaKind::Session, "s").unwrap().unwrap();
        assert_eq!((m.held_at, m.updated), (None, Some(60)));
        // Not held: nothing written.
        assert_eq!(store.clear_hold("s", 70).unwrap(), None);
        assert_eq!(store.clear_hold("never", 70).unwrap(), None);
        assert_eq!(
            store.meta(MetaKind::Session, "s").unwrap().unwrap().updated,
            Some(60)
        );
        assert_eq!(store.meta(MetaKind::Session, "never").unwrap(), None);
    }

    #[test]
    fn a_change_that_declines_writes_nothing() {
        let store = Store::open_in_memory().unwrap();
        store.set_hold("s", None, 10).unwrap();
        let got = store.update_meta_if(MetaKind::Session, "s", 20, |m| {
            m.unhold();
            false
        });
        assert_eq!(got.unwrap(), None);
        let m = store.meta(MetaKind::Session, "s").unwrap().unwrap();
        assert_eq!((m.held_at, m.updated), (Some(10), Some(10)));
    }

    /// An indexed session `id`: live in `status` since `since` (or dormant, no status), its last
    /// prompt at `prompt`.
    fn session_row(
        id: &str,
        status: Option<&str>,
        since: Option<i64>,
        prompt: Option<i64>,
    ) -> Arc<Row> {
        let mut r: Row = serde_json::from_value(serde_json::json!({
            "id": id, "provider": "claude_code", "machine": "box", "account": "cli",
            "kind": "cli", "class": "personal", "project": "garden", "project_source": "cwd",
            "turns": 2, "archived": false, "dormant": status.is_none(), "outcome": "ok", "prs": [],
            "pid": status.map(|_| 42), "status": status, "status_since": since, "owner": null
        }))
        .unwrap();
        r.session.last_prompt_at = prompt;
        Arc::new(r)
    }

    #[test]
    fn a_hold_clears_once_its_session_gets_a_prompt_after_it() {
        let store = Store::open_in_memory().unwrap();
        for id in [
            "self",
            "permission",
            "idle",
            "prompted",
            "dormant",
            "no-prompt",
            "gone",
        ] {
            store.set_hold(id, Some("n"), 100).unwrap();
        }
        let held = |id: &str| {
            store
                .meta(MetaKind::Session, id)
                .unwrap()
                .unwrap()
                .held_at
                .is_some()
        };
        let rows = vec![
            // Held itself mid-turn; a background shell re-stamps the busy status after the hold.
            session_row("self", Some("busy"), Some(150), Some(90)),
            // A permission prompt later in the same turn: waiting, then busy again.
            session_row("permission", Some("busy"), Some(160), Some(80)),
            session_row("idle", Some("idle"), Some(150), Some(50)),
            session_row("no-prompt", Some("busy"), Some(150), None),
            // A new prompt after the hold, live or dormant (the index read it): cleared.
            session_row("prompted", Some("busy"), Some(101), Some(101)),
            session_row("dormant", None, None, Some(120)),
        ];
        assert!(store.clear_resumed_holds(&rows, 200).unwrap());
        for id in ["prompted", "dormant"] {
            assert!(!held(id), "{id}");
        }
        for id in ["self", "permission", "idle", "no-prompt", "gone"] {
            assert!(held(id), "{id}");
        }
        // Nothing more to clear; the self-held session's next prompt clears it.
        assert!(!store.clear_resumed_holds(&rows, 210).unwrap());
        let next = vec![session_row("self", Some("busy"), Some(300), Some(300))];
        assert!(store.clear_resumed_holds(&next, 310).unwrap());
        assert!(!held("self"));
        // A prompt at the hold's own ms doesn't count as after it.
        store.set_hold("same", None, 400).unwrap();
        let same = vec![session_row("same", Some("busy"), Some(400), Some(400))];
        assert!(!store.clear_resumed_holds(&same, 410).unwrap());
        assert!(held("same"));
    }

    #[test]
    fn one_failed_clear_doesnt_stop_the_others() {
        let store = Store::open_in_memory().unwrap();
        for id in ["a", "bad", "z"] {
            store.set_hold(id, None, 100).unwrap();
        }
        store
            .conn()
            .execute_batch(
                "CREATE TRIGGER no_bad BEFORE UPDATE ON user_meta WHEN NEW.ref = 'bad'
                 BEGIN SELECT RAISE(ABORT, 'refused'); END;",
            )
            .unwrap();
        let rows: Vec<_> = ["a", "bad", "z"]
            .iter()
            .map(|id| session_row(id, Some("idle"), Some(150), Some(150)))
            .collect();
        assert!(store.clear_resumed_holds(&rows, 200).unwrap());
        let held_at = |id: &str| store.meta(MetaKind::Session, id).unwrap().unwrap().held_at;
        assert_eq!(
            (held_at("a"), held_at("bad"), held_at("z")),
            (None, Some(100), None)
        );
    }

    #[test]
    fn data_version_moves_for_another_connections_writes_only() {
        let dir = Dir::new("data-version");
        let db = dir.0.join(DB_FILE);
        let app = Store::open(&db).unwrap();
        let v0 = app.data_version().unwrap();
        app.set_hold("s", None, 1).unwrap();
        assert_eq!(app.data_version().unwrap(), v0, "its own write");
        let cli = Store::open(&db).unwrap();
        cli.set_hold("t", Some("n"), 2).unwrap();
        let v1 = app.data_version().unwrap();
        assert_ne!(v1, v0, "another connection's write");
        assert_eq!(app.data_version().unwrap(), v1, "steady with no write");
        assert_eq!(
            app.meta(MetaKind::Session, "t").unwrap().unwrap().held_at,
            Some(2)
        );
    }

    #[test]
    fn a_session_is_known_under_its_indexed_providers_and_its_meta_refs() {
        use crate::providers::{agy, claude_code, opencode};
        let store = Store::open_in_memory().unwrap();
        let none: (Vec<ProviderId>, bool) = (vec![], false);
        assert_eq!(store.session_providers("s1").unwrap(), none);
        store
            .conn()
            .execute(
                "INSERT INTO search_session (provider, id, meta_hash, text_hash, account, class)
                 VALUES ('opencode', 's1', 0, 0, 'a', 'personal')",
                [],
            )
            .unwrap();
        assert_eq!(
            store.session_providers("s1").unwrap(),
            (vec![opencode::ID], false)
        );
        store
            .update_meta(MetaKind::Session, "agy:s1", 1, |m| m.done = true)
            .unwrap();
        store
            .update_meta(MetaKind::Session, "claude_code:s1", 1, |m| m.done = true)
            .unwrap();
        // In registry order; another id that ends the same is not this one.
        store
            .update_meta(MetaKind::Session, "agy:xs1", 1, |m| m.done = true)
            .unwrap();
        assert_eq!(
            store.session_providers("s1").unwrap(),
            (vec![claude_code::ID, opencode::ID, agy::ID], false)
        );
        // A bare ref not placed yet.
        store
            .update_meta(MetaKind::Session, "s2", 1, |m| m.done = true)
            .unwrap();
        assert_eq!(store.session_providers("s2").unwrap(), (vec![], true));
        // A project's meta isn't a session; LIKE's wildcards are only text.
        store
            .update_meta(MetaKind::Project, "agy:s3", 1, |m| m.done = true)
            .unwrap();
        assert_eq!(store.session_providers("s3").unwrap(), none);
        assert_eq!(store.session_providers("%").unwrap(), none);
        // Without the search tables (dropped for a rebuild): meta only, no error.
        store
            .conn()
            .execute_batch("DROP TABLE search_fts; DROP TABLE search_session;")
            .unwrap();
        assert_eq!(
            store.session_providers("s1").unwrap(),
            (vec![claude_code::ID, agy::ID], false)
        );
    }

    #[test]
    fn summary_switches_and_topics_survive_a_reopen_and_are_replaced() {
        use crate::model::Class;
        let dir = Dir::new("summary");
        let path = dir.0.join(DB_FILE);
        let topic = |text: &str, updated| Topic {
            project: "garden".into(),
            class: Class::Personal,
            summary: Some(text.into()),
            highlights: vec![],
            open_items: vec![],
            decisions: vec![],
            open_count: 0,
            decision_count: 0,
            sessions: 2,
            updated,
            provider: Some(crate::providers::opencode::ID),
            model: None,
        };
        {
            let store = Store::open(&path).unwrap();
            assert!(!store.summary_enabled("garden").unwrap(), "off by default");
            store.set_summary_enabled("garden", true).unwrap();
            store.put_topic("garden", &topic("first", 1)).unwrap();
            store.put_topic("garden", &topic("second", 2)).unwrap();
            // A topic stored for a project never switched on stays off.
            store.put_topic("shed", &topic("x", 3)).unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert!(store.summary_enabled("garden").unwrap());
        assert!(!store.summary_enabled("shed").unwrap());
        let all = store.summaries().unwrap();
        assert_eq!(all["garden"].topic, Some(topic("second", 2)));
        assert!(all["garden"].enabled && !all["shed"].enabled);
        // Off again: the summary stays.
        store.set_summary_enabled("garden", false).unwrap();
        let all = store.summaries().unwrap();
        assert!(!all["garden"].enabled);
        assert_eq!(all["garden"].topic, Some(topic("second", 2)));
        // A topic that no longer reads is left out, not an error.
        store
            .conn()
            .execute(
                "UPDATE project_summary SET topic = '{\"nope\": 1}' WHERE key = 'shed'",
                [],
            )
            .unwrap();
        assert_eq!(store.summaries().unwrap()["shed"].topic, None);
    }

    #[test]
    fn settings_and_pins_survive_a_reopen() {
        let dir = Dir::new("reopen");
        let path = dir.0.join("nested").join(DB_FILE);
        let changed = Settings {
            skin: Skin::Starship,
            overlay: true,
            animations: false,
            tile_size: TileSize::Small,
            text_size: 130,
            font: PanelFont::Geist,
            stale_after_s: 120,
            ..Settings::default()
        };
        {
            let store = Store::open(&path).unwrap();
            assert_eq!(store.settings().unwrap(), Settings::default());
            store.put_settings(&changed).unwrap();
            store
                .update_meta(MetaKind::Session, "s1", 5, |m| m.pinned = true)
                .unwrap();
            store
                .update_meta(MetaKind::Project, "garden", 6, |m| {
                    m.tags = vec!["a".into()];
                    m.note = "n".into();
                })
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        assert_eq!(store.settings().unwrap(), changed);
        let s1 = store.meta(MetaKind::Session, "s1").unwrap().unwrap();
        assert!(s1.pinned && !s1.done);
        assert_eq!(s1.updated, Some(5));
        let pins = store.pinned().unwrap();
        assert_eq!(pins.len(), 1);
        assert_eq!((pins[0].0, pins[0].1.as_str()), (MetaKind::Session, "s1"));
        let all = store.all_meta().unwrap();
        let garden = &all[&(MetaKind::Project, "garden".to_owned())];
        assert_eq!(
            (garden.tags.clone(), garden.note.as_str()),
            (vec!["a".to_owned()], "n")
        );
        assert_eq!(store.meta(MetaKind::Session, "nope").unwrap(), None);
    }

    #[test]
    fn a_first_write_by_ref_takes_the_bare_ref_and_keeps_its_meta() {
        let store = Store::open_in_memory().unwrap();
        store
            .update_meta(MetaKind::Session, "s1", 1, |m| {
                m.pinned = true;
                m.note = "kept".into();
            })
            .unwrap();
        let m = store
            .update_meta(MetaKind::Session, "opencode:s1", 2, |m| m.done = true)
            .unwrap();
        assert!(m.pinned && m.done && m.note == "kept", "{m:?}");
        assert_eq!(store.meta(MetaKind::Session, "s1").unwrap(), None);
        // Once placed, another agent's session with the id starts with its own meta.
        let other = store
            .update_meta(MetaKind::Session, "agy:s1", 3, |m| m.done = true)
            .unwrap();
        assert!(!other.pinned && other.note.is_empty(), "{other:?}");
    }

    #[test]
    fn update_meta_changes_only_what_it_is_given() {
        let store = Store::open_in_memory().unwrap();
        store
            .update_meta(MetaKind::Session, "s", 1, |m| {
                m.pinned = true;
                m.tags = vec!["x".into()];
            })
            .unwrap();
        let m = store
            .update_meta(MetaKind::Session, "s", 2, |m| m.done = true)
            .unwrap();
        assert!(m.pinned && m.done);
        assert_eq!(m.tags, vec!["x".to_owned()]);
        assert_eq!(m.updated, Some(2));
        // Unpinned: off the pinned list, the rest kept.
        store
            .update_meta(MetaKind::Session, "s", 3, |m| m.pinned = false)
            .unwrap();
        assert!(store.pinned().unwrap().is_empty());
        assert!(store.meta(MetaKind::Session, "s").unwrap().unwrap().done);
        // Same ref, other kind: its own entry.
        assert_eq!(store.meta(MetaKind::Project, "s").unwrap(), None);
    }

    #[test]
    fn pinned_lists_the_longest_pinned_first() {
        let store = Store::open_in_memory().unwrap();
        for (r, at) in [("b", 30), ("a", 20), ("c", 10)] {
            store
                .update_meta(MetaKind::Session, r, at, |m| m.pinned = true)
                .unwrap();
        }
        let refs = || -> Vec<String> { store.pinned().unwrap().into_iter().map(|p| p.1).collect() };
        assert_eq!(refs(), ["c", "a", "b"]);
        // Other edits, and pinning again, keep the order.
        store
            .update_meta(MetaKind::Session, "c", 40, |m| m.done = true)
            .unwrap();
        store
            .update_meta(MetaKind::Session, "a", 50, |m| m.pinned = true)
            .unwrap();
        assert_eq!(refs(), ["c", "a", "b"]);
        // Unpinned and pinned again: last.
        store
            .update_meta(MetaKind::Session, "c", 60, |m| m.pinned = false)
            .unwrap();
        store
            .update_meta(MetaKind::Session, "c", 70, |m| m.pinned = true)
            .unwrap();
        assert_eq!(refs(), ["a", "b", "c"]);
    }

    #[test]
    fn bad_stored_settings_keep_their_defaults_and_are_logged() {
        let mut store = Store::open_in_memory().unwrap();
        let lines = logged(&mut store);
        {
            let conn = store.conn();
            for (k, v) in [
                ("skin", "\"starship\""),
                ("overlay", "not json"),
                ("stale_after_s", "1"),
                ("animations", "\"yes\""),
                ("tile_size", "\"huge\""),
                ("text_size", "300"),
                ("font", "\"comic_sans\""),
                ("refresh_s", "5"),
            ] {
                conn.execute(
                    "INSERT INTO settings (key, value) VALUES (?1, ?2)",
                    params![k, v],
                )
                .unwrap();
            }
        }
        let s = store.settings().unwrap();
        assert_eq!(
            s,
            Settings {
                skin: Skin::Starship,
                ..Settings::default()
            }
        );
        let text = lines.lock().unwrap().join("\n");
        for word in [
            "overlay",
            "stale_after_s",
            "animations",
            "tile_size",
            "text_size",
            "font",
            "refresh_s",
        ] {
            assert!(text.contains(word), "{word} not logged: {text}");
        }
        // Read again: the same problems aren't logged again.
        let n = lines.lock().unwrap().len();
        assert_eq!(store.settings().unwrap().skin, Skin::Starship);
        assert_eq!(lines.lock().unwrap().len(), n);
    }

    #[test]
    fn an_unreadable_db_is_an_error_not_a_panic() {
        let dir = Dir::new("garbage");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(DB_FILE);
        std::fs::write(
            &path,
            b"this is not a sqlite database, just text that is long enough",
        )
        .unwrap();
        let e = Store::open(&path).unwrap_err();
        assert!(matches!(e, StoreError::Sqlite(_)), "{e}");
        // A path that can't be a DB (its parent is a file).
        let e = Store::open(&path.join(DB_FILE)).unwrap_err();
        assert!(matches!(e, StoreError::Io(_)), "{e}");
    }

    #[test]
    fn a_failing_read_falls_back_to_the_defaults_and_is_logged() {
        let mut store = Store::open_in_memory().unwrap();
        let lines = logged(&mut store);
        store
            .put_settings(&Settings {
                overlay: true,
                ..Settings::default()
            })
            .unwrap();
        store.conn().execute_batch("DROP TABLE settings").unwrap();
        assert_eq!(store.settings_or_default(), Settings::default());
        assert!(lines.lock().unwrap()[0].contains("using the defaults"));
    }

    #[test]
    fn a_newer_schema_is_refused_and_left_alone() {
        let dir = Dir::new("newer");
        let path = dir.0.join(DB_FILE);
        drop(Store::open(&path).unwrap());
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute("UPDATE schema_version SET version = 99", [])
                .unwrap();
        }
        let e = Store::open(&path).unwrap_err();
        assert!(matches!(e, StoreError::Newer { found: 99, .. }), "{e}");
        let conn = Connection::open(&path).unwrap();
        assert_eq!(version(&conn).unwrap(), 99);
    }

    #[test]
    fn class_flips_are_set_cleared_and_survive_a_reopen() {
        let dir = Dir::new("flips");
        let path = dir.0.join(DB_FILE);
        {
            let store = Store::open(&path).unwrap();
            assert!(store.class_overrides().unwrap().is_empty());
            store
                .set_class_override("garden", Some(Class::Work), 1)
                .unwrap();
            store
                .set_class_override("toys", Some(Class::Work), 2)
                .unwrap();
            // Flipped back the other way, then one cleared.
            store
                .set_class_override("toys", Some(Class::Personal), 3)
                .unwrap();
            store
                .set_class_override("shed", Some(Class::Personal), 4)
                .unwrap();
            store.set_class_override("shed", None, 5).unwrap();
            // Clearing a project with no flip is not an error.
            store.set_class_override("nothing", None, 6).unwrap();
        }
        let store = Store::open(&path).unwrap();
        let flips = store.class_overrides().unwrap();
        assert_eq!(
            flips.into_iter().collect::<Vec<_>>(),
            [
                ("garden".to_owned(), Class::Work),
                ("toys".to_owned(), Class::Personal)
            ]
        );
        assert_eq!(store.class_override("garden").unwrap(), Some(Class::Work));
        assert_eq!(store.class_override("shed").unwrap(), None);
    }

    #[test]
    fn a_version_1_db_gains_the_flip_table_and_keeps_its_rows() {
        let dir = Dir::new("v1");
        let path = dir.0.join(DB_FILE);
        std::fs::create_dir_all(&dir.0).unwrap();
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(MIGRATIONS[0]).unwrap();
            conn.execute_batch(
                "CREATE TABLE schema_version (version INTEGER NOT NULL);
                 INSERT INTO schema_version (version) VALUES (1);
                 INSERT INTO user_meta (kind, ref, pinned) VALUES ('session', 's1', 1);",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        assert!(store.meta(MetaKind::Session, "s1").unwrap().unwrap().pinned);
        store
            .set_class_override("garden", Some(Class::Work), 1)
            .unwrap();
        assert_eq!(store.class_override("garden").unwrap(), Some(Class::Work));
    }

    /// A store as the release before plugins left it (version 6): s1 indexed under opencode, s2
    /// under Claude Code and agy, s3 not indexed; each pinned.
    fn pre_plugins_store(path: &Path) {
        let conn = Connection::open(path).unwrap();
        for sql in &MIGRATIONS[..6] {
            conn.execute_batch(sql).unwrap();
        }
        conn.execute_batch(
            "CREATE TABLE schema_version (version INTEGER NOT NULL);
             INSERT INTO schema_version (version) VALUES (6);
             INSERT INTO user_meta (kind, ref, pinned, pinned_at, held_at, hold_note)
                 VALUES ('session', 's1', 1, 5, 9, 'later'), ('session', 's2', 1, 6, NULL, NULL),
                        ('session', 's3', 1, 7, NULL, NULL), ('project', 's1', 1, 8, NULL, NULL);
             INSERT INTO search_session (provider, id, meta_hash, text_hash, account, class)
                 VALUES ('opencode', 's1', 0, 0, 'a', 'personal'),
                        ('claude_code', 's2', 0, 0, 'a', 'personal'),
                        ('agy', 's2', 0, 0, 'a', 'personal');",
        )
        .unwrap();
    }

    fn session_refs(store: &Store) -> Vec<String> {
        let mut refs: Vec<String> = store
            .pinned()
            .unwrap()
            .into_iter()
            .filter(|(k, ..)| *k == MetaKind::Session)
            .map(|(_, r, _)| r)
            .collect();
        refs.sort();
        refs
    }

    #[test]
    fn the_plugins_migration_keys_session_meta_by_provider_and_backs_the_store_up_once() {
        let dir = Dir::new("plugins");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(DB_FILE);
        pre_plugins_store(&path);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            session_refs(&store),
            ["agy:s2", "claude_code:s2", "opencode:s1", "s3"]
        );
        let s1 = store
            .meta(MetaKind::Session, "opencode:s1")
            .unwrap()
            .unwrap();
        assert_eq!(
            (s1.held_at, s1.hold_note.as_deref()),
            (Some(9), Some("later"))
        );
        assert!(store.meta(MetaKind::Project, "s1").unwrap().is_some());
        assert_eq!(
            store
                .migration_marker(SUMMARY_PROVIDER_MARKER)
                .unwrap()
                .as_deref(),
            Some("agy")
        );
        // The backup is the store as it was.
        let backup = beside(&path, PLUGINS_BACKUP);
        let old = Connection::open(&backup).unwrap();
        assert_eq!(version(&old).unwrap(), 6);
        let bare: i64 = old
            .query_row("SELECT COUNT(*) FROM user_meta WHERE ref = 's1'", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(bare, 2);
        drop(old);
        // What moved, for `doctor`: s1 to opencode, s2 copied to two providers, s3 kept bare.
        assert_eq!(
            read_plugins_report(&path).unwrap(),
            Some(PluginsReport {
                moved: 1,
                copied: 1,
                bare: 1
            })
        );
        // The step done: the marker goes; a reopen changes nothing and keeps the backup.
        store
            .clear_migration_marker(SUMMARY_PROVIDER_MARKER)
            .unwrap();
        let before = std::fs::read(&backup).unwrap();
        drop(store);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.migration_marker(SUMMARY_PROVIDER_MARKER).unwrap(),
            None
        );
        assert_eq!(std::fs::read(&backup).unwrap(), before);
        // s3, seen by a sync for the first time, takes its ref.
        let row = Arc::new(Row {
            session: crate::model::Session {
                id: "s3".into(),
                provider: crate::providers::agy::ID,
                ..crate::model::tests::sample_session()
            },
            status: None,
            owner: None,
            record: None,
            resume: None,
            prose: None,
        });
        store
            .sync_search(&[row], &Default::default(), &mut SearchSync::default())
            .unwrap();
        assert_eq!(
            session_refs(&store),
            ["agy:s2", "agy:s3", "claude_code:s2", "opencode:s1"]
        );
    }

    #[test]
    fn an_upgraded_store_gives_the_config_file_summary_provider_agy_once() {
        let dir = Dir::new("marker");
        std::fs::create_dir_all(&dir.0).unwrap();
        let (path, file) = (dir.0.join(DB_FILE), dir.0.join("config.json"));
        pre_plugins_store(&path);
        // As a CLI command left it: migrated, the config file not touched.
        drop(Store::open(&path).unwrap());
        assert!(!file.exists());
        let store = Store::open(&path).unwrap();
        let log = store.plugins_config_steps(&file);
        assert_eq!(log, ["[config] summary_provider set to agy"]);
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!(v["summary_provider"], "agy");
        // Deleted by the user: never given back.
        std::fs::write(&file, "{}").unwrap();
        assert!(store.plugins_config_steps(&file).is_empty());
        drop(store);
        assert!(
            Store::open(&path)
                .unwrap()
                .plugins_config_steps(&file)
                .is_empty()
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        // A file that names another provider keeps it.
        let other = dir.0.join("other.json");
        std::fs::write(
            &other,
            r#"{"summary_provider": "opencode", "claude_dir": "/c"}"#,
        )
        .unwrap();
        let path2 = dir.0.join("two.db");
        pre_plugins_store(&path2);
        let log = Store::open(&path2).unwrap().plugins_config_steps(&other);
        assert_eq!(log.len(), 1, "{log:?}");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&other).unwrap()).unwrap();
        assert_eq!(v["summary_provider"], "opencode");
        assert_eq!(v["plugins"]["claude_code"]["settings"]["claude_dir"], "/c");
        assert!(dir.0.join("other.json.pre-plugins").exists());
    }

    /// A P1 store (version 7) is copied to `pre-p2` before the trust store is added, and keeps
    /// its meta; a pre-P1 store gets both backups; a new one neither. Rolling back to P1 is
    /// restoring `pre-p2` by hand (design §14 P2), so the copy must be a P1 store.
    #[test]
    fn the_trust_store_migration_takes_pre_p2_first() {
        let dir = Dir::new("pre-p2");
        std::fs::create_dir_all(&dir.0).unwrap();
        let path = dir.0.join(DB_FILE);
        {
            let conn = Connection::open(&path).unwrap();
            for sql in &MIGRATIONS[..7] {
                conn.execute_batch(sql).unwrap();
            }
            conn.execute_batch(
                "CREATE TABLE schema_version (version INTEGER NOT NULL);
                 INSERT INTO schema_version (version) VALUES (7);
                 INSERT INTO user_meta (kind, ref, pinned, pinned_at)
                     VALUES ('session', 'agy:s1', 1, 5);",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        assert!(!beside(&path, PLUGINS_BACKUP).exists());
        let old = Connection::open(beside(&path, P2_BACKUP)).unwrap();
        assert_eq!(version(&old).unwrap(), 7);
        let has: bool = old
            .query_row(
                "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE name = 'plugin_trust')",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!has);
        let pins: i64 = old
            .query_row("SELECT COUNT(*) FROM user_meta WHERE pinned", [], |r| {
                r.get(0)
            })
            .unwrap();
        assert_eq!(pins, 1);
        store
            .approve_plugin("example", "/p/example", "h1", 10)
            .unwrap();
        assert_eq!(store.plugin_approvals().unwrap()[0].1.hash, "h1");
        store
            .approve_plugin("example", "/p/example", "h2", 11)
            .unwrap();
        assert_eq!(store.plugin_approvals().unwrap().len(), 1);
        assert!(store.revoke_plugin("example").unwrap());
        assert!(!store.revoke_plugin("example").unwrap());
        drop(store);
        // Opening again takes nothing.
        let mtime = std::fs::metadata(beside(&path, P2_BACKUP))
            .unwrap()
            .modified()
            .unwrap();
        Store::open(&path).unwrap();
        assert_eq!(
            std::fs::metadata(beside(&path, P2_BACKUP))
                .unwrap()
                .modified()
                .unwrap(),
            mtime
        );

        let both = dir.0.join("old.db");
        pre_plugins_store(&both);
        Store::open(&both).unwrap();
        assert!(beside(&both, PLUGINS_BACKUP).exists() && beside(&both, P2_BACKUP).exists());
        let fresh = dir.0.join("fresh.db");
        Store::open(&fresh).unwrap();
        assert!(!beside(&fresh, P2_BACKUP).exists());
    }

    #[test]
    fn a_new_store_gets_no_marker_and_no_backup() {
        let dir = Dir::new("fresh");
        let path = dir.0.join(DB_FILE);
        let store = Store::open(&path).unwrap();
        assert_eq!(
            store.migration_marker(SUMMARY_PROVIDER_MARKER).unwrap(),
            None
        );
        assert!(!beside(&path, PLUGINS_BACKUP).exists());
        drop(store);
        assert_eq!(read_plugins_report(&path).unwrap(), None);
        assert_eq!(read_plugins_report(&dir.0.join("none.db")).unwrap(), None);
    }

    #[test]
    fn two_openers_of_a_pre_plugins_store_at_once_leave_one_good_backup() {
        for round in 0..5 {
            let dir = Dir::new(&format!("race-{round}"));
            std::fs::create_dir_all(&dir.0).unwrap();
            let path = dir.0.join(DB_FILE);
            pre_plugins_store(&path);
            let go = Arc::new(std::sync::Barrier::new(2));
            let openers: Vec<_> = (0..2)
                .map(|_| {
                    let (path, go) = (path.clone(), Arc::clone(&go));
                    std::thread::spawn(move || {
                        go.wait();
                        Store::open(&path).map(|s| s.schema_version().unwrap())
                    })
                })
                .collect();
            for o in openers {
                assert_eq!(o.join().unwrap().unwrap(), SCHEMA_VERSION);
            }
            let old = Connection::open(beside(&path, PLUGINS_BACKUP)).unwrap();
            assert_eq!(version(&old).unwrap(), 6, "round {round}");
            let names: Vec<String> = std::fs::read_dir(&dir.0)
                .unwrap()
                .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(!names.iter().any(|n| n.ends_with(".tmp")), "{names:?}");
        }
    }

    #[test]
    fn openers_that_find_the_backup_taken_migrate_one_at_a_time() {
        // An opener that comes after another took the backup skips the lock file; its
        // migration still waits for the other's rather than failing on a stale read.
        for round in 0..10 {
            let dir = Dir::new(&format!("late-{round}"));
            std::fs::create_dir_all(&dir.0).unwrap();
            let path = dir.0.join(DB_FILE);
            pre_plugins_store(&path);
            std::fs::copy(&path, beside(&path, PLUGINS_BACKUP)).unwrap();
            let go = Arc::new(std::sync::Barrier::new(4));
            let openers: Vec<_> = (0..4)
                .map(|_| {
                    let (path, go) = (path.clone(), Arc::clone(&go));
                    std::thread::spawn(move || {
                        go.wait();
                        Store::open(&path).map(|s| s.schema_version().unwrap())
                    })
                })
                .collect();
            for o in openers {
                assert_eq!(o.join().unwrap().unwrap(), SCHEMA_VERSION, "round {round}");
            }
        }
    }

    #[test]
    fn migrating_twice_changes_nothing() {
        let dir = Dir::new("twice");
        let path = dir.0.join(DB_FILE);
        drop(Store::open(&path).unwrap());
        let store = Store::open(&path).unwrap();
        let rows: i64 = store
            .conn()
            .query_row("SELECT COUNT(*) FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!((rows, store.schema_version().unwrap()), (1, SCHEMA_VERSION));
    }

    #[test]
    fn the_bundled_sqlite_has_fts5_with_the_planned_tokenizer() {
        // Phase 6's search table; checked now so a build without FTS5 fails early.
        let store = Store::open_in_memory().unwrap();
        let conn = store.conn();
        conn.execute_batch(
            "CREATE VIRTUAL TABLE temp.probe USING fts5(text, tokenize = \"unicode61 tokenchars '-_'\");
             INSERT INTO temp.probe (text) VALUES ('fix the switch-yard parser_v2');",
        )
        .unwrap();
        let hits: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM temp.probe WHERE probe MATCH '\"switch-yard\"'",
                [],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(hits, 1);
    }
}
