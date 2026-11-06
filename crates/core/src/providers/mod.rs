//! The provider layer (spec §3): one `SessionProvider` per coding agent. The engine owns them and
//! calls them; nothing above this layer knows an agent's file formats.
//!
//! A provider is built from the resolved `Config` (paths, account and class inputs, CLI paths) and
//! keeps its own incremental state (per-file mtime and size, transcript scan state, desktop-record
//! cache, a store's last sequence number), so `live` and `index` take `&mut self`. A config reload
//! rebuilds the providers, which costs one full scan.
//!
//! Phase 1 declares the seam only. Phase 2 ports Claude Code (ccsession `reader.py` + `owner.py`,
//! function names kept); phase 5 fills in opencode and agy from research R1.

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::Read as _;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{Path, PathBuf};

use crate::model::{Config, LiveSession, LiveStatus, ProviderId, Session};
use crate::platform::{Platform, ProcInfo};

pub mod agy;
pub mod claude_code;
pub mod opencode;
pub mod prose_tail;
pub mod registry;

pub use prose_tail::{ProseTail, TailLimits};

/// How much `index` reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scan {
    /// Only what changed since the provider's last scan. The first call is always full.
    Changed,
    /// Everything, dropping the provider's incremental state (after an archive write, or when the
    /// engine wants a cold re-read).
    Full,
    /// The engine's quick first read (ccsessiond `prime`, `scan_index(only=...)`): only what the
    /// sessions of the provider's last `live()` need, plus whatever is cheap; everything else is
    /// left for the next `Changed` scan, which then reads it. Otherwise like `Changed`.
    Live,
}

/// An index scan detached from its provider (`SessionProvider::index_job`), so the engine can run
/// it on another thread while the provider keeps answering `live()` from its previous index.
pub type IndexJob = Box<dyn FnOnce() -> IndexResult + Send>;

/// What an `IndexJob` produced, for `SessionProvider::apply_index` of the provider that made it.
pub type IndexResult = Box<dyn Any + Send>;

/// `apply_index` for a provider whose jobs hand back an `IndexDelta` as it is (the engine tests'
/// fake provider).
#[cfg(test)]
pub(crate) fn apply_ready(result: IndexResult) -> Result<IndexDelta, ProviderError> {
    result
        .downcast::<IndexDelta>()
        .map(|d| *d)
        .map_err(|_| ProviderError::Format("index result from another provider".into()))
}

/// What `index` found.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndexDelta {
    /// `sessions` holds every session the provider knows; anything else the engine holds for this
    /// provider is gone. Always true for a full scan.
    pub full: bool,
    /// New or changed sessions (all of them when `full`).
    pub sessions: Vec<Session>,
    /// Ids gone from the store since the last scan (empty when `full`).
    pub removed: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProseRole {
    User,
    Assistant,
}

/// One turn's text, for summaries and search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProseEntry {
    pub role: ProseRole,
    pub text: String,
    /// Epoch ms, when known.
    pub at: Option<i64>,
}

/// Where a session's turns are, detached from its provider (`SessionProvider::prose_source`), so
/// another thread can read them while the engine owns the provider: the engine puts it on the
/// session's rows (`engine::Row::prose`) and the api's session detail reads it off the async
/// runtime.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProseSource {
    pub provider: ProviderId,
    /// Claude Code and agy: the session's transcript; opencode: its DB. With `search`, the dir
    /// the transcript is looked for in.
    pub path: PathBuf,
    pub id: String,
    /// Claude Code, a session the index has no transcript for yet (live, not indexed): `path` is
    /// `<claude_dir>/projects`, and the transcript is `*/<id>.jsonl` under it, looked for when read.
    pub search: bool,
}

