//! Project summaries (spec §2 Summaries), phase 7. Opt-in, CLI providers only (no API keys): a
//! command template per provider (`Config::summary_templates`, `template`), run on the Re-run
//! button, the result stored as the project's `Topic`. No scheduler, no budget.
//!
//! ## A run
//!
//! `POST /api/projects/{key}/summary` hands `Summaries::start` the project's sessions (newest
//! first). `start` answers at once: it reads the config file, picks the provider and parses its
//! template, marks the project running and starts a thread for the rest, so the run is never on
//! the async runtime or the engine thread. The thread:
//!
//! 1. builds the prompt (`prompt`: the project's newest sessions, their details and newest turns,
//!    within `Config::max_input_chars`);
//! 2. makes a fresh private dir under `Config::summary_dir` (`run-…`, mode 0700) and writes the
//!    prompt there (`prompt.txt`, mode 0600);
//! 3. runs the template's program in that dir, the prompt on its stdin, the placeholders filled as
//!    single arguments, in its own process group, for at most `SUMMARY_WAIT` (the group is killed
//!    after that);
//! 4. reads the reply (`reply`) into a `Topic`, hands it to `Runner::save` (the store), and
//!    removes the private dir: always, after a failure too (it holds session text; the failure's
//!    code and stderr excerpt are what's kept for debugging). Run dirs left by a crash are removed
//!    by a later run once they're older than twice `SUMMARY_WAIT`.
//!
//! One run per project at a time: a second request while one runs is refused with
//! `already_running`, and starts nothing. A run that worked clears the project's last failure; a
//! run that failed keeps it (`status`) until the next run starts. `Runner::done` is called after
//! every run (the app emits `changed`).
//!
//! Which provider: the newest session's whose template isn't empty, else the first provider (in
//! `Provider::ALL` order) with one. `Config` fills in `template::default_template` for providers
//! the config file doesn't list; an empty template turns a provider off.
//!
//! Runs work under `Config::summary_dir`; providers drop sessions and processes whose cwd is under
//! it (compared as given and after `realpath`), so a run is never counted as a user session.
//!
//! ## Codes
//!
//! | status | code | when |
//! |---|---|---|
//! | 404 | `not_found` | no project with that key (the api) |
//! | 409 | `not_enabled` | summaries are off for the project (the api) |
//! | 409 | `already_running` | a run for the project is in progress |
//! | 503 | `no_store` | no DB to keep the switch or the summary in (the api) |
//! | 501 | `summaries_unavailable` | no app to run with (the CLI) (the api) |
//! | 500 | `config_invalid` | the config file can't be read or parsed |
//! | 409 | `no_template` | no provider has a template |
//! | 500 | `template_invalid` | the template doesn't parse (`template`) |
//! | 503 | `binary_missing` | the template's program isn't found or can't be started |
//! | 500 | `run_failed` | the private dir or the prompt file can't be written, or no thread |
//! | 504 | `timeout` | no answer within `SUMMARY_WAIT` |
//! | 502 | `exit_nonzero` | the program exited non-zero (or was killed by a signal) |
//! | 502 | `provider_error` | the reply is an error envelope |
//! | 502 | `unparsable_reply` | the reply isn't readable (`reply`) |
//! | 500 | `store_failed` | the summary couldn't be stored |
//!
//! Nothing here logs session content or project names: the provider and the outcome only.

pub mod prompt;
pub mod reply;
pub mod template;

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use crate::api::SummaryFailure;
use crate::model::{Class, Config, Paths, Provider, Session, Topic};
use crate::open::{Cmd, OnTimeout, Ran, Spawner};
use crate::providers::ProseSource;

pub use template::{PROMPT_FILE, Template, default_template};

/// How long a run may take before its process group is killed.
pub const SUMMARY_WAIT: Duration = Duration::from_secs(300);

/// Characters of stderr kept in a failure's message.
const STDERR_CLIP: usize = 500;

/// A refusal or failure: HTTP status, code (the table above), and what went wrong for people.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunError {
    pub status: u16,
    pub code: &'static str,
    pub detail: String,
}

impl RunError {
    pub fn new(status: u16, code: &'static str, detail: impl Into<String>) -> RunError {
        RunError {
            status,
            code,
            detail: detail.into(),
        }
    }
}

