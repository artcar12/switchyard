//! Host services (plugin design §5 Host services): the only way a plugin reads anything. Every
//! path is canonicalized and refused unless it is inside the plugin's effective read roots
//! (symlinks followed on both sides, `Roots::check`); files open FIFO-safe (`open_regular`), and
//! every read, listing and query is bounded.
//!
//! Errors carry a code the SDK's `HostError` exposes: `outside`, `not_found`, `not_regular`,
//! `too_large`, `invalid` or `io`. A refused path's message names no file outside the roots.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::{Map, Value, json};

use super::host::{Host, PluginEntry};
use super::manifest::SettingType;
use super::roots::{self, ProcessEnv, Refusal, Roots};
use crate::platform::{ProcStart, Recorded};

/// Default and largest `fs.read` sizes.
pub const READ_DEFAULT: u64 = 1024 * 1024;
pub const READ_MAX: u64 = 32 * 1024 * 1024;
/// Largest `jsonl.tail`.
pub const TAIL_MAX: u64 = 8 * 1024 * 1024;
/// Most entries `fs.list` and `fs.walk` return, and the deepest walk.
pub const LIST_MAX: usize = 20_000;
pub const WALK_DEPTH_MAX: u64 = 16;
/// Most rows and largest result (bytes of cell text and blobs) of one `sqlite.query`.
pub const SQL_ROWS_MAX: usize = 50_000;
pub const SQL_BYTES_MAX: usize = 32 * 1024 * 1024;
/// The longest one query may run.
#[cfg(not(test))]
pub const SQL_TIME_MAX: std::time::Duration = std::time::Duration::from_secs(10);
#[cfg(test)]
pub const SQL_TIME_MAX: std::time::Duration = std::time::Duration::from_secs(1);
/// Most pids in one `proc.lookup`, and the longest ancestor chain it walks.
pub const LOOKUP_MAX: usize = 256;
/// The most paths one `fs.stat_many` takes.
pub const STAT_MANY_MAX: usize = 4096;
pub const ANCESTORS_MAX: usize = 64;

/// A service's answer: JSON, or JSON plus raw bytes (a binary frame).
pub enum Reply {
    Json(Value),
    Bytes(Map<String, Value>, Vec<u8>),
}

pub struct Served(pub Reply);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceError {
    pub code: &'static str,
    pub message: String,
}

impl ServiceError {
    fn new(code: &'static str, message: impl Into<String>) -> ServiceError {
        ServiceError {
            code,
            message: message.into(),
        }
    }
    pub fn invalid(message: impl Into<String>) -> ServiceError {
        Self::new("invalid", message)
    }
    fn outside() -> ServiceError {
        Self::new("outside", "not under the plugin's read roots")
    }
    fn io(e: &std::io::Error) -> ServiceError {
        if crate::providers::not_regular(e) {
            return Self::new("not_regular", "not a regular file");
        }
        match e.kind() {
            std::io::ErrorKind::NotFound => Self::new("not_found", "not found"),
            _ => Self::new("io", format!("{}", e.kind())),
        }
    }
}

type Out = Result<Served, ServiceError>;

fn json(v: Value) -> Out {
    Ok(Served(Reply::Json(v)))
}

/// The plugin's read roots under its current settings.
pub fn read_roots(entry: &PluginEntry) -> Roots {
    roots::read_roots(&entry.manifest, &entry.settings, &ProcessEnv)
}

/// The settings a plugin sees: each declared setting's value (the user's, else this OS's
/// default) with its paths expanded, plus any undeclared ones the user set, as written.
pub fn settings_view(entry: &PluginEntry) -> Value {
    let m = &entry.manifest;
    let mut out = Map::new();
    for (k, v) in &entry.settings {
        if m.setting(k).is_none() {
            out.insert(k.clone(), v.clone());
        }
    }
    for s in &m.settings {
        let Some(v) = roots::setting_value(m, &entry.settings, &s.name) else {
            continue;
        };
        let expand = |p: &str| {
            roots::expand(p, &ProcessEnv)
                .map(|p| Value::String(p.display().to_string()))
                .unwrap_or(Value::Null)
        };
        let v = match s.kind {
            SettingType::Path => v.as_str().map_or(Value::Null, expand),
            SettingType::Paths => Value::Array(
                v.as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(expand)
                    .collect(),
            ),
        };
        out.insert(s.name.clone(), v);
    }
    Value::Object(out)
}

