//! Open (spec §2 Open, §3 Open on macOS and Resume in a terminal): take the user to a session,
//! and open the config file.
//!
//! `route` decides, per session:
//!
//! - **Claude desktop, macOS:** the `claude-open` sidecar, for the instance that owns the session
//!   (the snapshot's owner: data dir, and pid when running): `claude-open --data-dir <dir> [--pid
//!   <pid>] --url claude://claude.ai/epitaxy/<hostSessionId>`, with `CLAUDE_OPEN_DISCLAIMED=1` so
//!   Switchyard stays the process macOS asks for Automation consent. Never an unrouted open:
//!   without an owner the session isn't openable.
//! - **Claude desktop, Linux:** `xdg-open claude://claude.ai/epitaxy/<hostSessionId>` (phase 0 R2;
//!   one instance, so no owner is needed).
//! - **CLI sessions:** the provider's resume command (`Row::resume`) in a self-deleting script
//!   (R3, `script`), its argv[0] the agent's absolute path (`find`), opened in the default
//!   terminal: macOS `open <script>.command`; Linux the first of `xdg-terminal-exec <script>`,
//!   `x-terminal-emulator -e <script>`, `gnome-terminal -- <script>` on PATH. A CLI session that is
//!   running already isn't resumed a second time. The answer carries a `pending` token;
//!   `open_state` says, by its script, whether the terminal has run the resume yet (SY-15.3).
//!
//! Refusals carry an HTTP status and a code, as ccsessiond's (`OPEN_ERRORS` for claude-open's
//! exit codes):
//!
//! | status | code | when |
//! |---|---|---|
//! | 404 | `not_found` | no session with that id (the api); `open_state`: a token not handed out |
//! | 409 | `not_openable` | no owner or host session id, a Cowork session, nothing to resume; claude-open exit 3 |
//! | 409 | `already_running` | a CLI session whose process is running, or that Switchyard resumed moments ago |
//! | 403 | `consent_denied` | claude-open exit 4: Automation consent refused |
//! | 504 | `launch_failed` | claude-open exit 5, or no answer within 60 s |
//! | 502 | `send_failed` | claude-open exit 6; `xdg-open` failed |
//! | 500 | `claude_open_usage` | claude-open exit 2 |
//! | 500 | `claude_open_failed` | any other claude-open exit |
//! | 503 | `claude_open_missing` | the sidecar isn't there or won't start |
//! | 503 | `agent_not_found` | the agent's CLI isn't found (spec §3 Finding `claude`) |
//! | 503 | `no_terminal` | Linux: none of the three terminal launchers is on PATH |
//! | 502 | `terminal_failed` | the terminal launcher failed |
//! | 500 | `script_failed` | the resume script can't be built or written |
//! | 503 | `opener_missing` | `xdg-open` (or `open`) isn't there |
//! | 502 | `open_failed` | the config file's opener failed |
//! | 500 | `config_failed` | the config file can't be created |
//! | 501 | `open_unavailable` | no app to open with (the CLI) |
//!
//! Nothing here logs session content: routes and outcomes only.

pub mod find;
pub mod script;
pub mod spawn;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::api::{OpenResponse, OpenState, OpenVia};
use crate::engine::Row;
use crate::model::{
    LiveStatus, OpenTarget, ProviderId, ensure_config_file, store_provider_path,
    stored_provider_path,
};
use crate::providers::ResumeCmd;
use crate::providers::registry::{self, Capability};

pub use find::{FindEnv, Source};
pub use spawn::{Cmd, OUTPUT_CAP, OnTimeout, Ran, Spawner, SystemSpawner};

/// How long claude-open gets: an Automation consent prompt, or a cold start of the account
/// (ccsessiond `OPEN_TIMEOUT`).
pub const CLAUDE_OPEN_WAIT: Duration = Duration::from_secs(60);

/// How long an opener (`open`, `xdg-open`, a terminal launcher) gets to fail before it counts as
/// started; one still running then is left to run.
pub const OPENER_WAIT: Duration = Duration::from_secs(5);

