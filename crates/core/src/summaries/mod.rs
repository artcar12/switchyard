//! Project summaries (spec §2 Summaries), phase 7. Opt-in, CLI providers only (no API keys): a
//! command template per provider (`Config::summary_templates`, `template`), run on the Re-run
//! button, the result stored as the project's `Topic`. No scheduler, no budget.
//!
//! ## A run
//!
//! `POST /api/projects/{key}/summary` hands `Summaries::start` the project's sessions (newest
//! first). `start` answers at once: it reads the config (`Runner::config`), picks the provider and parses its
//! template, marks the project running and starts a thread for the rest, so the run is never on
//! the async runtime or the engine thread. The thread:
//!
//! 1. builds the prompt (`prompt`: the project's newest sessions, their details and newest turns,
//!    within `Config::max_input_chars`);
//! 2. makes a fresh private dir `<summary_dir>/switchyard-runs/run-…` (mode 0700, holding the
//!    `RUN_MARKER` file) and writes the prompt there (`prompt.txt`, mode 0600);
//! 3. runs the template's program in that dir, the prompt on its stdin, the placeholders filled as
//!    single arguments, in its own process group, which is killed when the program ends, however it
//!    ends, so nothing left in that group outlives the run (a process that leaves the group, with
//!    `setsid` say, escapes it). `SUMMARY_WAIT` bounds the
//!    whole run from step 1: the program gets what is left (and is killed after that);
//! 4. reads the reply (`reply`) into a `Topic`, hands it to `Runner::save` (the store), and
//!    removes the private dir: always, after a failure too (it holds session text; the failure's
//!    code and stderr excerpt are what's kept for debugging). Run dirs left by a crash are removed
//!    by a later run once their marker is older than twice `SUMMARY_WAIT`, never a dir a run of
//!    this process still holds; nothing else under `summary_dir` is ever removed.
//!
//! One run per project at a time: a second request while one runs is refused with
//! `already_running`, and starts nothing. A run still going `STUCK_MARGIN` past its limit outside
//! its program (a hang before the program started, or in the store) counts as a `timeout`
//! failure, and a new one may start; while its program runs it never does (the spawner's own
//! limit stops it). Both are measured on the monotonic clock (`Instant`), which on macOS stands
//! still while the machine sleeps. A run that worked clears the project's last failure; a
//! run that failed keeps it (`status`) until the next run starts. `Runner::done` is called after
//! every run (the app emits `changed`).
//!
//! Which provider: `Config::summary_provider` when set; else the newest session's provider with a
//! template, else the first provider (in registry order) with one. A provider that is off or that
//! no manifest claims is skipped wherever it comes in that order, and its program never runs.
//! `Config` fills in each manifest's default template for providers the config file doesn't set;
//! an empty template turns a provider off for summaries.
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
//! | 503 | `binary_missing` | the template's program isn't found |
//! | 503 | `not_executable` | the program can't be run (permissions) |
//! | 500 | `start_failed` | the program couldn't be started for another reason |
//! | 500 | `run_failed` | the private dir or the prompt file can't be written, or no thread |
//! | 504 | `timeout` | no answer within `SUMMARY_WAIT`, or a run stuck past it |
//! | 502 | `exit_nonzero` | the program exited non-zero (or was killed by a signal) |
//! | 502 | `provider_error` | the reply is an error envelope |
//! | 502 | `unparsable_reply` | the reply isn't readable (`reply`) |
//! | 502 | `reply_too_large` | the reply reached the output cap (64 KiB) and was cut |
//! | 500 | `store_failed` | the summary couldn't be stored |
//!
//! Nothing here logs session content or project names: the provider and the outcome only.