fn str_param<'a>(p: &'a Value, k: &str) -> Result<&'a str, ServiceError> {
    p[k].as_str()
        .ok_or_else(|| ServiceError::invalid(format!("{k} must be a string")))
}

fn u64_param(p: &Value, k: &str, default: u64) -> Result<u64, ServiceError> {
    match &p[k] {
        Value::Null => Ok(default),
        v => v
            .as_u64()
            .ok_or_else(|| ServiceError::invalid(format!("{k} must be a whole number"))),
    }
}

/// A plugin's read roots and the folders they granted a moment ago (`Host::granted_read_roots`),
/// so a call checks its paths without working the grant out again. A path that grant leaves
/// outside is checked again against the grant as it is now, so a root that has just appeared
/// is read at once.
pub struct Granted {
    pub roots: Roots,
    pub dirs: Arc<Vec<PathBuf>>,
    /// The grant as it is now, worked out at the first path `dirs` leaves outside.
    now: std::sync::OnceLock<Vec<PathBuf>>,
}

impl Granted {
    /// What `roots` grant now.
    #[cfg(test)]
    fn now(roots: Roots) -> Granted {
        let dirs = Arc::new(roots.granted());
        Granted::new(roots, dirs)
    }

    fn new(roots: Roots, dirs: Arc<Vec<PathBuf>>) -> Granted {
        Granted {
            roots,
            dirs,
            now: std::sync::OnceLock::new(),
        }
    }

    fn check(&self, path: &Path) -> Result<PathBuf, ServiceError> {
        let r = match self.roots.check_in(path, &self.dirs) {
            Err(Refusal::Outside) => self
                .roots
                .check_in(path, self.now.get_or_init(|| self.roots.granted())),
            r => r,
        };
        r.map_err(|r| match r {
            Refusal::Outside => ServiceError::outside(),
            Refusal::NotFound => ServiceError::new("not_found", "not found"),
        })
    }
}

/// `path` checked against the read roots: its canonical form.
fn checked(roots: &Granted, p: &Value) -> Result<PathBuf, ServiceError> {
    roots.check(Path::new(str_param(p, "path")?))
}

fn mtime_ms(md: &std::fs::Metadata) -> Value {
    md.modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(Value::Null, |d| json!(d.as_millis() as i64))
}

fn kind(ft: std::fs::FileType) -> &'static str {
    if ft.is_file() {
        "file"
    } else if ft.is_dir() {
        "dir"
    } else {
        "other"
    }
}

/// A stat as the SDK's `Stat`: kind, size, mtime in ms, and for "did it change" checks the inode
/// and the mtime to the nanosecond (as text: it doesn't fit a JSON number exactly).
fn stat_json(md: &std::fs::Metadata) -> Map<String, Value> {
    use std::os::unix::fs::MetadataExt as _;
    let mut m = Map::new();
    m.insert("kind".into(), json!(kind(md.file_type())));
    m.insert("size".into(), json!(md.len()));
    m.insert("mtime_ms".into(), mtime_ms(md));
    m.insert("ino".into(), json!(md.ino()));
    let ns = i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec());
    m.insert("mtime_ns".into(), json!(ns.to_string()));
    m
}

fn granted(host: &Host, entry: &PluginEntry) -> Granted {
    let (roots, dirs) = host.granted_read_roots(entry);
    Granted::new(roots, dirs)
}