/// After a resume is started, the same session isn't resumed again for this long (the engine
/// sees the new process well within it), nor while its script still waits for a terminal, up to
/// `RESUME_START_LIMIT` (R3: never retry while a terminal may still come up).
pub const RESUME_SETTLE: Duration = Duration::from_secs(20);

/// How long a resume script may wait for its terminal before a new resume is allowed (R3: a cold
/// terminal behind a first-run dialog took ~111 s).
pub const RESUME_START_LIMIT: Duration = Duration::from_secs(120);

/// The deep link a desktop session opens with.
pub fn deep_link(host_session_id: &str) -> String {
    format!("claude://claude.ai/epitaxy/{host_session_id}")
}

/// claude-open's exit codes as (exit code, HTTP status, code): ccsession `daemon.OPEN_ERRORS`.
pub const OPEN_ERRORS: [(i32, u16, &str); 5] = [
    (2, 500, "claude_open_usage"),
    (3, 409, "not_openable"),
    (4, 403, "consent_denied"),
    (5, 504, "launch_failed"),
    (6, 502, "send_failed"),
];

/// A claude-open exit as (status, code); unlisted exits (and a signal) are 500
/// `claude_open_failed`.
pub fn claude_open_error(exit: Option<i32>) -> (u16, &'static str) {
    OPEN_ERRORS
        .iter()
        .find(|(c, _, _)| Some(*c) == exit)
        .map_or((500, "claude_open_failed"), |&(_, s, code)| (s, code))
}

/// Which OS's routes to take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    Mac,
    Linux,
}

impl Os {
    pub fn native() -> Os {
        if cfg!(target_os = "macos") {
            Os::Mac
        } else {
            Os::Linux
        }
    }
}

/// A refusal: HTTP status, code, and what went wrong for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenError {
    pub status: u16,
    pub code: &'static str,
    pub detail: String,
}

impl OpenError {
    pub fn new(status: u16, code: &'static str, detail: impl Into<String>) -> OpenError {
        OpenError {
            status,
            code,
            detail: detail.into(),
        }
    }

    /// The answer of a host that can't open anything (the CLI, tests).
    pub fn unavailable() -> OpenError {
        OpenError::new(501, "open_unavailable", "opening needs the Switchyard app")
    }
}

fn not_openable(detail: impl Into<String>) -> OpenError {
    OpenError::new(409, "not_openable", detail)
}

/// Where a session opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route<'a> {
    /// macOS: claude-open, routed to the owning instance.
    ClaudeOpen {
        data_dir: &'a str,
        pid: Option<u32>,
        url: String,
    },
    /// Linux: the deep link through `xdg-open`.
    XdgOpen { url: String },
    /// A CLI session: its resume command in a terminal.
    Terminal {
        provider: ProviderId,
        resume: &'a ResumeCmd,
    },
}

/// A host session id fit for a deep link: `local_<uuid>`-like, letters, digits, `_` and `-`.
fn link_id(id: Option<&str>) -> Option<&str> {
    id.filter(|i| {
        !i.is_empty()
            && i.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    })
}

/// Decide where `row` opens on `os` (see the module docs), by its `open_via` (plugin design §6).
pub fn route(row: &Row, os: Os) -> Result<Route<'_>, OpenError> {
    let s = &row.session;
    let manifest = registry::manifest(s.provider);
    match s.open_via {
        OpenTarget::None => Err(not_openable(match manifest {
            Some(m) if m.has(Capability::NativeOpen) => {
                format!("only {} sessions in the desktop app can be opened", m.name)
            }
            _ => "this session can't be opened".to_owned(),
        })),
        OpenTarget::Native => {
            let Some(id) = link_id(s.host_session_id.as_deref()) else {
                return Err(not_openable("the desktop record has no usable session id"));
            };
            let url = deep_link(id);
            match os {
                Os::Linux => Ok(Route::XdgOpen { url }),
                Os::Mac => {
                    let owner = row
                        .owner
                        .as_ref()
                        .filter(|o| !o.data_dir.is_empty())
                        .ok_or_else(|| {
                            not_openable("couldn't tell which Claude instance owns this session")
                        })?;
                    Ok(Route::ClaudeOpen {
                        data_dir: &owner.data_dir,
                        pid: owner.pid,
                        url,
                    })
                }
            }
        }
        OpenTarget::Terminal => {
            // Switchyard can't bring a running session's terminal forward, and a second resume
            // would fork it; an `unknown` status with no process to check is let through (an
            // events session's expired status, most likely a crash: spec §12).
            let unchecked = row.status == Some(LiveStatus::Unknown) && s.pid.is_none();
            if row.status.is_some() && !unchecked {
                return Err(OpenError::new(
                    409,
                    "already_running",
                    "this session is running already; Switchyard can't bring its terminal forward",
                ));
            }
            let resume = row.resume.as_ref().ok_or_else(|| {
                not_openable("this session can't be resumed (no working directory recorded)")
            })?;
            Ok(Route::Terminal {
                provider: s.provider,
                resume,
            })
        }
    }
}