impl ProseSource {
    /// The session's newest turns as its provider's `prose` reads them, within `limits`
    /// (`prose_tail`). A transcript that isn't there (yet) has no turns.
    pub fn read_tail(&self, limits: TailLimits) -> Result<ProseTail, ProviderError> {
        match self.provider {
            crate::providers::claude_code::ID => {
                let found;
                let path = if self.search {
                    found = claude_code::find_transcript(&self.path, &self.id);
                    match &found {
                        Some(p) => p,
                        None => return Ok(ProseTail::default()),
                    }
                } else {
                    &self.path
                };
                Ok(prose_tail::jsonl_tail(
                    path,
                    limits,
                    claude_code::prose_line,
                )?)
            }
            crate::providers::opencode::ID => opencode::prose_tail(&self.path, &self.id, limits),
            crate::providers::agy::ID => {
                Ok(prose_tail::jsonl_tail(&self.path, limits, agy::prose_line)?)
            }
            id if crate::providers::registry::manifest(id).is_some_and(|m| m.is_plugin()) => {
                crate::plugins::provider::prose_tail(self, limits)
            }
            _ => Ok(ProseTail::default()),
        }
    }
}

/// Whether `id` can name a file: not empty, no path separator, not `.` or `..`.
pub(crate) fn file_safe_id(id: &str) -> bool {
    !id.is_empty() && !id.contains('/') && id != "." && id != ".."
}

/// The app instance that owns a session (Claude desktop: which account's process to route Open
/// to). opencode and agy fold the owning pid into `live()` instead (R1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    /// The owning app's main process; `None` when that instance isn't running (Open then starts
    /// it from `data_dir`), as ccsession's `owner.pid` null.
    pub pid: Option<u32>,
    /// Its data dir (Claude desktop: `--user-data-dir`, or the default dir when absent).
    pub data_dir: Option<PathBuf>,
}

/// The command that resumes a CLI session in a terminal (spec §3 Resume in a terminal).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeCmd {
    pub cwd: PathBuf,
    /// argv. `argv[0]` is `Config::provider_paths[provider]` when set, else the bare program name.
    pub argv: Vec<String>,
}

#[derive(Debug)]
pub enum ProviderError {
    Io(std::io::Error),
    /// A store or file the provider could read but not understand.
    Format(String),
    /// The read panicked (caught); the message is the panic's.
    Panicked(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ProviderError::Io(e) => write!(f, "i/o error: {e}"),
            ProviderError::Format(m) => write!(f, "unexpected format: {m}"),
            ProviderError::Panicked(m) => write!(f, "panicked: {m}"),
        }
    }
}

impl std::error::Error for ProviderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ProviderError::Io(e) => Some(e),
            ProviderError::Format(_) | ProviderError::Panicked(_) => None,
        }
    }
}

/// The message of a caught panic (`catch_unwind`'s payload).
pub fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        redact_panic(s)
    } else if let Some(s) = payload.downcast_ref::<String>() {
        redact_panic(s)
    } else {
        "(no message)".to_owned()
    }
}

/// A panic message fit for the log: std quotes the data it choked on (a string slice panic
/// quotes the whole string in backticks and the char in single quotes; `unwrap` appends the
/// error's Debug text after "value: "), which can be session text. Backtick spans and
/// single-quoted chars become `…`, the text after "` value: " goes, and the rest is clipped to
/// 200 chars.
pub fn redact_panic(msg: &str) -> String {
    let msg = match msg.find("` value: ") {
        Some(i) => &msg[..i + "` value".len()],
        None => msg,
    };
    let chars: Vec<char> = msg.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        out.push(c);
        // A single quote only quotes a char: 'x' with at most one char (it may be multi-byte
        // text, never more than one char) in between; an apostrophe elsewhere stays.
        let close = match c {
            '`' => chars[i + 1..].iter().position(|&d| d == '`'),
            '\'' => (chars.get(i + 2) == Some(&'\'')).then_some(1),
            _ => None,
        };
        match close {
            Some(n) => {
                out.push('…');
                out.push(c);
                i += n + 2;
            }
            None => i += 1,
        }
    }
    if out.chars().count() > 200 {
        out = out.chars().take(200).collect::<String>() + "…";
    }
    out
}