/// Run service `method` for plugin `entry`.
pub fn handle(host: &Host, entry: &PluginEntry, method: &str, p: &Value) -> Out {
    match method {
        "settings.get" => json(settings_view(entry)),
        // As they are now (once an index, not worth a stale answer).
        "roots.list" => json(json!(
            read_roots(entry)
                .granted()
                .iter()
                .map(|p| p.display().to_string())
                .collect::<Vec<_>>()
        )),
        "fs.stat" => {
            let path = checked(&granted(host, entry), p)?;
            let md = std::fs::metadata(&path).map_err(|e| ServiceError::io(&e))?;
            json(Value::Object(stat_json(&md)))
        }
        "fs.stat_many" => fs_stat_many(&granted(host, entry), p),
        "fs.list" => fs_list(&granted(host, entry), p),
        "fs.walk" => fs_walk(&granted(host, entry), p),
        "fs.read" => fs_read(&granted(host, entry), p),
        "jsonl.tail" => jsonl_tail(&granted(host, entry), p),
        "sqlite.query" => sqlite_query(&granted(host, entry), p),
        "proc.lookup" => proc_lookup(host, p),
        "proc.same_start" => {
            let (a, b) = (start_param(&p["a"])?, start_param(&p["b"])?);
            json(json!(crate::platform::same_start(a, b)))
        }
        "proc.matches_recorded" => {
            let pid = pid_param(&p["pid"])?;
            let ok = match &p["recorded"] {
                Value::String(s) => {
                    crate::platform::matches_recorded(host.platform(), pid, Recorded::Text(s))
                }
                v => match v.as_i64() {
                    Some(n) => {
                        crate::platform::matches_recorded(host.platform(), pid, Recorded::Int(n))
                    }
                    None => return Err(ServiceError::invalid("recorded must be text or a number")),
                },
            };
            json(json!(ok))
        }
        _ => Err(ServiceError::new("invalid", format!("no service {method}"))),
    }
}

/// `fs.stat` for many paths in one call (one round trip for a reader that stats every
/// session's file each pass): each answer is a stat, or `{"error": code}`.
fn fs_stat_many(roots: &Granted, p: &Value) -> Out {
    let paths = p["paths"]
        .as_array()
        .ok_or_else(|| ServiceError::invalid("paths must be a list"))?;
    if paths.len() > STAT_MANY_MAX {
        return Err(ServiceError::new(
            "too_large",
            format!("at most {STAT_MANY_MAX} paths"),
        ));
    }
    let mut out = Vec::with_capacity(paths.len());
    for v in paths {
        let one = v
            .as_str()
            .ok_or_else(|| ServiceError::invalid("paths must be strings"))
            .and_then(|p| roots.check(Path::new(p)))
            .and_then(|path| std::fs::metadata(&path).map_err(|e| ServiceError::io(&e)));
        out.push(match one {
            Ok(md) => Value::Object(stat_json(&md)),
            Err(e) => json!({ "error": e.code }),
        });
    }
    json(Value::Array(out))
}

fn fs_list(roots: &Granted, p: &Value) -> Out {
    let dir = checked(roots, p)?;
    let rd = std::fs::read_dir(&dir).map_err(|e| ServiceError::io(&e))?;
    let mut out = Vec::new();
    for e in rd.flatten() {
        if out.len() >= LIST_MAX {
            return Err(ServiceError::new(
                "too_large",
                format!("more than {LIST_MAX} entries"),
            ));
        }
        let Ok(md) = e.metadata() else { continue };
        let mut m = stat_json(&md);
        m.insert("name".into(), json!(e.file_name().to_string_lossy()));
        out.push(Value::Object(m));
    }
    json(Value::Array(out))
}

/// A walk below `path`, `depth` levels. Symlinks aren't followed (they are listed as `other`),
/// so a walk never leaves the folder it started in.
fn fs_walk(roots: &Granted, p: &Value) -> Out {
    let base = checked(roots, p)?;
    let depth = u64_param(p, "depth", 8)?.min(WALK_DEPTH_MAX);
    let mut out = Vec::new();
    let mut stack = vec![(base.clone(), 0u64)];
    while let Some((dir, d)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.flatten() {
            if out.len() >= LIST_MAX {
                return Err(ServiceError::new(
                    "too_large",
                    format!("more than {LIST_MAX} entries"),
                ));
            }
            let Ok(md) = e.metadata() else { continue };
            let path = e.path();
            let rel = path.strip_prefix(&base).unwrap_or(&path);
            let mut m = stat_json(&md);
            m.insert("path".into(), json!(rel.to_string_lossy()));
            out.push(Value::Object(m));
            if md.is_dir() && d + 1 < depth {
                stack.push((path, d + 1));
            }
        }
    }
    json(Value::Array(out))
}