/// Opens sessions and the config file, through a `Spawner`. The app builds one with
/// `SystemSpawner`; tests use a fake that only records.
pub struct Opener {
    os: Os,
    env: FindEnv,
    spawner: Box<dyn Spawner>,
    /// claude-open (macOS), where Tauri puts a sidecar: beside the app's executable.
    sidecar: Option<PathBuf>,
    /// The config file (spec §3: `config.json` in the app data dir).
    config_file: Option<PathBuf>,
    /// Where resume scripts go (`script_dir`).
    script_dir: PathBuf,
    /// Agent paths found this run, by provider.
    found: Mutex<HashMap<ProviderId, PathBuf>>,
    /// Resumes started (or in flight: no script yet), by session.
    resumed: Mutex<HashMap<(ProviderId, String), Resumed>>,
    /// Resumes handed out as `OpenResponse::pending` tokens, by token, for `open_state`; kept
    /// for `STALE_SCRIPT`.
    pending: Mutex<HashMap<String, Resumed>>,
    /// The last token handed out.
    tokens: AtomicU64,
    log: Box<dyn Fn(&str) + Send + Sync>,
}

/// Where resume scripts go (R3): macOS `$TMPDIR/switchyard`; Linux `$XDG_RUNTIME_DIR/switchyard`,
/// else `<tmp>/switchyard-<uid>`.
pub fn script_dir(os: Os, tmp: &Path, xdg_runtime_dir: Option<&Path>) -> PathBuf {
    match (os, xdg_runtime_dir) {
        (Os::Mac, _) => tmp.join("switchyard"),
        (Os::Linux, Some(run)) if run.is_absolute() => run.join("switchyard"),
        (Os::Linux, _) => {
            // SAFETY: geteuid has no preconditions and can't fail.
            let uid = unsafe { libc::geteuid() };
            tmp.join(format!("switchyard-{uid}"))
        }
    }
}

impl Opener {
    pub fn new(os: Os, env: FindEnv, spawner: Box<dyn Spawner>, script_dir: PathBuf) -> Opener {
        Opener {
            os,
            env,
            spawner,
            sidecar: None,
            config_file: None,
            script_dir,
            found: Mutex::default(),
            resumed: Mutex::default(),
            pending: Mutex::default(),
            tokens: AtomicU64::new(0),
            log: Box::new(|_| {}),
        }
    }

    pub fn with_sidecar(mut self, path: Option<PathBuf>) -> Opener {
        self.sidecar = path;
        self
    }

    pub fn with_config_file(mut self, path: Option<PathBuf>) -> Opener {
        self.config_file = path;
        self
    }

    pub fn set_log(&mut self, log: impl Fn(&str) + Send + Sync + 'static) {
        self.log = Box::new(log);
    }

    /// Open `row` where it lives (see the module docs).
    pub fn open(&self, row: &Row) -> Result<OpenResponse, OpenError> {
        let r = match route(row, self.os)? {
            Route::ClaudeOpen { data_dir, pid, url } => {
                self.claude_open(data_dir, pid, &url, row.session.instance.clone())
            }
            Route::XdgOpen { url } => self.xdg_open_link(&url, row.session.instance.clone()),
            Route::Terminal { provider, resume } => self.resume(provider, &row.session.id, resume),
        };
        match &r {
            Ok(o) => (self.log)(&format!("[open] {:?}: opened", o.via)),
            Err(e) => (self.log)(&format!("[open] refused {} {}", e.status, e.code)),
        }
        r
    }