/// Open a file for reading only if it is a regular file: a FIFO, socket or device would block a
/// read (or never end), so it is refused with `InvalidInput` (`not_regular`). It is stat'ed first,
/// following symlinks as the open does, so nothing else is ever opened: opening a FIFO releases a
/// writer blocked in its own open, and opening a device runs the device's open.
pub(crate) fn open_regular(path: &Path) -> std::io::Result<fs::File> {
    if !fs::metadata(path)?.is_file() {
        return Err(not_regular_error());
    }
    open_stated(path)
}

/// `open_regular` for a path the caller has just stat'ed (`fs::metadata`) as a regular file. The
/// open doesn't block (`O_NONBLOCK`, which changes nothing for a regular file's reads), and the
/// open file is checked again in case the path was replaced since the stat.
pub(crate) fn open_stated(path: &Path) -> std::io::Result<fs::File> {
    let f = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    if f.metadata()?.is_file() {
        Ok(f)
    } else {
        Err(not_regular_error())
    }
}

fn not_regular_error() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file")
}

/// Whether `open_regular` refused a file for not being a regular file.
pub(crate) fn not_regular(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::InvalidInput
}

/// `fs::read` through `open_regular`.
pub(crate) fn read_regular(path: &Path) -> std::io::Result<Vec<u8>> {
    read_all(open_regular(path)?)
}

/// `fs::read` through `open_stated`.
pub(crate) fn read_stated(path: &Path) -> std::io::Result<Vec<u8>> {
    read_all(open_stated(path)?)
}

fn read_all(mut f: fs::File) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    f.read_to_end(&mut out)?;
    Ok(out)
}

impl From<std::io::Error> for ProviderError {
    fn from(e: std::io::Error) -> Self {
        ProviderError::Io(e)
    }
}

/// When each live session's current status began, as a provider keeps it between live reads:
/// by session id, (status, what it waits for, since in epoch ms).
pub type LiveSince = HashMap<String, (LiveStatus, Option<String>, i64)>;

pub trait SessionProvider: Send {
    fn provider(&self) -> ProviderId;

    /// Whether its rows come from a plugin (a plugin provider, or a first-party agent its plugin
    /// reads, P6): the rollback's shadow (`plugins::shadow_run`), which compares a Rust reader's
    /// rows, isn't handed them.
    fn reads_through_plugin(&self) -> bool {
        false
    }

    /// The `status_since` state of its live reads (`LiveSince`), handed to a provider built to
    /// replace this one (a config change, `adopt_live_since`), so a rebuild doesn't make every
    /// live session's status look new. Empty for a provider that keeps none (the default).
    fn live_since(&self) -> LiveSince {
        LiveSince::new()
    }

    /// Take over the `live_since` of the provider this one replaces, before its first live read.
    fn adopt_live_since(&mut self, _since: LiveSince) {}

    /// Whether the rows the engine holds from this provider are a plugin's (a paired slot whose
    /// plugin has read): handed to the provider that replaces it (`adopt_plugin_read`). False
    /// by default.
    fn plugin_read(&self) -> bool {
        false
    }

    /// Take over `plugin_read` from the provider this one replaces, before its first read.
    fn adopt_plugin_read(&mut self, _read: bool) {}