/// One session a summary covers: its row's session and where its turns are.
#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub session: Session,
    pub prose: Option<ProseSource>,
}

/// What `start` summarises.
#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    /// The project key.
    pub key: String,
    /// The project's class, for the topic.
    pub class: Class,
    /// The project's sessions, newest first.
    pub sources: Vec<Source>,
}

/// Finds a template's program: (provider, first word) to its path.
pub type Resolve = Box<dyn Fn(Provider, &str) -> Result<PathBuf, String> + Send + Sync>;
/// Stores a project's new topic: (key, topic).
pub type Save = Box<dyn Fn(&str, &Topic) -> Result<(), String> + Send + Sync>;

/// What a `Summaries` runs with. The app passes the real spawner, the config file, Open's agent
/// search, the store and its `changed` event; tests pass fakes.
pub struct Runner {
    pub spawner: Box<dyn Spawner>,
    /// The config as it is now (read for each run, so a hand edit counts at once).
    pub config: Box<dyn Fn() -> Result<Config, String> + Send + Sync>,
    /// The program's path for a template's first word (an absolute path, or a name to find).
    pub resolve: Resolve,
    /// Store a project's new topic (key, topic).
    pub save: Save,
    /// Called after every run, with the project key, once its state is final.
    pub done: Box<dyn Fn(&str) + Send + Sync>,
    /// Where the runs' outcomes are reported, one line each (no session content).
    pub log: Box<dyn Fn(&str) + Send + Sync>,
    /// How long a run may take (`SUMMARY_WAIT`).
    pub wait: Duration,
}

/// A project's run state.
enum Run {
    Running { started: i64 },
    Failed(SummaryFailure),
}

struct Shared {
    runner: Runner,
    runs: Mutex<HashMap<String, Run>>,
    seq: AtomicU64,
}

impl Shared {
    fn runs(&self) -> MutexGuard<'_, HashMap<String, Run>> {
        self.runs.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn log(&self, line: &str) {
        (self.runner.log)(line);
    }
}

/// Starts summary runs and keeps their state (see the module docs). Shared by the app's api
/// calls; each run has its own thread.
pub struct Summaries {
    shared: Arc<Shared>,
}

impl Summaries {
    pub fn new(runner: Runner) -> Summaries {
        Summaries {
            shared: Arc::new(Shared {
                runner,
                runs: Mutex::default(),
                seq: AtomicU64::new(0),
            }),
        }
    }

    /// The run in progress for `key` (when it started), and the last run's failure.
    pub fn status(&self, key: &str) -> (Option<i64>, Option<SummaryFailure>) {
        match self.shared.runs().get(key) {
            Some(Run::Running { started }) => (Some(*started), None),
            Some(Run::Failed(f)) => (None, Some(f.clone())),
            None => (None, None),
        }
    }

    /// Start a run for `job` (see the module docs); answers when it started, epoch ms. A refusal
    /// before the run (`already_running`, the config, the template) is answered here; one that
    /// isn't `already_running` is also kept as the project's last failure.
    pub fn start(&self, job: Job) -> Result<i64, RunError> {
        let shared = &self.shared;
        let mut runs = shared.runs();
        if let Some(Run::Running { .. }) = runs.get(&job.key) {
            return Err(RunError::new(
                409,
                "already_running",
                "a summary for this project is being made already",
            ));
        }
        let planned = (shared.runner.config)()
            .map_err(|e| RunError::new(500, "config_invalid", e))
            .and_then(|cfg| plan(&cfg, &job.sources).map(|(p, t)| (cfg, p, t)));
        let (cfg, provider, template) = match planned {
            Ok(p) => p,
            Err(e) => {
                runs.insert(job.key.clone(), Run::Failed(failure(&e)));
                return Err(e);
            }
        };
        let started = now_ms();
        runs.insert(job.key.clone(), Run::Running { started });
        drop(runs);
        let seq = shared.seq.fetch_add(1, Ordering::Relaxed);
        let thread = Arc::clone(shared);
        let key = job.key.clone();
        let spawned = std::thread::Builder::new()
            .name("switchyard-summary".into())
            .spawn(move || {
                let shared = thread;
                let t = Instant::now();
                // A panic anywhere before the state is final is a failure, never a run that
                // stays "running" for good.
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let topic = run(&shared.runner, &cfg, provider, &template, &job, seq)?;
                    (shared.runner.save)(&job.key, &topic).map_err(|e| {
                        RunError::new(500, "store_failed", format!("couldn't store it: {e}"))
                    })
                }))
                .unwrap_or_else(|_| Err(RunError::new(500, "run_failed", "the run panicked")));
                {
                    let mut runs = shared.runs();
                    match &outcome {
                        Ok(()) => runs.remove(&job.key),
                        Err(e) => runs.insert(job.key.clone(), Run::Failed(failure(e))),
                    };
                }
                match &outcome {
                    Ok(()) => shared.log(&format!(
                        "[summary] {}: made in {:.1} s",
                        provider.as_str(),
                        t.elapsed().as_secs_f64()
                    )),
                    Err(e) => shared.log(&format!(
                        "[summary] {}: failed {} {} after {:.1} s",
                        provider.as_str(),
                        e.status,
                        e.code,
                        t.elapsed().as_secs_f64()
                    )),
                }
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    (shared.runner.done)(&job.key)
                }));
            });
        if let Err(e) = spawned {
            let err = RunError::new(500, "run_failed", format!("no thread for the run: {e}"));
            self.shared.runs().insert(key, Run::Failed(failure(&err)));
            return Err(err);
        }
        Ok(started)
    }
}