fn open_checked(path: &Path) -> Result<(std::fs::File, std::fs::Metadata), ServiceError> {
    let f = crate::providers::open_regular(path).map_err(|e| ServiceError::io(&e))?;
    let md = f.metadata().map_err(|e| ServiceError::io(&e))?;
    Ok((f, md))
}

fn fs_read(roots: &Granted, p: &Value) -> Out {
    let path = checked(roots, p)?;
    let offset = u64_param(p, "offset", 0)?;
    let max = u64_param(p, "max", READ_DEFAULT)?;
    if max > READ_MAX {
        return Err(ServiceError::new(
            "too_large",
            format!("max is at most {READ_MAX} bytes"),
        ));
    }
    let (mut f, md) = open_checked(&path)?;
    let len = md.len();
    // Sized for what's there, so a large read doesn't double its buffer on the way (SY-44.12:
    // the engine kept the freed doublings of the Claude plugin's first index as resident memory).
    let want = usize::try_from(len.saturating_sub(offset).min(max)).unwrap_or(0);
    let mut bytes = Vec::with_capacity(want);
    if offset < len {
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| ServiceError::io(&e))?;
        (&mut f)
            .take(max)
            .read_to_end(&mut bytes)
            .map_err(|e| ServiceError::io(&e))?;
    }
    let mut meta = Map::new();
    meta.insert("size".into(), json!(len));
    meta.insert("mtime_ms".into(), mtime_ms(&md));
    meta.insert(
        "truncated".into(),
        json!(offset.saturating_add(bytes.len() as u64) < len),
    );
    Ok(Served(Reply::Bytes(meta, bytes)))
}

/// The last complete lines in the final `max_bytes` of a file: a line cut by the window's start
/// is dropped, as is an unfinished last line (the agent may be writing it).
fn jsonl_tail(roots: &Granted, p: &Value) -> Out {
    let path = checked(roots, p)?;
    let max = u64_param(p, "max_bytes", 256 * 1024)?.min(TAIL_MAX);
    let (mut f, md) = open_checked(&path)?;
    let len = md.len();
    let start = len.saturating_sub(max);
    f.seek(SeekFrom::Start(start))
        .map_err(|e| ServiceError::io(&e))?;
    let mut bytes = Vec::new();
    (&mut f)
        .take(len - start)
        .read_to_end(&mut bytes)
        .map_err(|e| ServiceError::io(&e))?;
    let truncated = start > 0;
    if truncated {
        match bytes.iter().position(|&b| b == b'\n') {
            Some(i) => {
                bytes.drain(..=i);
            }
            None => bytes.clear(),
        }
    }
    match bytes.iter().rposition(|&b| b == b'\n') {
        Some(i) => bytes.truncate(i + 1),
        None => bytes.clear(),
    }
    let mut meta = Map::new();
    meta.insert("size".into(), json!(len));
    meta.insert("mtime_ms".into(), mtime_ms(&md));
    meta.insert("truncated".into(), json!(truncated));
    Ok(Served(Reply::Bytes(meta, bytes)))
}

fn sql_value(v: &Value) -> Result<rusqlite::types::Value, ServiceError> {
    use rusqlite::types::Value as V;
    Ok(match v {
        Value::Null => V::Null,
        Value::Bool(b) => V::Integer(i64::from(*b)),
        Value::Number(n) => match n.as_i64() {
            Some(i) => V::Integer(i),
            None => V::Real(n.as_f64().unwrap_or(0.0)),
        },
        Value::String(s) => V::Text(s.clone()),
        _ => {
            return Err(ServiceError::invalid(
                "params are numbers, text, true, false or null",
            ));
        }
    })
}