    /// Open a plugin's deep link for `row` (P6 prep, `plugins::serve::native_link`: its scheme
    /// already checked against the manifest). Linux: `xdg-open <link>`. macOS: through
    /// claude-open to the instance that owns the session, as `route` does for the Rust link,
    /// when the row names an instance (refused when no owner is known, as `route` refuses);
    /// `open <link>` for an agent with no instances.
    pub fn open_link(&self, row: &Row, url: &str) -> Result<OpenResponse, OpenError> {
        let instance = row.session.instance.clone();
        let owner = row.owner.as_ref().filter(|o| !o.data_dir.is_empty());
        let r = match self.os {
            Os::Linux => self.xdg_open_link(url, instance),
            Os::Mac if instance.is_some() => match owner {
                Some(o) => self.claude_open(&o.data_dir, o.pid, url, instance),
                None => Err(not_openable(
                    "couldn't tell which Claude instance owns this session",
                )),
            },
            Os::Mac => self
                .run_opener(&Cmd::new("/usr/bin/open").arg(url))
                .map_err(|(code, err)| {
                    OpenError::new(502, "send_failed", failure("open", code, &err))
                })
                .map(|()| OpenResponse {
                    ok: true,
                    via: OpenVia::Desktop,
                    instance,
                    launched: None,
                    pending: None,
                }),
        };
        match &r {
            Ok(o) => (self.log)(&format!("[open] {:?}: opened a plugin link", o.via)),
            Err(e) => (self.log)(&format!("[open] refused {} {}", e.status, e.code)),
        }
        r
    }

    fn claude_open(
        &self,
        data_dir: &str,
        pid: Option<u32>,
        url: &str,
        instance: Option<String>,
    ) -> Result<OpenResponse, OpenError> {
        let missing = |what: &str| {
            OpenError::new(
                503,
                "claude_open_missing",
                format!("claude-open {what}; it ships inside the Switchyard app"),
            )
        };
        let exe = self
            .sidecar
            .as_ref()
            .ok_or_else(|| missing("isn't bundled with this build"))?;
        if !find::is_executable(exe) {
            return Err(missing(&format!("not found at {}", exe.display())));
        }
        let mut cmd = Cmd::new(exe).arg("--data-dir").arg(data_dir);
        if let Some(pid) = pid {
            cmd = cmd.arg("--pid").arg(pid.to_string());
        }
        let cmd = cmd.arg("--url").arg(url).env("CLAUDE_OPEN_DISCLAIMED", "1");
        let ran = self
            .spawner
            .run(&cmd, CLAUDE_OPEN_WAIT, OnTimeout::Kill)
            .map_err(|e| missing(&format!("didn't start: {e}")))?;
        let (code, stdout, stderr) = match ran {
            Ran::Exited {
                code,
                stdout,
                stderr,
            } => (code, stdout, stderr),
            Ran::TimedOut => {
                return Err(OpenError::new(
                    504,
                    "launch_failed",
                    format!(
                        "claude-open didn't finish within {} s",
                        CLAUDE_OPEN_WAIT.as_secs()
                    ),
                ));
            }
        };
        // It prints one JSON line last: the instance it used, or {error, code}.
        let out: Value = String::from_utf8_lossy(&stdout)
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .and_then(|l| serde_json::from_str(l).ok())
            .unwrap_or(Value::Null);
        if code != Some(0) {
            let (status, error) = claude_open_error(code);
            let stderr = String::from_utf8_lossy(&stderr).trim().to_owned();
            let detail = out
                .get("error")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .filter(|e| !e.is_empty())
                .or((!stderr.is_empty()).then_some(stderr))
                .unwrap_or_else(|| match code {
                    Some(c) => format!("claude-open exited {c}"),
                    None => "claude-open was killed".to_owned(),
                });
            return Err(OpenError::new(status, error, detail));
        }
        Ok(OpenResponse {
            ok: true,
            via: OpenVia::Desktop,
            instance: out
                .get("instance")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .or(instance),
            launched: Some(
                out.get("launched")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            ),
            pending: None,
        })
    }