    /// Sessions with a running process, with live status. Called every `LIVE_POLL`.
    ///
    /// `platform` answers per-pid questions now (`is_alive`, `start_time`, `open_files`), as
    /// ccsessiond checks `is_live(pid, procStart)` on every read. `procs` is the engine's process
    /// table, refreshed on a live-set change or every `PROCS_POLL` (every `PROCS_POLL_FAST` when
    /// a provider says `live_needs_procs`), so it may be up to that old: use it for matching
    /// processes to sessions (argv, cwd), not for liveness.
    fn live(
        &mut self,
        platform: &dyn Platform,
        procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError>;

    /// Whether `live` finds its sessions in the process table (opencode and agy, phase 5), so a
    /// new process must show up within the phase 3 bound (≤ 2 s): the engine then re-reads the
    /// table every `PROCS_POLL_FAST`, before the live read. Claude Code finds its sessions in its
    /// live files and keeps the `PROCS_POLL` cadence.
    fn live_needs_procs(&self) -> bool {
        false
    }

    /// Sessions changed since the provider's last scan, or all of them (see `Scan`): `index_job`
    /// run in place, then `apply_index`.
    fn index(&mut self, scan: Scan) -> Result<IndexDelta, ProviderError> {
        let job = self.index_job(scan);
        self.apply_index(job())
    }

    /// The expensive part of `index`, detached: it takes the provider's incremental scan state
    /// with it (the provider keeps what `live()` needs) and may run on another thread. At most
    /// one job per provider is outstanding. A job should catch its own panic and hand the state
    /// back, so `apply_index` can restore it and return `ProviderError::Panicked`; a job that
    /// panics through (the engine catches it) or never comes back costs the next one a re-read
    /// of everything.
    fn index_job(&mut self, scan: Scan) -> IndexJob;

    /// Merge a finished `index_job`'s result back and say what changed (as `index`).
    fn apply_index(&mut self, result: IndexResult) -> Result<IndexDelta, ProviderError>;

    /// The folders whose changes can change this provider's index (SY-44.11): the engine indexes
    /// it after a change under one of them, and on the fallback timer, instead of every
    /// `INDEX_POLL`. A folder not there yet is checked again until it is. `None` (the default):
    /// index every `INDEX_POLL`, as before.
    fn watch_roots(&self) -> Option<Vec<PathBuf>> {
        None
    }

    /// Before an `index_job`: the `watch_roots` changes have been seen under since the last one,
    /// or `None` when that isn't known (a timer or fallback index, a full scan). Plugins pass it
    /// on with the index call.
    fn index_changed(&mut self, _changed: Option<Vec<PathBuf>>) {}

    /// Files the index scans skip because reading them panicked, as "<path>: <panic>", each until
    /// it changes. The rest of the index goes on without them.
    fn index_faults(&self) -> Vec<String> {
        Vec::new()
    }

    /// A failure the provider covers for by serving another reader's rows (a paired slot whose
    /// plugin hasn't read yet): the slot's fault, though its calls succeed. None by default.
    fn covered_fault(&self) -> Option<String> {
        None
    }

    /// The text of a session's turns. Empty when the id is unknown.
    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError>;

    /// Where `prose` reads a session's turns, for a reader on another thread (`ProseSource`).
    /// None when the provider doesn't know the session's turns (the default).
    fn prose_source(&self, _of: &Session) -> Option<ProseSource> {
        None
    }

    /// The app instance that owns a session, if this provider routes Open through one.
    fn owner(&self, of: &Session, procs: &[ProcInfo]) -> Option<Owner>;

    /// `owner` for many sessions against one process table, which a provider can prepare once
    /// (the engine resolves every row whenever the table changes).
    fn owners(&self, of: &[&Session], procs: &[ProcInfo]) -> Vec<Option<Owner>> {
        of.iter().map(|s| self.owner(s, procs)).collect()
    }

    /// How to resume a session in a terminal, if it can be resumed there (spec §3 Resume in a
    /// terminal; the engine puts it on the session's rows as `Row::resume`). argv[0] may be the
    /// bare program name: Open resolves it to an absolute path (`open::find`). None by default.
    fn resume_cmd(&self, _s: &Session) -> Option<ResumeCmd> {
        None
    }

    /// The file an archive writes for an index row (spec §3 Archive: only Claude desktop
    /// records), if the session can be archived.
    fn record(&self, _of: &Session) -> Option<PathBuf> {
        None
    }

    /// Whether a live session takes its indexed row's record (true by default). False for a
    /// plugin's `overlay: false` live row: it is a different record than the indexed one
    /// (plugin design §6), so Archive must not write the indexed row's.
    fn live_keeps_record(&self, _live: &Session) -> bool {
        true
    }
}

/// The first-party providers' ids, in registry order (plugin design §6): today's display order.
pub const FIRST_PARTY: [ProviderId; 3] = [claude_code::ID, opencode::ID, agy::ID];

/// Every provider, in display order, built from the resolved config.
pub fn all(cfg: &Config) -> Vec<Box<dyn SessionProvider>> {
    registry::manifests().iter().map(|m| m.build(cfg)).collect()
}

/// `path` with symlinks resolved as far as it exists: the deepest existing ancestor is
/// `realpath`ed and the rest appended (macOS `/tmp` → `/private/tmp`, also for a run dir that is
/// gone).
pub(crate) fn realish(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut p = path;
    loop {
        if let Ok(real) = fs::canonicalize(p) {
            return rest.iter().rev().fold(real, |acc, c| acc.join(c));
        }
        match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                p = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Whether `path` is under one of `roots` (as given, or resolved).
pub(crate) fn under(path: &Path, roots: &[PathBuf]) -> bool {
    if roots.iter().any(|r| path.starts_with(r)) {
        return true;
    }
    let real = realish(path);
    roots.iter().any(|r| real.starts_with(r))
}

/// argv[0] for `provider`: its configured path, else `default`.
pub(crate) fn program(cfg: &Config, provider: ProviderId, default: &str) -> String {
    cfg.provider_paths
        .get(&provider)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| default.to_owned())
}

/// `resume_cmd` for providers whose resume is `<program> <args...>` in the session's cwd. Every
/// provider's argv carries the session id, which comes from a file on disk: an empty id, or one
/// starting with `-` (it could be read as an option, `--port=…`), has no resume command, whatever
/// form the provider passes it in.
pub(crate) fn resume_in_cwd(s: &Session, argv: Vec<String>) -> Option<ResumeCmd> {
    if s.id.is_empty() || s.id.starts_with('-') {
        return None;
    }
    let cwd = s.cwd.as_deref().filter(|c| !c.is_empty())?;
    Some(ResumeCmd {
        cwd: PathBuf::from(cwd),
        argv,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panic_messages_lose_the_text_they_quote() {
        assert_eq!(
            redact_panic(
                "byte index 5 is not a char boundary; it is inside 'é' (bytes 4..6) of `secret text`"
            ),
            "byte index 5 is not a char boundary; it is inside '…' (bytes 4..6) of `…`"
        );
        assert_eq!(
            redact_panic("called `Result::unwrap()` on an `Err` value: Error(\"secret\")"),
            "called `…` on an `…` value"
        );
        assert_eq!(redact_panic("the scan can't start"), "the scan can't start");
        assert_eq!(redact_panic("unclosed `quote"), "unclosed `quote");
        assert_eq!(redact_panic(&"x".repeat(300)).chars().count(), 201);
    }
    use crate::model::Paths;
    use crate::model::tests::sample_session;
    use crate::platform::native;

    fn config() -> Config {
        Config::defaults(&Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        })
    }

    /// An id that could pass for an option has no resume command, for every provider: the guard
    /// is `resume_in_cwd`'s, whatever form the id takes in the provider's argv.
    #[test]
    fn ids_that_look_like_options_are_never_resumed() {
        for p in all(&config()) {
            let s = |id: &str| Session {
                id: id.into(),
                provider: p.provider(),
                ..sample_session()
            };
            let ok = p.resume_cmd(&s("0f3c2a8e-ok")).expect("a plain id resumes");
            assert!(ok.argv.iter().any(|w| w.contains("0f3c2a8e-ok")));
            for bad in ["", "-", "-x", "--port=4096", "--help"] {
                assert_eq!(p.resume_cmd(&s(bad)), None, "{:?} {bad:?}", p.provider());
            }
        }
        let argv = || vec!["/bin/x".to_owned(), "--flag".to_owned()];
        let mut no_cwd = sample_session();
        assert!(resume_in_cwd(&no_cwd, argv()).is_some());
        no_cwd.cwd = Some(String::new());
        assert_eq!(resume_in_cwd(&no_cwd, argv()), None);
    }

    #[test]
    fn all_lists_each_provider_once_in_order() {
        let ids: Vec<ProviderId> = all(&config()).iter().map(|p| p.provider()).collect();
        assert_eq!(ids, crate::providers::FIRST_PARTY.to_vec());
    }

    #[test]
    fn stubs_return_empty_results_and_scan_full_first() {
        let s = sample_session();
        let platform = native();
        for mut p in all(&config()) {
            assert!(p.live(&platform, &[]).unwrap().is_empty());
            let first = p.index(Scan::Changed).unwrap();
            assert!(first.full && first.sessions.is_empty() && first.removed.is_empty());
            assert!(!p.index(Scan::Changed).unwrap().full);
            assert!(p.index(Scan::Full).unwrap().full);
            assert!(p.prose("nope").unwrap().is_empty());
            assert_eq!(p.owner(&s, &[]), None);
        }
    }

    #[test]
    fn resume_commands_follow_r1() {
        let mut s = sample_session();
        let cases = [
            (
                crate::providers::claude_code::ID,
                vec!["claude", "--resume", "sample-1"],
            ),
            (
                crate::providers::opencode::ID,
                vec!["opencode", "-s", "sample-1"],
            ),
            (
                crate::providers::agy::ID,
                vec!["agy", "--conversation=sample-1"],
            ),
        ];
        for (p, (id, argv)) in all(&config()).iter().zip(cases) {
            assert_eq!(p.provider(), id);
            s.provider = id;
            let cmd = p.resume_cmd(&s).unwrap();
            assert_eq!(cmd.cwd, PathBuf::from("/tmp/switchyard"));
            assert_eq!(cmd.argv, argv);
        }
        // Claude: an id that would read as an option, and desktop sessions, have none.
        let claude = claude_code::ClaudeCode::new(&config());
        s.provider = crate::providers::claude_code::ID;
        s.id = "-rf".into();
        assert_eq!(claude.resume_cmd(&s), None);
        s.id = "sample-1".into();
        s.kind = crate::model::SessionKind::Code;
        assert_eq!(claude.resume_cmd(&s), None);
        s.kind = crate::model::SessionKind::Cli;
        s.cwd = None;
        assert!(all(&config()).iter().all(|p| p.resume_cmd(&s).is_none()));
    }

    #[test]
    fn open_regular_never_opens_a_fifo() {
        let dir = std::env::temp_dir().join(format!("switchyard-fifo-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let fifo = dir.join("f.json");
        let made = std::process::Command::new("mkfifo").arg(&fifo).status();
        assert!(made.unwrap().success(), "mkfifo");
        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&fifo, &link).unwrap();
        // A writer blocks in its open until a reader opens the FIFO.
        let w = fifo.clone();
        let writer = std::thread::spawn(move || fs::OpenOptions::new().write(true).open(w));
        std::thread::sleep(std::time::Duration::from_millis(50));
        for p in [&fifo, &link] {
            assert!(not_regular(&open_regular(p).unwrap_err()));
            assert!(not_regular(&read_regular(p).unwrap_err()));
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
        assert!(!writer.is_finished(), "the FIFO was opened");
        // Release the writer.
        let reader = fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo)
            .unwrap();
        writer.join().unwrap().unwrap();
        drop(reader);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resume_uses_the_configured_cli_path() {
        let mut cfg = config();
        cfg.provider_paths
            .insert(crate::providers::opencode::ID, "/opt/bin/opencode".into());
        let mut s = sample_session();
        s.provider = crate::providers::opencode::ID;
        let cmd = opencode::Opencode::new(&cfg).resume_cmd(&s).unwrap();
        assert_eq!(cmd.argv[0], "/opt/bin/opencode");
    }
}