/// Lock a connection down for a plugin's query: read-only, no ATTACH (a plugin can't open a
/// file outside its roots through SQL), no extension loading.
fn harden(c: &Connection) -> rusqlite::Result<()> {
    c.pragma_update(None, "query_only", true)?;
    c.set_limit(rusqlite::limits::Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    // A read-only query can still run forever (a recursive CTE): stopped after SQL_TIME_MAX,
    // so a plugin can't keep a service thread spinning after its own call timed out.
    let until = std::time::Instant::now() + SQL_TIME_MAX;
    c.progress_handler(10_000, Some(move || std::time::Instant::now() > until))?;
    Ok(())
}

fn run_query(
    c: &Connection,
    sql: &str,
    params: &[rusqlite::types::Value],
) -> Result<Value, ServiceError> {
    harden(c).map_err(|e| ServiceError::new("io", e.to_string()))?;
    let sql_err = |e: rusqlite::Error| match e.sqlite_error_code() {
        Some(rusqlite::ErrorCode::OperationInterrupted) => ServiceError::new(
            "too_large",
            format!("the query ran over {} s", SQL_TIME_MAX.as_secs()),
        ),
        // A copy caught mid-write reads as corrupt: `sqlite_query` copies it again.
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => {
            ServiceError::new(CORRUPT, format!("sqlite: {e}"))
        }
        _ => ServiceError::invalid(format!("sqlite: {e}")),
    };
    let mut stmt = c.prepare(sql).map_err(sql_err)?;
    if !stmt.readonly() {
        return Err(ServiceError::invalid("only read-only statements"));
    }
    let columns: Vec<String> = stmt
        .column_names()
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let n = columns.len();
    let mut rows = stmt
        .query(rusqlite::params_from_iter(params.iter()))
        .map_err(sql_err)?;
    let (mut out, mut bytes) = (Vec::new(), 0usize);
    while let Some(row) = rows.next().map_err(sql_err)? {
        if out.len() >= SQL_ROWS_MAX {
            return Err(ServiceError::new(
                "too_large",
                format!("more than {SQL_ROWS_MAX} rows"),
            ));
        }
        let mut cells = Vec::with_capacity(n);
        for i in 0..n {
            let v = match row.get_ref(i).map_err(sql_err)? {
                ValueRef::Null => Value::Null,
                ValueRef::Integer(i) => json!(i),
                ValueRef::Real(f) => json!(f),
                ValueRef::Text(t) => {
                    bytes += t.len();
                    Value::String(String::from_utf8_lossy(t).into_owned())
                }
                ValueRef::Blob(b) => {
                    bytes += b.len();
                    json!({"blob": b.len()})
                }
            };
            cells.push(v);
        }
        if bytes > SQL_BYTES_MAX {
            return Err(ServiceError::new(
                "too_large",
                format!("more than {SQL_BYTES_MAX} bytes"),
            ));
        }
        out.push(Value::Array(cells));
    }
    Ok(json!({"columns": columns, "rows": out}))
}

/// A read-only query on an SQLite file: opened read-only in place, or (`copy`) through agy's
/// stat, copy, stat-again copy for a store its agent may be writing. One statement; blobs come
/// back as their length only.
fn sqlite_query(roots: &Granted, p: &Value) -> Out {
    let path = checked(roots, p)?;
    let sql = str_param(p, "sql")?;
    let params = match &p["params"] {
        Value::Null => Vec::new(),
        Value::Array(a) => a.iter().map(sql_value).collect::<Result<_, _>>()?,
        _ => return Err(ServiceError::invalid("params must be a list")),
    };
    // FIFO-safe: refuse anything that isn't a regular file before SQLite opens it.
    open_checked(&path)?;
    if p["copy"].as_bool() == Some(true) {
        use crate::providers::agy::copy::{CopyError, RealFs, read_copy};
        let tmp = std::env::temp_dir();
        let mut err = None;
        let r = read_copy(&RealFs, &path, &tmp, |c| match run_query(c, sql, &params) {
            Ok(v) => Ok(v),
            // Torn: handed back as SQLite's own error, so the copy is taken again (agy's reader
            // does the same).
            Err(e) if e.code == CORRUPT => Err(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
                None,
            )),
            Err(e) => {
                err = Some(e);
                Ok(Value::Null)
            }
        });
        if let Some(e) = err {
            return Err(e);
        }
        return match r {
            Ok((v, _)) => json(v),
            Err(CopyError::Missing) => Err(ServiceError::new("not_found", "not found")),
            Err(e) => Err(ServiceError::new("io", e.to_string())),
        };
    }
    let c = open_in_place(&path)?;
    json(run_query(&c, sql, &params).map_err(|e| {
        if e.code == CORRUPT {
            ServiceError::invalid(e.message)
        } else {
            e
        }
    })?)
}