    /// The first of `names` on PATH.
    fn on_path(&self, names: &[&str]) -> Option<(usize, PathBuf)> {
        names
            .iter()
            .enumerate()
            .find_map(|(i, n)| find::on_path(n, self.env.path.as_ref()).map(|p| (i, p)))
    }

    /// Run an opener that should return at once; one still running after `OPENER_WAIT` is left
    /// to run and counts as started. `Err` carries the exit code (`None`: killed) and stderr.
    fn run_opener(&self, cmd: &Cmd) -> Result<(), (Option<i32>, String)> {
        match self.spawner.run(cmd, OPENER_WAIT, OnTimeout::Leave) {
            Ok(Ran::Exited { code: Some(0), .. }) | Ok(Ran::TimedOut) => Ok(()),
            Ok(Ran::Exited { code, stderr, .. }) => {
                Err((code, String::from_utf8_lossy(&stderr).trim().to_owned()))
            }
            Err(e) => Err((None, e.to_string())),
        }
    }

    fn xdg_open_link(
        &self,
        url: &str,
        instance: Option<String>,
    ) -> Result<OpenResponse, OpenError> {
        let (_, xdg) = self.on_path(&["xdg-open"]).ok_or_else(|| {
            OpenError::new(
                503,
                "opener_missing",
                "xdg-open isn't installed (xdg-utils)",
            )
        })?;
        self.run_opener(&Cmd::new(xdg).arg(url))
            .map_err(|(code, err)| {
                OpenError::new(502, "send_failed", failure("xdg-open", code, &err))
            })?;
        Ok(OpenResponse {
            ok: true,
            via: OpenVia::Desktop,
            instance,
            launched: None,
            pending: None,
        })
    }