/// The provider and its parsed template for a project's sessions (see the module docs).
fn plan(cfg: &Config, sources: &[Source]) -> Result<(Provider, Template), RunError> {
    let usable = |p: Provider| {
        cfg.summary_templates
            .get(&p)
            .filter(|t| !t.trim().is_empty())
            .map(|t| (p, t))
    };
    let (provider, text) = sources
        .iter()
        .map(|s| s.session.provider)
        .chain(Provider::ALL)
        .find_map(usable)
        .ok_or_else(|| {
            RunError::new(
                409,
                "no_template",
                "no provider has a summary template; set summary_templates in the config file",
            )
        })?;
    let template = Template::parse(text).map_err(|e| {
        RunError::new(
            500,
            "template_invalid",
            format!("summary_templates.{}: {e}", provider.as_str()),
        )
    })?;
    Ok((provider, template))
}

/// One run, on its own thread (steps 1 to 4 of the module docs, short of the store).
fn run(
    runner: &Runner,
    cfg: &Config,
    provider: Provider,
    template: &Template,
    job: &Job,
    seq: u64,
) -> Result<Topic, RunError> {
    let max = usize::try_from(cfg.max_input_chars).unwrap_or(usize::MAX);
    let prompt = prompt::build(&job.key, &job.sources, max);
    let failed =
        |what: &str, e: &io::Error| RunError::new(500, "run_failed", format!("{what}: {e}"));
    remove_stale(&cfg.summary_dir, runner.wait);
    let dir = RunDir::create(&cfg.summary_dir, seq)
        .map_err(|e| failed("couldn't make the run's private dir", &e))?;
    let prompt_file = dir.0.join(PROMPT_FILE);
    write_private(&prompt_file, prompt.text.as_bytes())
        .map_err(|e| failed("couldn't write the prompt", &e))?;
    let program = (runner.resolve)(provider, &template.program)
        .map_err(|e| RunError::new(503, "binary_missing", e))?;
    let name = program
        .file_name()
        .unwrap_or(OsStr::new("the program"))
        .to_string_lossy()
        .into_owned();
    let mut cmd = Cmd::new(&program)
        .current_dir(&dir.0)
        .stdin_file(&prompt_file);
    cmd.args = template.fill(&prompt_file, &dir.0);
    // An app started from Finder or the Dock has a bare PATH; an npm-installed CLI's
    // `#!/usr/bin/env node` finds node beside it.
    if let Some(path) = path_with(program.parent(), std::env::var_os("PATH")) {
        cmd = cmd.env("PATH", path);
    }
    let ran = runner
        .spawner
        .run(&cmd, runner.wait, OnTimeout::Kill)
        .map_err(|e| {
            RunError::new(
                503,
                "binary_missing",
                format!("{} didn't start: {e}", program.display()),
            )
        })?;
    let stdout = match ran {
        Ran::TimedOut => {
            return Err(RunError::new(
                504,
                "timeout",
                format!(
                    "{name} didn't answer within {} s and was stopped",
                    runner.wait.as_secs()
                ),
            ));
        }
        Ran::Exited {
            code: Some(0),
            stdout,
            ..
        } => stdout,
        Ran::Exited { code, stderr, .. } => {
            let what = match code {
                Some(c) => format!("{name} exited {c}"),
                None => format!("{name} was killed"),
            };
            let err = String::from_utf8_lossy(&stderr);
            let err = reply::clip(err.trim(), STDERR_CLIP);
            let detail = if err.is_empty() {
                what
            } else {
                format!("{what}: {err}")
            };
            return Err(RunError::new(502, "exit_nonzero", detail));
        }
    };
    let r = reply::parse(&stdout)?;
    let count = |n: usize| u32::try_from(n).unwrap_or(u32::MAX);
    let decisions = r
        .open_items
        .iter()
        .filter(|i| i.kind == crate::model::OpenItemKind::Decision)
        .count();
    Ok(Topic {
        project: job.key.clone(),
        class: job.class,
        summary: r.summary,
        highlights: r.highlights,
        open_count: count(r.open_items.len()),
        decision_count: count(decisions),
        open_items: r.open_items,
        decisions: r.decisions,
        sessions: prompt.sessions,
        updated: now_ms(),
        provider: Some(provider),
        model: r.model,
    })
}