/// How long an in-place read waits on a lock (WAL readers rarely wait; recovery after a crash
/// may).
const IN_PLACE_BUSY: std::time::Duration = std::time::Duration::from_millis(250);

/// An agent's store opened read-only in place, writing nothing to it or next to it (the opencode
/// reader's rule, `providers/opencode/store.rs`). A WAL store (header bytes 18 and 19 are 2) with
/// `-wal` and `-shm` is opened with `readonly_shm`: a plain read-only reader would rebuild a
/// stale wal-index into the agent's `-shm`. A WAL store without them is opened `immutable`: a
/// plain read-only open would create them, or fail. Any other store opens plain read-only.
fn open_in_place(path: &Path) -> Result<Connection, ServiceError> {
    use std::io::Read as _;
    let io = |e: &dyn std::fmt::Display| ServiceError::new("io", format!("sqlite: {e}"));
    let (f, _) = open_checked(path)?;
    let mut header = Vec::with_capacity(20);
    f.take(20).read_to_end(&mut header).map_err(|e| io(&e))?;
    let wal = header.get(18..20) == Some(&[2, 2][..]);
    let sibling = |suffix: &str| {
        let mut s = path.as_os_str().to_owned();
        s.push(suffix);
        PathBuf::from(s)
    };
    let mode = if !wal {
        ""
    } else if sibling("-wal").exists() && sibling("-shm").exists() {
        "&readonly_shm=1"
    } else {
        "&immutable=1"
    };
    let uri = format!("file:{}?mode=ro{mode}", crate::store::sqlite_uri_path(path));
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
        | OpenFlags::SQLITE_OPEN_URI
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let c = Connection::open_with_flags(uri, flags).map_err(|e| io(&e))?;
    c.busy_timeout(IN_PLACE_BUSY).map_err(|e| io(&e))?;
    Ok(c)
}

/// `run_query`'s code for a database that reads as corrupt; never sent to a plugin.
const CORRUPT: &str = "corrupt";

fn pid_param(v: &Value) -> Result<u32, ServiceError> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
        .ok_or_else(|| ServiceError::invalid("a pid is a positive whole number"))
}

fn start_param(v: &Value) -> Result<ProcStart, ServiceError> {
    if !v.is_object() {
        return Err(ServiceError::invalid("a start is {epoch_ms, ticks}"));
    }
    Ok(ProcStart {
        epoch_ms: v["epoch_ms"].as_i64(),
        ticks: v["ticks"].as_u64(),
    })
}

pub fn start_json(s: Option<ProcStart>) -> Value {
    s.map_or(
        Value::Null,
        |s| json!({"epoch_ms": s.epoch_ms, "ticks": s.ticks}),
    )
}

/// pid, ppid, start and executable of `pid`'s ancestors, nearest first.
pub fn ancestors(platform: &dyn crate::platform::Platform, pid: u32) -> Vec<Value> {
    let mut out = Vec::new();
    let mut cur = platform.parent_pid(pid);
    while let Some(p) = cur {
        if p == 0 || out.len() >= ANCESTORS_MAX {
            break;
        }
        let ppid = platform.parent_pid(p);
        out.push(json!({
            "pid": p,
            "ppid": ppid.unwrap_or(0),
            "start": start_json(platform.start_time(p)),
            "exe": platform.exe(p).map(|e| e.path.display().to_string()),
            "matched": false,
        }));
        if ppid == Some(p) {
            break;
        }
        cur = ppid;
    }
    out
}