pub mod prompt;
pub mod reply;
pub mod template;

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::io::{self, Write as _};
use std::os::unix::fs::{DirBuilderExt as _, OpenOptionsExt as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use crate::api::SummaryFailure;
use crate::model::{Class, Config, Paths, ProviderId, Session, Topic};
use crate::open::{Cmd, OUTPUT_CAP, OnTimeout, Ran, Spawner};
use crate::providers::ProseSource;
use crate::providers::registry::{self, ReplyFormat};

pub use template::{PROMPT_FILE, Template, agent_program, default_template, example_template};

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
pub type Resolve = Box<dyn Fn(ProviderId, &str) -> Result<PathBuf, String> + Send + Sync>;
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

/// A project's run state. `id` tells a run's own state from a later run's; `since` is when it
/// started on `Shared::now`'s clock; `in_program` is set while its program runs.
enum Run {
    Running {
        started: i64,
        id: u64,
        since: Instant,
        in_program: Arc<AtomicBool>,
    },
    Failed(SummaryFailure),
}

/// How long past `Runner::wait` a run outside its program may still show as running. The
/// program's own limit covers only the program; a hang before it starts (reading a transcript on a
/// stuck mount, the login shell's agent search) or in the store could otherwise keep the project
/// "running", refusing every Re-run, until the app restarts. Past it the run counts as failed
/// (`timeout`) and a new one may start; the stuck thread's result, if it ever comes, is not
/// recorded once a newer run has started.
const STUCK_MARGIN: Duration = Duration::from_secs(60);

/// The names of the run dirs this process's runs still hold (`remove_stale` never touches them).
type LiveDirs = Arc<Mutex<HashSet<OsString>>>;

struct Shared {
    runner: Runner,
    runs: Mutex<HashMap<String, Run>>,
    seq: AtomicU64,
    live_dirs: LiveDirs,
    /// Held across a run's last ownership check and its save, so a run given up as stuck can't
    /// store over a newer run's summary (the newer run saves after it). Never held with `runs`
    /// across the save: status calls don't wait for the store.
    save_lock: Mutex<()>,
    /// Added to the clock (tests move time on with it).
    skew_ms: AtomicU64,
}

impl Shared {
    /// Now, on the run limit's clock (monotonic).
    fn now(&self) -> Instant {
        Instant::now() + Duration::from_millis(self.skew_ms.load(Ordering::Relaxed))
    }

    /// Whether `id` is still `key`'s current run.
    fn owns(&self, key: &str, id: u64) -> bool {
        matches!(self.runs().get(key), Some(Run::Running { id: i, .. }) if *i == id)
    }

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
                live_dirs: Arc::default(),
                save_lock: Mutex::new(()),
                skew_ms: AtomicU64::new(0),
            }),
        }
    }

    /// Move this `Summaries`' clock on by `by` (tests).
    #[cfg(test)]
    fn advance(&self, by: Duration) {
        let ms = u64::try_from(by.as_millis()).unwrap_or(u64::MAX);
        self.shared.skew_ms.fetch_add(ms, Ordering::Relaxed);
    }

    /// The run in progress for `key` (when it started), and the last run's failure. A run past
    /// its limit and `STUCK_MARGIN` is a `timeout` failure.
    pub fn status(&self, key: &str) -> (Option<i64>, Option<SummaryFailure>) {
        match self.shared.runs().get(key) {
            Some(Run::Running {
                started,
                since,
                in_program,
                ..
            }) if self.stuck(*since, in_program) => (None, Some(self.stuck_failure(*started))),
            Some(Run::Running { started, .. }) => (Some(*started), None),
            Some(Run::Failed(f)) => (None, Some(f.clone())),
            None => (None, None),
        }
    }

    /// A run that started at `since` is past its limit and `STUCK_MARGIN`, outside its program.
    fn stuck(&self, since: Instant, in_program: &AtomicBool) -> bool {
        !in_program.load(Ordering::SeqCst)
            && self.shared.now().saturating_duration_since(since)
                > self.shared.runner.wait + STUCK_MARGIN
    }

    fn stuck_failure(&self, started: i64) -> SummaryFailure {
        let limit = self.shared.runner.wait + STUCK_MARGIN;
        SummaryFailure {
            at: started + i64::try_from(limit.as_millis()).unwrap_or(i64::MAX - started),
            ..failure(&RunError::new(
                504,
                "timeout",
                format!(
                    "the run didn't end within {} s and was given up",
                    limit.as_secs()
                ),
            ))
        }
    }

    /// Start a run for `job` (see the module docs); answers when it started, epoch ms. A refusal
    /// before the run (`already_running`, the config, the template) is answered here; one that
    /// isn't `already_running` is also kept as the project's last failure.
    pub fn start(&self, job: Job) -> Result<i64, RunError> {
        let shared = &self.shared;
        let mut runs = shared.runs();
        if let Some(Run::Running {
            since, in_program, ..
        }) = runs.get(&job.key)
            && !self.stuck(*since, in_program)
        {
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
        let seq = shared.seq.fetch_add(1, Ordering::Relaxed);
        let in_program = Arc::new(AtomicBool::new(false));
        runs.insert(
            job.key.clone(),
            Run::Running {
                started,
                id: seq,
                since: shared.now(),
                in_program: Arc::clone(&in_program),
            },
        );
        drop(runs);
        let thread = Arc::clone(shared);
        let key = job.key.clone();
        let spawned = std::thread::Builder::new()
            .name("switchyard-summary".into())
            .spawn(move || {
                let shared = thread;
                let t = Instant::now();
                // A panic anywhere before the state is final is a failure, never a run that
                // stays "running" for good.
                let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let deadline = t + shared.runner.wait;
                    run(
                        &shared.runner,
                        &cfg,
                        provider,
                        &template,
                        &job,
                        Turn {
                            seq,
                            deadline,
                            in_program: &in_program,
                            live: &shared.live_dirs,
                        },
                    )
                }))
                .unwrap_or_else(|_| Err(RunError::new(500, "run_failed", "the run panicked")));
                // Stored and recorded only while the project's state is still this run's: a run
                // given up as stuck and followed by a newer one drops its result. The save lock
                // (not `runs`) is held across the check and the save.
                let dropped = |shared: &Shared| {
                    shared.log(&format!(
                        "[summary] {}: a run given up ended after {:.1} s; dropped",
                        provider.as_str(),
                        t.elapsed().as_secs_f64()
                    ));
                };
                let outcome = {
                    let _saving = shared.save_lock.lock().unwrap_or_else(|p| p.into_inner());
                    if !shared.owns(&job.key, seq) {
                        dropped(&shared);
                        return;
                    }
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let topic = made?;
                        (shared.runner.save)(&job.key, &topic).map_err(|e| {
                            RunError::new(500, "store_failed", format!("couldn't store it: {e}"))
                        })
                    }))
                    .unwrap_or_else(|_| {
                        Err(RunError::new(500, "store_failed", "storing it panicked"))
                    });
                    let mut runs = shared.runs();
                    let own =
                        matches!(runs.get(&job.key), Some(Run::Running { id, .. }) if *id == seq);
                    if !own {
                        drop(runs);
                        dropped(&shared);
                        return;
                    }
                    match &outcome {
                        Ok(()) => runs.remove(&job.key),
                        Err(e) => runs.insert(job.key.clone(), Run::Failed(failure(e))),
                    };
                    outcome
                };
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
fn plan(cfg: &Config, sources: &[Source]) -> Result<(ProviderId, Template), RunError> {
    let usable = |p: ProviderId| {
        if !registry::enabled(cfg, p) {
            return None;
        }
        // The config's (user template or the default it was resolved with), else the
        // manifest's: a plugin registered after the config was resolved has no entry yet.
        // An empty template turns summaries off for that provider.
        // With the plugin serving `p` (P6 prep), its manifest's template replaces the built-in
        // one; a user template stays the user's.
        let user = cfg.plugin(p).and_then(|c| c.summary_template.clone());
        let text = match (user, crate::plugins::serve::summary(cfg, p)) {
            (None, Some((t, _))) => t,
            _ => match cfg.summary_templates.get(&p) {
                Some(t) => t.clone(),
                None => registry::manifest(p)?.summary_template.to_owned(),
            },
        };
        (!text.trim().is_empty()).then_some((p, text))
    };
    let (provider, text) = cfg
        .summary_provider
        .into_iter()
        .chain(sources.iter().map(|s| s.session.provider))
        .chain(registry::manifests().iter().map(|m| m.id))
        .find_map(usable)
        .ok_or_else(|| {
            RunError::new(
                409,
                "no_template",
                "no provider has a summary template; set plugins.<id>.summary_template in the \
                 config file",
            )
        })?;
    let template = Template::parse(&text).map_err(|e| {
        RunError::new(
            500,
            "template_invalid",
            format!("plugins.{}.summary_template: {e}", provider.as_str()),
        )
    })?;
    Ok((provider, template))
}