    /// The agent's absolute path for `argv0` (see `find`): argv0 itself when it is an absolute
    /// executable; else, by its file name, the one stored in the config file (read each time, so
    /// a hand edit counts at once), the path found earlier this run, or a new search, whose
    /// result is stored there (and kept for this run). No lock is held during the search.
    pub fn agent_path(&self, provider: ProviderId, argv0: &str) -> Result<PathBuf, OpenError> {
        let given = Path::new(argv0);
        if given.is_absolute() && find::is_executable(given) {
            return Ok(given.to_path_buf());
        }
        let name = given
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let not_found = || {
            OpenError::new(
                503,
                "agent_not_found",
                format!(
                    "{name} wasn't found on PATH, in the usual install dirs or through the login \
                     shell; set provider_paths.{} in the config file",
                    provider.as_str()
                ),
            )
        };
        if !find::valid_name(name) {
            return Err(not_found());
        }
        let stored = self.config_file.as_ref().and_then(|f| {
            let text = std::fs::read_to_string(f).ok()?;
            stored_provider_path(&text, provider, &self.env.home)
        });
        if let Some(p) = stored.filter(|p| p.is_absolute() && find::is_executable(p)) {
            return Ok(p);
        }
        let cached = self
            .found
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&provider)
            .filter(|p| find::is_executable(p))
            .cloned();
        if let Some(p) = cached {
            return Ok(p);
        }
        let (path, source) =
            find::find_agent(name, &self.env, &*self.spawner).ok_or_else(not_found)?;
        (self.log)(&format!("[open] {name}: found ({source:?})"));
        if let Some(file) = &self.config_file
            && let Err(e) = store_provider_path(file, provider, &path)
        {
            (self.log)(&format!(
                "[open] {name}: not stored in the config file: {e}"
            ));
        }
        self.found
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(provider, path.clone());
        Ok(path)
    }

    /// A summary template's program (`crate::summaries`): the provider's own agent, named as its
    /// built-in template names it, is found as `agent_path` finds it; any other name (a wrapper)
    /// is searched for the same way but never stored or kept, so a template can't change what
    /// Open runs, and the stored agent path never stands in for another program.
    pub fn program_path(&self, provider: ProviderId, word: &str) -> Result<PathBuf, OpenError> {
        let given = Path::new(word);
        if given.is_absolute() && find::is_executable(given) {
            return Ok(given.to_path_buf());
        }
        let name = given
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default();
        let own = crate::summaries::agent_program(provider);
        if !given.is_absolute() && name == own && name == word {
            return self.agent_path(provider, word);
        }
        if !given.is_absolute()
            && name == word
            && find::valid_name(name)
            && let Some((path, _)) = find::find_agent(name, &self.env, &*self.spawner)
        {
            return Ok(path);
        }
        Err(OpenError::new(
            503,
            "agent_not_found",
            format!(
                "{word} wasn't found on PATH, in the usual install dirs or through the login shell"
            ),
        ))
    }

    /// `resume_once`, at most once per session until the last one settled (`RESUME_SETTLE`,
    /// `RESUME_START_LIMIT`): a second click, or one from the other window, before the engine
    /// sees the new process would resume the session twice.
    fn resume(
        &self,
        provider: ProviderId,
        id: &str,
        resume: &ResumeCmd,
    ) -> Result<OpenResponse, OpenError> {
        let key = (provider, id.to_owned());
        {
            let mut recent = self.resumed.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            recent.retain(|_, r| !r.settled(now));
            if recent.contains_key(&key) {
                return Err(OpenError::new(
                    409,
                    "already_running",
                    "this session is being resumed already; waiting for its terminal",
                ));
            }
            recent.insert(
                key.clone(),
                Resumed {
                    at: now,
                    script: None,
                },
            );
        }
        let r = self.resume_once(provider, id, resume);
        let mut recent = self.resumed.lock().unwrap_or_else(|p| p.into_inner());
        match r {
            Ok((mut answer, script)) => {
                let at = match recent.get_mut(&key) {
                    Some(entry) => {
                        entry.script = Some(script.clone());
                        entry.at
                    }
                    None => Instant::now(),
                };
                drop(recent);
                answer.pending = Some(self.track(at, script));
                Ok(answer)
            }
            Err(e) => {
                recent.remove(&key);
                Err(e)
            }
        }
    }

    /// A new `OpenResponse::pending` token for the resume started at `at` with `script`. Tokens
    /// older than `STALE_SCRIPT` are forgotten (the script, if it never ran, is removed then).
    fn track(&self, at: Instant, script: PathBuf) -> String {
        let token = (self.tokens.fetch_add(1, Ordering::Relaxed) + 1).to_string();
        let mut pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let now = Instant::now();
        pending.retain(|_, r| now.saturating_duration_since(r.at) < script::STALE_SCRIPT);
        pending.insert(
            token.clone(),
            Resumed {
                at,
                script: Some(script),
            },
        );
        token
    }

    /// How the resume `token` names is getting on (SY-15.3): `Started` once its script is gone
    /// (the terminal ran it; it deletes itself first), `Stalled` when it still waits after
    /// `RESUME_START_LIMIT`, else `Waiting`. 404 `not_found` for a token this opener didn't hand
    /// out, or has forgotten.
    pub fn open_state(&self, token: &str) -> Result<OpenState, OpenError> {
        let pending = self.pending.lock().unwrap_or_else(|p| p.into_inner());
        let r = pending
            .get(token)
            .ok_or_else(|| OpenError::new(404, "not_found", "no such open"))?;
        Ok(r.state(Instant::now()))
    }

    fn resume_once(
        &self,
        provider: ProviderId,
        id: &str,
        resume: &ResumeCmd,
    ) -> Result<(OpenResponse, PathBuf), OpenError> {
        let (argv0, args) = resume
            .argv
            .split_first()
            .ok_or_else(|| not_openable("this session has no resume command"))?;
        // The launcher first: no script is written when there's nothing to run it.
        let (launcher, ext) = match self.os {
            Os::Mac => (Cmd::new("/usr/bin/open"), "command"),
            Os::Linux => {
                let names = ["xdg-terminal-exec", "x-terminal-emulator", "gnome-terminal"];
                let (i, path) = self.on_path(&names).ok_or_else(|| {
                    OpenError::new(
                        503,
                        "no_terminal",
                        "no terminal launcher found (xdg-terminal-exec, x-terminal-emulator, \
                         gnome-terminal)",
                    )
                })?;
                let cmd = match i {
                    0 => Cmd::new(path),
                    1 => Cmd::new(path).arg("-e"),
                    _ => Cmd::new(path).arg("--"),
                };
                (cmd, "sh")
            }
        };
        let program = self.agent_path(provider, argv0)?;
        let mut argv = vec![program.into_os_string()];
        argv.extend(args.iter().map(Into::into));
        let script_failed = |e: &dyn std::fmt::Display| {
            OpenError::new(
                500,
                "script_failed",
                format!("couldn't write the resume script: {e}"),
            )
        };
        let body = script::resume_script_os(resume.cwd.as_os_str(), &argv)
            .map_err(|e| script_failed(&e))?;
        let path = script::write_script(&self.script_dir, id, ext, &body)
            .map_err(|e| script_failed(&e))?;
        let cmd = launcher.arg(&path);
        if let Err((code, err)) = self.run_opener(&cmd) {
            // It never ran (or failed before the cd): don't leave it behind.
            let _ = std::fs::remove_file(&path);
            let name = Path::new(&cmd.program)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            return Err(OpenError::new(
                502,
                "terminal_failed",
                failure(&name, code, &err),
            ));
        }
        Ok((
            OpenResponse {
                ok: true,
                via: OpenVia::Terminal,
                instance: None,
                launched: Some(true),
                // Set by `resume`, which tracks the script.
                pending: None,
            },
            path,
        ))
    }

    /// Open the config file in the default editor (`open -t` on macOS, `xdg-open` on Linux),
    /// creating it from the template first if it is missing.
    pub fn open_config(&self) -> Result<(), OpenError> {
        let file = self.config_file.as_ref().ok_or_else(|| {
            OpenError::new(
                503,
                "config_failed",
                "there is no app data dir for the config file",
            )
        })?;
        ensure_config_file(file).map_err(|e| {
            OpenError::new(
                500,
                "config_failed",
                format!("couldn't create {}: {e}", file.display()),
            )
        })?;
        let (name, cmd) = match self.os {
            Os::Mac => ("open", Cmd::new("/usr/bin/open").arg("-t").arg(file)),
            Os::Linux => {
                let (_, xdg) = self.on_path(&["xdg-open"]).ok_or_else(|| {
                    OpenError::new(
                        503,
                        "opener_missing",
                        "xdg-open isn't installed (xdg-utils)",
                    )
                })?;
                ("xdg-open", Cmd::new(xdg).arg(file))
            }
        };
        let r = self
            .run_opener(&cmd)
            .map_err(|(code, err)| OpenError::new(502, "open_failed", failure(name, code, &err)));
        match &r {
            Ok(()) => (self.log)("[open] config file: opened"),
            Err(e) => (self.log)(&format!(
                "[open] config file: refused {} {}",
                e.status, e.code
            )),
        }
        r
    }
}