/// For pids the plugin names: whether each runs, its start, and its ancestors (pid, ppid, start,
/// executable), left out (empty) with `ancestors: false`: the walk is a few system calls per
/// ancestor, and a live read that only checks its pids still run needs none (SY-44.12). Never
/// argv, cwd or open files (§5).
fn proc_lookup(host: &Host, p: &Value) -> Out {
    let pids = p["pids"]
        .as_array()
        .ok_or_else(|| ServiceError::invalid("pids must be a list"))?;
    if pids.len() > LOOKUP_MAX {
        return Err(ServiceError::new(
            "too_large",
            format!("at most {LOOKUP_MAX} pids"),
        ));
    }
    let chain = match &p["ancestors"] {
        Value::Null => true,
        Value::Bool(b) => *b,
        _ => return Err(ServiceError::invalid("ancestors must be a boolean")),
    };
    let platform = host.platform();
    let mut out = Vec::new();
    for v in pids {
        let pid = pid_param(v)?;
        let running = platform.is_alive(pid);
        out.push(json!({
            "pid": pid,
            "running": running,
            "start": start_json(if running { platform.start_time(pid) } else { None }),
            "ancestors": if running && chain { ancestors(platform, pid) } else { Vec::new() },
        }));
    }
    json(Value::Array(out))
}

#[cfg(test)]
mod query_tests {
    use super::*;

    #[test]
    fn a_query_that_runs_forever_is_stopped() {
        let c = Connection::open_in_memory().unwrap();
        let t = std::time::Instant::now();
        let e = run_query(
            &c,
            "WITH RECURSIVE c(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM c) SELECT count(*) FROM c",
            &[],
        )
        .unwrap_err();
        assert_eq!(e.code, "too_large", "{}", e.message);
        assert!(t.elapsed() < SQL_TIME_MAX * 3, "{:?}", t.elapsed());
    }
}

#[cfg(test)]
mod root_tests {
    use super::*;
    use crate::plugins::roots::RootSpec;
    use crate::plugins::testkit::Tmp;

    /// Every file service refuses a path outside its roots and a symlink out of them, and a list
    /// or walk inside a root doesn't follow a link out.
    #[test]
    fn each_file_service_refuses_paths_outside_the_roots() {
        let t = Tmp::new("svc-roots");
        t.write("data/sessions/a.jsonl", "{}\n");
        t.write("data/cookies/c", "synthetic");
        t.write("outside.jsonl", "{}\n");
        let base = std::fs::canonicalize(t.path()).unwrap();
        let root = base.join("data");
        std::os::unix::fs::symlink(base.join("outside.jsonl"), root.join("sessions/out.jsonl"))
            .unwrap();
        std::os::unix::fs::symlink(root.join("cookies"), root.join("sessions/up")).unwrap();
        let roots = Granted::now(Roots {
            specs: vec![RootSpec {
                path: root.clone(),
                subs: Some(vec!["sessions".into()]),
            }],
        });
        let at = |p: &Path| json!({ "path": p.display().to_string(), "sql": "SELECT 1" });
        type Service = fn(&Granted, &Value) -> Out;
        let services: [(&str, Service); 5] = [
            ("fs.list", fs_list),
            ("fs.walk", fs_walk),
            ("fs.read", fs_read),
            ("jsonl.tail", jsonl_tail),
            ("sqlite.query", sqlite_query),
        ];
        for bad in [
            root.join("cookies/c"),
            root.join("cookies"),
            root.clone(),
            base.join("outside.jsonl"),
            root.join("sessions/out.jsonl"),
            root.join("sessions/up"),
            root.join("sessions/up/c"),
        ] {
            assert_eq!(
                checked(&roots, &at(&bad)).unwrap_err().code,
                "outside",
                "{}",
                bad.display()
            );
            for (name, f) in services {
                let Err(e) = f(&roots, &at(&bad)) else {
                    panic!("{name} {} answered", bad.display());
                };
                assert_eq!(e.code, "outside", "{name} {}", bad.display());
            }
        }
        // Inside: the links are listed, not followed.
        let Ok(Served(Reply::Json(v))) = fs_walk(&roots, &at(&root.join("sessions"))) else {
            panic!("walk failed");
        };
        let mut seen: Vec<_> = v
            .as_array()
            .unwrap()
            .iter()
            .map(|e| {
                format!(
                    "{} {}",
                    e["path"].as_str().unwrap(),
                    e["kind"].as_str().unwrap()
                )
            })
            .collect();
        seen.sort();
        assert_eq!(seen, ["a.jsonl file", "out.jsonl other", "up other"]);
    }
}

#[cfg(test)]
mod in_place_tests {
    use super::*;
    use crate::plugins::testkit::Tmp;