/// A run's own bookkeeping: its number, its deadline, the flag set while its program runs, and
/// the live dirs set its dir goes in.
struct Turn<'a> {
    seq: u64,
    deadline: Instant,
    in_program: &'a AtomicBool,
    live: &'a LiveDirs,
}

/// One run, on its own thread (steps 1 to 4 of the module docs, short of the store).
fn run(
    runner: &Runner,
    cfg: &Config,
    provider: ProviderId,
    template: &Template,
    job: &Job,
    turn: Turn<'_>,
) -> Result<Topic, RunError> {
    let Turn {
        seq,
        deadline,
        in_program,
        live,
    } = turn;
    let max = usize::try_from(cfg.max_input_chars).unwrap_or(usize::MAX);
    let read = |p: &ProseSource, l| crate::plugins::serve::prose_tail(cfg, p, l);
    let prompt = prompt::build(&job.key, &job.sources, max, &read);
    let failed =
        |what: &str, e: &io::Error| RunError::new(500, "run_failed", format!("{what}: {e}"));
    remove_stale(&cfg.summary_dir, runner.wait, live);
    let dir = RunDir::create(&cfg.summary_dir, seq, live)
        .map_err(|e| failed("couldn't make the run's private dir", &e))?;
    let prompt_file = dir.0.join(PROMPT_FILE);
    write_private(&prompt_file, prompt.text.as_bytes())
        .map_err(|e| failed("couldn't write the prompt", &e))?;
    let program = (runner.resolve)(provider, &template.program).map_err(|e| {
        RunError::new(
            503,
            "binary_missing",
            format!("{e}{}", other_hint(cfg, provider)),
        )
    })?;
    let name = program
        .file_name()
        .unwrap_or(OsStr::new("the program"))
        .to_string_lossy()
        .into_owned();
    // Its whole process group is killed when it ends, so nothing it started outlives the run.
    let mut cmd = Cmd::new(&program)
        .current_dir(&dir.0)
        .stdin_file(&prompt_file)
        .kill_group_at_end();
    cmd.args = template.fill(&prompt_file, &dir.0);
    // An app started from Finder or the Dock has a bare PATH; an npm-installed CLI's
    // `#!/usr/bin/env node` finds node beside it.
    if let Some(path) = path_with(program.parent(), std::env::var_os("PATH")) {
        cmd = cmd.env("PATH", path);
    }
    // The limit is for the whole run: the program gets what the prompt and the search left.
    let timeout = || {
        RunError::new(
            504,
            "timeout",
            format!(
                "{name} didn't answer within {} s and was stopped",
                runner.wait.as_secs()
            ),
        )
    };
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(timeout());
    }
    // While the program runs, the run is never given up as stuck: the spawner's limit (on the
    // same clock) stops it, so a new run can't start beside a live program.
    in_program.store(true, Ordering::SeqCst);
    let ran = runner.spawner.run(&cmd, left, OnTimeout::Kill);
    in_program.store(false, Ordering::SeqCst);
    let ran = ran.map_err(|e| start_failed(cfg, provider, &program, &e))?;
    let stdout = match ran {
        Ran::TimedOut => return Err(timeout()),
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
    // `>=`: the spawner keeps at most OUTPUT_CAP bytes, so a reply that fills it can't be told
    // from one it cut.
    if stdout.len() >= OUTPUT_CAP {
        return Err(RunError::new(
            502,
            "reply_too_large",
            format!(
                "{name}'s reply is over {} KiB, more than a summary can be",
                OUTPUT_CAP / 1024
            ),
        ));
    }
    let format = match crate::plugins::serve::summary(cfg, provider) {
        Some((_, f)) => f,
        None => registry::manifest(provider).map_or(ReplyFormat::Text, |m| m.summary_reply),
    };
    let r = reply::parse(&stdout, &prompt.sent, format)?;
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

/// The error for a program that couldn't be started: not there (`binary_missing`), not
/// executable (`not_executable`), anything else (`start_failed`).
fn start_failed(cfg: &Config, provider: ProviderId, program: &Path, e: &io::Error) -> RunError {
    let (status, code, hint) = match e.kind() {
        io::ErrorKind::NotFound => (503, "binary_missing", other_hint(cfg, provider)),
        io::ErrorKind::PermissionDenied => (503, "not_executable", String::new()),
        _ => (500, "start_failed", String::new()),
    };
    RunError::new(
        status,
        code,
        format!("{} didn't start: {e}{hint}", program.display()),
    )
}

/// What to do when the preferred provider's program isn't found: it runs every summary while its
/// template is set, so the way to another provider is to name another or clear its template.
fn other_hint(cfg: &Config, provider: ProviderId) -> String {
    if cfg.summary_provider == Some(provider) {
        format!(
            "; to summarise with another provider, set summary_provider to another provider, or \
             set plugins.{}.summary_template to \"\", in the config file",
            provider.as_str()
        )
    } else {
        String::new()
    }
}

/// The dir under `Config::summary_dir` that holds the run dirs. It is Switchyard's own, so a
/// `summary_dir` the user shares with other things (say `~/Projects`) never has its own entries
/// touched.
pub const RUNS_DIR: &str = "switchyard-runs";

/// The file each run dir gets first. Only dirs holding it are ever removed as left behind.
pub const RUN_MARKER: &str = ".switchyard-run";

/// A run's private dir, in the live set while it exists; removed (with everything in it) when
/// dropped.
struct RunDir(PathBuf, LiveDirs);

impl RunDir {
    /// A new dir `run-<pid>-<seq>-<n>` under `<summary_dir>/switchyard-runs` (both made, 0700,
    /// if missing), mode 0700, never one that exists already, holding the `RUN_MARKER` file, its
    /// name in `live`.
    fn create(summary_dir: &Path, seq: u64, live: &LiveDirs) -> io::Result<RunDir> {
        let root = summary_dir.join(RUNS_DIR);
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&root)?;
        let pid = std::process::id();
        for n in 0..100 {
            let name = format!("run-{pid}-{seq}-{n}");
            let dir = root.join(&name);
            match std::fs::DirBuilder::new().mode(0o700).create(&dir) {
                Ok(()) => {
                    live.lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .insert(name.into());
                    let made = RunDir(dir, Arc::clone(live));
                    write_private(&made.0.join(RUN_MARKER), b"")?;
                    return Ok(made);
                }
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
        if let Some(name) = self.0.file_name() {
            self.1
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(name);
        }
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

/// Remove run dirs left by a run that never got to remove its own (Switchyard quit or crashed
/// meanwhile): only under `<summary_dir>/switchyard-runs`, only real dirs (not links) named
/// `run-*` that hold the `RUN_MARKER` file, never one in `live` (this process's runs hold them,
/// however old: the marker's age is wall-clock time, which a machine's sleep moves on), and only
/// once the marker is older than twice `wait`.
fn remove_stale(summary_dir: &Path, wait: Duration, live: &LiveDirs) {
    let Ok(entries) = std::fs::read_dir(summary_dir.join(RUNS_DIR)) else {
        return;
    };
    let limit = wait * 2;
    for e in entries.flatten() {
        if live
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&e.file_name())
        {
            continue;
        }
        let path = e.path();
        let is_run = e
            .file_name()
            .to_str()
            .is_some_and(|n| n.starts_with("run-"))
            && std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
        let old = std::fs::symlink_metadata(path.join(RUN_MARKER))
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_some_and(|age| age > limit);
        if is_run && old {
            let _ = std::fs::remove_dir_all(&path);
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