/// A resume Switchyard started.
struct Resumed {
    at: Instant,
    /// Its script; `None` while the resume is in flight.
    script: Option<PathBuf>,
}

impl Resumed {
    /// Whether a new resume of the same session may start.
    fn settled(&self, now: Instant) -> bool {
        let age = now.saturating_duration_since(self.at);
        age >= RESUME_SETTLE && !(self.waiting() && age < RESUME_START_LIMIT)
    }

    /// Whether its script still waits for a terminal.
    fn waiting(&self) -> bool {
        self.script.as_ref().is_some_and(|s| s.exists())
    }

    /// `Opener::open_state`.
    fn state(&self, now: Instant) -> OpenState {
        if !self.waiting() {
            OpenState::Started
        } else if now.saturating_duration_since(self.at) >= RESUME_START_LIMIT {
            OpenState::Stalled
        } else {
            OpenState::Waiting
        }
    }
}

/// "<program> exited <code>: <stderr>" (or "didn't start: <error>").
fn failure(program: &str, code: Option<i32>, err: &str) -> String {
    let what = match code {
        Some(c) => format!("{program} exited {c}"),
        None if err.is_empty() => format!("{program} was killed"),
        None => format!("{program} didn't start"),
    };
    if err.is_empty() {
        what
    } else {
        format!("{what}: {err}")
    }
}

#[cfg(test)]
mod tests;