    fn listing(dir: &Path) -> Vec<(String, u64)> {
        let mut v: Vec<(String, u64)> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| {
                let md = e.metadata().unwrap();
                (e.file_name().to_string_lossy().into_owned(), md.len())
            })
            .collect();
        v.sort();
        v
    }

    fn count(c: &Connection) -> i64 {
        c.query_row("SELECT count(*) FROM t", [], |r| r.get(0))
            .unwrap()
    }

    /// A WAL store read in place: with its writer open (`-wal` and `-shm` there) the read sees
    /// the WAL's rows and leaves both files as they were; with the writer gone (no `-wal` or
    /// `-shm`) the read creates neither.
    #[test]
    fn an_in_place_read_of_a_wal_store_writes_nothing() {
        let t = Tmp::new("in-place");
        let db = t.path().join("store.db");
        let w = Connection::open(&db).unwrap();
        w.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; CREATE TABLE t(x); \
             INSERT INTO t VALUES (1), (2);",
        )
        .unwrap();
        let before = listing(t.path());
        assert_eq!(before.len(), 3, "{before:?}");
        let c = open_in_place(&db).unwrap();
        assert_eq!(count(&c), 2);
        w.execute("INSERT INTO t VALUES (3)", []).unwrap();
        assert_eq!(count(&c), 3, "a later write is seen");
        drop(c);
        let after = listing(t.path());
        assert_eq!(
            before.iter().map(|(n, _)| n).collect::<Vec<_>>(),
            after.iter().map(|(n, _)| n).collect::<Vec<_>>()
        );
        drop(w);
        let gone = listing(t.path());
        assert_eq!(gone.len(), 1, "{gone:?}");
        let c = open_in_place(&db).unwrap();
        assert_eq!(count(&c), 3);
        drop(c);
        assert_eq!(listing(t.path()), gone);
    }
}

#[cfg(test)]
mod lookup_tests {
    use super::*;
    use crate::plugins::testkit::{Tmp, entry, host};

    /// The grant is kept for `GRANTED_FOR`, but a root that appears inside that time is read at
    /// once, and `roots.list` names it.
    #[test]
    fn a_root_that_appears_is_granted_at_once() {
        let t = Tmp::new("svc-grant");
        let (h, _) = host(t.path());
        let data = std::fs::canonicalize(t.path()).unwrap().join("data");
        let e = entry("sy_test", &data);
        let at = json!({"path": data.display().to_string()});
        let listed = |h: &Host| match handle(h, &e, "roots.list", &json!({})) {
            Ok(Served(Reply::Json(v))) => v,
            _ => panic!("roots.list failed"),
        };
        let Err(refused) = handle(&h, &e, "fs.list", &at) else {
            panic!("listed a folder that isn't there");
        };
        assert_eq!(refused.code, "outside");
        assert_eq!(listed(&h), json!([]));
        std::fs::create_dir_all(&data).unwrap();
        assert!(
            handle(&h, &e, "fs.list", &at).is_ok(),
            "refused within GRANTED_FOR"
        );
        assert_eq!(listed(&h), json!([data.display().to_string()]));
        h.shutdown();
    }

    #[test]
    fn a_lookup_walks_the_ancestors_unless_told_not_to() {
        let t = Tmp::new("svc-lookup");
        let (h, _) = host(t.path());
        let me = std::process::id();
        let ask = |p: Value| match proc_lookup(&h, &p) {
            Ok(Served(Reply::Json(v))) => v,
            Ok(_) => panic!("not JSON"),
            Err(e) => panic!("{}", e.message),
        };
        let full = ask(json!({"pids": [me]}));
        assert_eq!(full[0]["running"], true);
        assert!(!full[0]["ancestors"].as_array().unwrap().is_empty());
        let bare = ask(json!({"pids": [me], "ancestors": false}));
        assert_eq!(bare[0]["running"], true);
        assert_eq!(bare[0]["start"], full[0]["start"]);
        assert_eq!(bare[0]["ancestors"], json!([]));
        assert_eq!(ask(json!({"pids": [me], "ancestors": true})), full);
        let Err(e) = proc_lookup(&h, &json!({"pids": [me], "ancestors": "no"})) else {
            panic!("a string was taken");
        };
        assert_eq!(e.code, "invalid");
        h.shutdown();
    }
}