/// A run's private dir, removed (with everything in it) when dropped.
struct RunDir(PathBuf);

impl RunDir {
    /// A new dir `run-<pid>-<seq>-<n>` under `root` (made, 0700, if missing), mode 0700, never
    /// one that exists already.
    fn create(root: &Path, seq: u64) -> io::Result<RunDir> {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(root)?;
        let pid = std::process::id();
        for n in 0..100 {
            let dir = root.join(format!("run-{pid}-{seq}-{n}"));
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => return Ok(RunDir(dir)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "no free run dir name",
        ))
    }
}

impl Drop for RunDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A new file with `bytes`, mode 0600, never one that exists already.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)
}

/// Remove `run-*` dirs under `root` older than twice `wait`: left by a run that never got to
/// remove its own (Switchyard quit or crashed meanwhile). A live run's dir is younger.
fn remove_stale(root: &Path, wait: Duration) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    let limit = wait * 2;
    for e in entries.flatten() {
        let is_run = e
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with("run-"));
        let old = e
            .metadata()
            .ok()
            .filter(|m| m.is_dir())
            .and_then(|m| m.modified().ok())
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > limit);
        if is_run && old {
            let _ = std::fs::remove_dir_all(e.path());
        }
    }
}

/// `PATH` for a run: the program's dir first, then `inherited`. `None` when there's no dir to
/// add or the result can't be a PATH (a dir with a `:` in it), so the inherited one stays.
fn path_with(dir: Option<&Path>, inherited: Option<OsString>) -> Option<OsString> {
    let dir = dir.filter(|d| !d.as_os_str().is_empty())?;
    let rest = inherited.unwrap_or_default();
    // Empty entries (the cwd, to a shell) are dropped.
    let dirs = std::iter::once(dir.to_path_buf())
        .chain(std::env::split_paths(&rest).filter(|d| !d.as_os_str().is_empty()));
    std::env::join_paths(dirs).ok()
}

/// The config file at `file` (the defaults when it doesn't exist), its paths resolved against
/// `paths`. For `Runner::config`.
pub fn load_config(file: Option<&Path>, paths: Option<&Paths>) -> Result<Config, String> {
    let paths = paths.ok_or_else(|| "HOME isn't set".to_owned())?;
    let Some(file) = file else {
        return Ok(Config::defaults(paths));
    };
    match std::fs::read_to_string(file) {
        Ok(text) => {
            Config::parse(&text, paths).map_err(|e| format!("the config file doesn't read: {e}"))
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Config::defaults(paths)),
        Err(e) => Err(format!("the config file can't be read: {e}")),
    }
}

fn failure(e: &RunError) -> SummaryFailure {
    SummaryFailure {
        code: e.code.to_owned(),
        error: e.detail.clone(),
        at: now_ms(),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests;
