//! The refresh loop (spec §3 Engine, as ccsessiond `daemon.py` `Sessions`).
//!
//! - `prime()`: the quick first read (ccsessiond `prime`): the process table, the live sessions,
//!   an index of only what they need (`Scan::Live`: every desktop record, the live sessions'
//!   transcripts), the live sessions again over that index. Its snapshot is the first one; the
//!   full index is due at the first `tick`. A second call changes nothing.
//! - `tick(now)`: what is due at `now`: the live sessions every `LIVE_POLL`, each reader's index
//!   (`Scan::Changed`) after a change under its watched read roots or on the fallback timer, or
//!   every `INDEX_POLL` for a reader that isn't watched (`watching`, SY-44.11), the process table when the live id set changed or every
//!   `PROCS_POLL` (owner resolution; every `PROCS_POLL_FAST`, before the live read, when a
//!   provider finds its live sessions in the table: `SessionProvider::live_needs_procs`). Returns
//!   whether the snapshot's rows changed, so the app can emit `changed`.
//! - `run(stop, publish)`: a blocking loop over `tick` for a background thread.
//! - `index_now(now)`: an index scan, waiting for it up to the index timeout (`switchyard --once`).
//! - `reindex()`: a handle another thread uses to ask for an index scan at once (after an archive
//!   write, spec §3 Archive) instead of at the next `INDEX_POLL`. It wakes `run`, which starts the
//!   scan and merges it as soon as it finishes (the index thread wakes `run` too).
//!
//! The index scan never holds up the live read: `tick` takes each provider's scan state out as an
//! `IndexJob` (`SessionProvider::index_job`), hands the jobs to one long-lived index thread, and
//! merges the results (`apply_index`) at the first tick after they finish, while the providers
//! keep answering `live()` from their previous index (ccsessiond scanned outside its main lock).
//! A scan still running after `INDEX_TIMEOUT` (a hung mount) is reported and not waited for; no
//! other scan starts until it ends. With `set_inline_index(true)` the jobs run inside `tick`
//! instead (tests drive the engine with a fake clock, the `Instant`s passed in, and a fake
//! `Platform`).
//!
//! Failures stay inside the engine: every provider call is guarded (a panic becomes
//! `ProviderError::Panicked`), a failing provider keeps its index rows, and its live rows are
//! dropped once its live reads have failed for `LIVE_GRACE`, so they never look current. An index
//! job that panics pauses that provider's scans, `INDEX_BACKOFF_MIN` doubling up to
//! `INDEX_BACKOFF_MAX`; files a provider skips after a panic reading them are reported
//! (`SessionProvider::index_faults`). Errors and panics go to the log set with `set_log` when
//! they start, change and clear (a repeating panic at its 1st, 2nd, 4th, 8th, ... time). A
//! caught panic reaches the panic hook (stderr) only the first time at its place in the code.
//!
//! Owners are resolved in batches (`SessionProvider::owners`) against one process table: changed
//! index rows after a scan, every row when the table changes, live rows that are new or whose
//! pid, instance or record changed.
//!
//! The snapshot holds, per ccsessiond:
//! - `live`: the live rows (`/v1/live`), in provider order, then the provider's read order.
//! - `sessions`: every index row, most recently used first (`Session::last_used`; ccsessiond:
//!   newest `last`), with the live row in place of the index row
//!   with its id (`/v1/sessions`, whose view the live read updates by id), even when the live row
//!   is another session's (a desktop transcript resumed in a terminal). A live session with no
//!   index row is in `live` only, as in ccsessiond.
//!
//! Every row carries `machine` (this host's name, as ccsessiond's default), its live `status`
//! (null when not live) and its `owner`.
//!
//! ## Config and class
//!
//! Each row's `class` is set here (`classify::Rules`): while the shared project-classes file
//! exists, a project's class is the file's (`SharedClasses`, which `set_shared_classes` hands
//! over: the engine polls the file every `INDEX_POLL` like the config file, an edit applies at
//! once, an edit with problems keeps the rules in force and is the error `engine project
//! classes`, which counts as a change for `tick`, and a write the api made through the handle
//! applies at the next tick); otherwise the project's flip, if the user set one (`ClassFlips`,
//! from the store through the `Flips` handle the api updates), else the base rule over the
//! engine's current config. An engine built with `with_providers` classifies with the defaults'
//! rule (nothing is work) until `set_config`. Its rows also carry `tooling` (the file's `tooling`
//! list) and `pr_finished` (`classify::pr_finished`), set with the class.
//!
//! With `watch_config` the engine polls the config file every `INDEX_POLL` (`ConfigWatch`: mtime,
//! size, inode). A changed file that checks out (`check_config`) becomes the config: every row is
//! classified again at once (the next snapshot shows it), and when a key the providers read
//! changed (paths, account labels) the providers are built again, on the index thread in one
//! job with their first (full) scan, while the old providers keep answering the live reads and
//! the snapshot keeps their rows; the merge of that job swaps the new providers in (with the old
//! ones' `live_since`), and their full delta replaces the old rows (see `rebuild_providers`).
//! A build that panics is tried again after a pause; a scan stuck past the index timeout is
//! abandoned when a newer config's providers are due. Keys only the engine or the opener read (`work_repos`,
//! the class keys, `provider_paths`, which the providers are built without and the opener reads
//! from the file at each open, and the summary and tag keys) rebuild nothing, so Switchyard's own
//! `provider_paths` writes cost one read of the file and no loop. A file with problems keeps the
//! previous config; its problems are the error `engine config` (logged once per distinct text,
//! cleared when the file is fixed) and are shared through the `ConfigStatus` handle, which the
//! api answers in `/api/live`. A change of that error counts as a change for `tick`. The handle
//! also keeps the last config that checked out, so an engine started again (after a panic) over
//! a file with problems starts from it, not from the defaults (`ConfigStatus::starting_config`).

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::classify::{ClassFlips, Rules};
use crate::constants::{INDEX_POLL, LIVE_POLL, PROCS_POLL};

mod watching;
use crate::model::{
    Class, ClassesRead, ClassesWatch, Config, ConfigWatch, LiveSession, LiveStatus, ProjectClasses,
    ProviderId, Session,
};
use crate::platform::{Platform, ProcInfo, host_name};
use crate::providers::registry;
use crate::providers::{
    self, IndexJob, IndexResult, ProseSource, ProviderError, ResumeCmd, Scan, SessionProvider,
    panic_message,
};
pub use watching::{ReaderWatch, WATCH_FILE, WatchStatus};

/// Between process-table reads when a provider finds its live sessions in the table: a new
/// process shows up within the phase 3 bound (≤ 2 s).
pub const PROCS_POLL_FAST: Duration = Duration::from_secs(2);

/// How long a provider's live rows outlast failing live reads before they are dropped.
pub const LIVE_GRACE: Duration = Duration::from_secs(5);

/// How long `index_now` (and `prime`) wait for an index scan, and after which `tick` reports a
/// scan as hung.
pub const INDEX_TIMEOUT: Duration = Duration::from_secs(60);

/// The first pause of a provider's index scans after one panicked; it doubles per panic.
pub const INDEX_BACKOFF_MIN: Duration = Duration::from_secs(4);

/// The longest pause of a provider's index scans.
pub const INDEX_BACKOFF_MAX: Duration = Duration::from_secs(300);

/// The desktop instance that owns a session (ccsession's `owner`): where Open routes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionOwner {
    /// The data dir holding the session's desktop record.
    pub data_dir: String,
    /// That instance's main process; null when it isn't running.
    pub pid: Option<u32>,
}

/// One session in a snapshot: the session, its live status and its owner.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Row {
    #[serde(flatten)]
    pub session: Session,
    /// Live status; null when no process is running. Always set in `Snapshot::live`.
    pub status: Option<LiveStatus>,
    /// Null for sessions no desktop instance owns (CLI sessions, opencode, agy).
    pub owner: Option<SessionOwner>,
    /// The file an archive writes (`SessionProvider::record`: a Claude desktop record, as
    /// ccsession's private `_record`), from the index row with this id. Not serialised: it is a
    /// path on this machine, for the api's archive route only.
    #[serde(skip)]
    pub record: Option<PathBuf>,
    /// How to resume the session in a terminal (`SessionProvider::resume_cmd`), for the api's
    /// open route; a live row's from its live session. Not serialised, as `record`.
    #[serde(skip)]
    pub resume: Option<ResumeCmd>,
    /// Where the session's turns are (`SessionProvider::prose_source`), for the api's session
    /// detail; a live row's from its live session. Not serialised, as `record`.
    #[serde(skip)]
    pub prose: Option<ProseSource>,
}

/// What the engine publishes, and what `switchyard --once --json` prints.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Epoch ms of the live read this snapshot is current as of (0: never read). Moves on every
    /// live read, also when nothing changed, so a reader can tell a stalled engine.
    pub at: i64,
    /// Sessions with a running process (ccsessiond `/v1/live`).
    pub live: Vec<Row>,
    /// Every indexed session, live ones as their live row (ccsessiond `/v1/sessions`). The rows
    /// are shared between snapshots while they haven't changed.
    pub sessions: Arc<Vec<Arc<Row>>>,
}

impl Snapshot {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Same rows (everything but `at`).
    pub fn same_rows(&self, other: &Snapshot) -> bool {
        self.live == other.live
            && (Arc::ptr_eq(&self.sessions, &other.sessions)
                || same_list(&self.sessions, &other.sessions))
    }
}

fn same_list(a: &[Arc<Row>], b: &[Arc<Row>]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(x, y)| Arc::ptr_eq(x, y) || **x == **y)
}

/// Asks a running engine for an index scan now (see the module docs). Clones share one request;
/// several requests before the scan starts make one scan.
#[derive(Clone, Default)]
pub struct Reindex(Arc<Signal>);

#[derive(Default)]
struct Signal {
    state: Mutex<SignalState>,
    cv: Condvar,
}

#[derive(Default)]
struct SignalState {
    /// An index scan was asked for and hasn't started.
    asked: bool,
    /// `run` should tick at once (a request, or a scan finished on the index thread).
    woken: bool,
}

impl Reindex {
    /// Ask for an index scan at once (after the running one, if any).
    pub fn request(&self) {
        let mut st = self.lock();
        st.asked = true;
        st.woken = true;
        self.0.cv.notify_all();
    }

    /// Whether a scan was asked for and hasn't started.
    pub fn asked(&self) -> bool {
        self.lock().asked
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SignalState> {
        self.0.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Wake `run` (a scan finished).
    fn wake(&self) {
        self.lock().woken = true;
        self.0.cv.notify_all();
    }

    /// Take the request, if any.
    fn take(&self) -> bool {
        std::mem::take(&mut self.lock().asked)
    }

    /// Wait up to `timeout` to be woken. True when woken (and no longer).
    fn wait(&self, timeout: Duration) -> bool {
        let st = self.lock();
        let (mut st, _) = self
            .0
            .cv
            .wait_timeout_while(st, timeout, |st| !st.woken)
            .unwrap_or_else(|p| p.into_inner());
        std::mem::take(&mut st.woken)
    }
}

/// The per-project class flips, shared between the api (which stores a change, then sets the
/// whole set here) and the engine (which applies the newest set at its next tick). Clones share
/// one set; it outlives an engine restart.
#[derive(Clone, Default)]
pub struct Flips(Arc<Mutex<FlipsState>>);

#[derive(Default)]
struct FlipsState {
    /// Bumped by every change (0: never set).
    version: u64,
    flips: Arc<ClassFlips>,
    /// A read of the stored flips that failed, tried again by the engine (`Flips::load`).
    load: Option<FlipsLoad>,
}

type FlipsLoad = Arc<dyn Fn() -> Result<ClassFlips, String> + Send + Sync>;

impl Flips {
    fn lock(&self) -> std::sync::MutexGuard<'_, FlipsState> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Replace the flips (a pending `load` is dropped: this set is newer).
    pub fn set(&self, flips: ClassFlips) {
        let mut st = self.lock();
        st.version += 1;
        st.flips = Arc::new(flips);
        st.load = None;
    }

    /// Set (`None`: clear) one project's flip in the current set: an override stored when the
    /// whole set couldn't be read back. A pending `load` stays (its read will include it).
    pub fn change(&self, key: &str, class: Option<Class>) {
        let mut st = self.lock();
        let mut flips = (*st.flips).clone();
        match class {
            Some(c) => flips.insert(key.to_owned(), c),
            None => flips.remove(key),
        };
        st.version += 1;
        st.flips = Arc::new(flips);
    }

    /// Fill the flips with `load` (a read of the store): now, and while it fails, again at the
    /// engine's `INDEX_POLL` cadence until it succeeds or `set` replaces them, so the engine never
    /// goes on without the flips the api reads. Ok(how many), or why the first read failed.
    pub fn load(
        &self,
        load: impl Fn() -> Result<ClassFlips, String> + Send + Sync + 'static,
    ) -> Result<usize, String> {
        match load() {
            Ok(flips) => {
                let n = flips.len();
                self.set(flips);
                Ok(n)
            }
            Err(e) => {
                self.lock().load = Some(Arc::new(load));
                Err(e)
            }
        }
    }

    /// Try a failed `load` again. None when none is pending.
    fn retry(&self) -> Option<Result<(), String>> {
        let load = self.lock().load.clone()?;
        // Not under the lock: an override may set the flips meanwhile, and wins.
        let flips = load();
        let mut st = self.lock();
        match flips {
            Ok(f) if st.load.is_some() => {
                st.version += 1;
                st.flips = Arc::new(f);
                st.load = None;
                Some(Ok(()))
            }
            Ok(_) => Some(Ok(())),
            Err(e) => Some(Err(e)),
        }
    }

    /// The flips and their version (0: never set).
    fn get(&self) -> (u64, Arc<ClassFlips>) {
        let st = self.lock();
        (st.version, Arc::clone(&st.flips))
    }
}

/// The config file's problems as the engine last saw them (`None`: none, or no file watched),
/// shared with the api, and the last config that checked out, for the next engine. Clones share
/// one value; the app keeps it across engine restarts.
#[derive(Clone, Default)]
pub struct ConfigStatus(Arc<Mutex<StatusState>>);

#[derive(Default)]
struct StatusState {
    error: Option<String>,
    good: Option<Config>,
    /// The config the engine classifies with.
    current: Option<Config>,
}

impl ConfigStatus {
    fn lock(&self) -> std::sync::MutexGuard<'_, StatusState> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Why the config file wasn't applied, if it wasn't.
    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// The last config read from the file that checked out (`None` before one did).
    pub fn last_good(&self) -> Option<Config> {
        self.lock().good.clone()
    }

    /// The config the engine classifies rows with (`None` before an engine shared this handle),
    /// for the api to apply a flip change before the engine's next tick does.
    pub fn current(&self) -> Option<Config> {
        self.lock().current.clone()
    }

    /// The config a new engine starts with: the file's, else (it has problems) the last good one
    /// this app saw, else the last good copy on disk (`ConfigWatch::load`), else the defaults;
    /// and the problems as one line.
    pub fn starting_config(&self, watch: &mut ConfigWatch) -> (Config, Option<String>) {
        let (config, error) = watch.load();
        match (error, self.last_good()) {
            (Some(e), Some(good)) => (good, Some(e)),
            (error, _) => (config, error),
        }
    }

    fn set(&self, error: Option<String>) {
        self.lock().error = error;
    }

    fn set_good(&self, config: &Config) {
        self.lock().good = Some(config.clone());
    }

    fn set_current(&self, config: &Config) {
        self.lock().current = Some(config.clone());
    }
}

/// The shared project-classes file (spec §2 Classification, `model::project_classes`): where it
/// is, its rules in force and its problems, shared between the engine (which reads the file at
/// the config file's cadence and classifies with the rules), the api (which classifies its
/// answers with them, writes a per-project flip to the file and sets the rules it wrote here,
/// so they apply at the engine's next tick) and the app. Clones share one value; it outlives an
/// engine restart. The default handle names no file: nothing is read, the legacy rule applies.
#[derive(Clone, Default)]
pub struct SharedClasses(Arc<Mutex<SharedState>>);

#[derive(Default)]
struct SharedState {
    file: Option<PathBuf>,
    last_good: Option<PathBuf>,
    /// The rules in force: the file's, or the last good ones while it has problems. `None`: no
    /// file (or one with problems and nothing good before it).
    rules: Option<Arc<ProjectClasses>>,
    error: Option<String>,
    /// Bumped by every change of `rules`.
    version: u64,
}

impl SharedClasses {
    /// The shared file at `file`, with its last good copy at `last_good`, read now
    /// (`ClassesWatch::load`), so the api has its rules before the engine's first tick.
    pub fn open(file: PathBuf, last_good: Option<PathBuf>) -> SharedClasses {
        let (rules, error) = ClassesWatch::new(file.clone(), last_good.clone()).load();
        SharedClasses(Arc::new(Mutex::new(SharedState {
            file: Some(file),
            last_good,
            rules: rules.map(Arc::new),
            error,
            version: 1,
        })))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, SharedState> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The shared file's path; `None` for a handle that names none.
    pub fn file(&self) -> Option<PathBuf> {
        self.lock().file.clone()
    }

    /// The rules in force (`None`: the legacy rule applies).
    pub fn rules(&self) -> Option<Arc<ProjectClasses>> {
        self.lock().rules.clone()
    }

    /// The file's problems, while it has any.
    pub fn error(&self) -> Option<String> {
        self.lock().error.clone()
    }

    /// The file is there now (looked at on each call, not the engine's last poll, so a file made
    /// or removed a moment ago counts at once): a per-project flip goes to it, not to the store.
    pub fn in_use(&self) -> bool {
        self.file().is_some_and(|f| f.exists())
    }

    /// Use `rules`, just written to the file (which so checks out), from the engine's next tick
    /// on, and drop the problems an earlier read reported.
    pub fn wrote(&self, rules: ProjectClasses) {
        self.set_rules(Some(rules));
        self.lock().error = None;
    }

    /// Use `rules` from the engine's next tick on.
    pub fn set_rules(&self, rules: Option<ProjectClasses>) {
        let mut st = self.lock();
        let rules = rules.map(Arc::new);
        if st.rules != rules {
            st.rules = rules;
            st.version += 1;
        }
    }

    /// A watch of the file for an engine (none without a file).
    fn watch(&self) -> Option<ClassesWatch> {
        let st = self.lock();
        Some(ClassesWatch::new(st.file.clone()?, st.last_good.clone()))
    }

    /// A read of the file: its rules replace the ones in force (`Ok(None)`: no file), its
    /// problems keep them.
    fn read(&self, read: ClassesRead) {
        match read {
            Ok(rules) => {
                self.set_rules(rules);
                self.lock().error = None;
            }
            Err(e) => self.lock().error = Some(e),
        }
    }

    /// The rules and their version.
    fn get(&self) -> (u64, Option<Arc<ProjectClasses>>) {
        let st = self.lock();
        (st.version, st.rules.clone())
    }
}

/// A provider and what the engine holds from it.
struct Slot {
    provider: Box<dyn SessionProvider>,
    name: &'static str,
    /// Index rows by id (status null), with their owner.
    index: HashMap<String, Arc<Row>>,
    /// The last live read, with owners.
    live: Vec<(LiveSession, Option<SessionOwner>)>,
    /// When a live read last succeeded.
    live_ok: Option<Instant>,
    /// Index scans paused after a panic: (until, this pause).
    backoff: Option<(Instant, Duration)>,
    /// A scan other than `Scan::Live` has merged: the index holds all the provider's sessions.
    read_full: bool,
    /// `provider.provider()`, read once.
    kind: ProviderId,
    /// When its last index job was made or merged (its own cadence: `Engine::next_index`).
    last_index: Option<Instant>,
    /// When its last index that read everything (`index_changed(None)`) was made, and when its
    /// last result merged.
    last_full: Option<Instant>,
    last_merge: Option<Instant>,
    /// Its read roots' watch (`watching`).
    watch: watching::SlotWatch,
}

impl Slot {
    fn new(provider: Box<dyn SessionProvider>) -> Slot {
        Slot {
            name: provider.provider().as_str(),
            kind: provider.provider(),
            provider,
            index: HashMap::new(),
            live: Vec::new(),
            live_ok: None,
            backoff: None,
            read_full: false,
            last_index: None,
            last_full: None,
            last_merge: None,
            watch: watching::SlotWatch::default(),
        }
    }
}

/// The providers whose sessions the published snapshot holds in full (`Engine::full_index`):
/// each has merged a scan other than the prime's (`Scan::Live`), so a session of theirs missing
/// from the snapshot is gone. A provider whose scans fail or are paused keeps only what it had.
/// Clones share one set, which the engine updates whenever it publishes a snapshot.
#[derive(Clone, Default)]
pub struct FullIndex(Arc<Mutex<BTreeSet<ProviderId>>>);

impl FullIndex {
    /// The providers, as of the snapshot published last.
    pub fn providers(&self) -> BTreeSet<ProviderId> {
        self.0.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    fn set(&self, providers: BTreeSet<ProviderId>) {
        *self.0.lock().unwrap_or_else(|p| p.into_inner()) = providers;
    }
}

/// One scan's jobs, by slot.
type Jobs = Vec<(usize, IndexJob)>;

/// One scan's results, by slot: the job's result, or the message of its panic.
type JobResults = Vec<(usize, Result<IndexResult, String>)>;

/// The long-lived index thread: jobs in, results out.
struct Worker {
    jobs: Sender<Jobs>,
    results: Receiver<JobResults>,
}

/// The index thread; each finished scan wakes `run` through `wake`.
fn spawn_worker(wake: Reindex) -> std::io::Result<Worker> {
    let (jobs, inbox) = mpsc::channel::<Jobs>();
    let (outbox, results) = mpsc::channel();
    std::thread::Builder::new()
        .name("switchyard-index".into())
        .spawn(move || {
            for batch in inbox {
                if outbox.send(run_jobs(batch)).is_err() {
                    break;
                }
                wake.wake();
            }
        })?;
    Ok(Worker { jobs, results })
}

/// An index scan handed to the worker.
struct Pending {
    started: Instant,
    /// Reported as running past the timeout.
    late: bool,
    /// What the scan reads (a `Scan::Live` one leaves sessions out).
    scan: Scan,
    /// It builds new providers (`rebuild_providers`).
    rebuild: bool,
}

/// The slot a provider rebuild's job (`rebuild_providers`) goes under: none, it covers them all.
const REBUILD: usize = usize::MAX;

/// Where an error came from: a provider's name or `engine`, and the read.
type ErrorKey = (&'static str, &'static str);

/// Where `set_log` sends its lines.
type LogSink = Box<dyn Fn(&str) + Send>;

const ENGINE: &str = "engine";

/// The engine's error key for the shared project-classes file.
const CLASSES: &str = "project classes";

pub struct Engine {
    platform: Box<dyn Platform>,
    slots: Vec<Slot>,
    machine: String,
    /// The last process table read, kept when a read fails.
    procs: Vec<ProcInfo>,
    procs_every: Duration,
    live_ids: BTreeSet<(ProviderId, String)>,
    last_live: Option<Instant>,
    last_procs: Option<Instant>,
    worker: Option<Worker>,
    spawn: fn(Reindex) -> std::io::Result<Worker>,
    pending: Option<Pending>,
    inline_index: bool,
    index_timeout: Duration,
    snapshot: Arc<Snapshot>,
    /// Every slot's index rows, sorted as `sessions`; rebuilt when an index row changes.
    base: Vec<Arc<Row>>,
    base_dirty: bool,
    /// The plugins' tags (`plugins::serve::tags_generation`) and each slot's switch the index
    /// rows were last tagged with (`retag_index`).
    tags_seen: Option<(u64, Vec<bool>)>,
    /// The last failure of each read still failing, as "<source> <read>: <error>".
    errors: BTreeMap<ErrorKey, String>,
    /// Panics per read since it last succeeded.
    panics: BTreeMap<ErrorKey, u64>,
    log: Option<LogSink>,
    reindex: Reindex,
    /// The running scan on the index thread was asked for: its end wakes `run` for the merge.
    /// A regular scan's end doesn't, so the poll cadence stays as it was.
    urgent: bool,
    /// The config the rows are classified with (see the module docs).
    config: Config,
    /// The flips applied, with their `Flips` version.
    flips: Arc<ClassFlips>,
    flips_seen: u64,
    flips_handle: Flips,
    /// The shared file's rules applied, with their `SharedClasses` version, and the watch of the
    /// file (none until `set_shared_classes`).
    shared: Option<Arc<ProjectClasses>>,
    shared_seen: u64,
    shared_handle: SharedClasses,
    classes_watch: Option<ClassesWatch>,
    last_classes: Option<Instant>,
    /// Every row needs its class set again (the config or the flips changed).
    reclassify_due: bool,
    /// The providers must be built again from `config` (a key they read changed).
    providers_due: bool,
    watch: Option<ConfigWatch>,
    last_config: Option<Instant>,
    config_status: ConfigStatus,
    /// Builds the providers for a config (`providers::all`; tests put fakes in), on the index
    /// thread.
    make_providers: ProviderFactory,
    /// Rebuilds paused after one panicked: (until, this pause).
    rebuild_backoff: Option<(Instant, Duration)>,
    /// When a failed read of the stored flips (`Flips::load`) was last tried again.
    last_flips_try: Option<Instant>,
    /// The results end of a scan given up while stuck (`abandon_scan`), until its thread ends.
    stuck: Option<Receiver<JobResults>>,
    /// The next scan is a full one: a scan given up took the providers' scan state with it.
    full_due: bool,
    /// The `read_full` providers as of the current snapshot (`full_index`), and a copy the
    /// engine compares with.
    full: FullIndex,
    full_now: BTreeSet<ProviderId>,
    /// The providers the next rebuild is for (`providers_due`).
    rebuild_ids: BTreeSet<ProviderId>,
    /// The providers the running rebuild is for: due again if it fails or is given up.
    rebuilding: BTreeSet<ProviderId>,
    /// The process names the table is read for: the enabled providers' and `HOST_NAMES`.
    proc_names: Vec<&'static str>,
    /// The registry's plugin set as last seen (`registry::generation`, `plugin_keys`): a
    /// change builds the plugins that came, went or changed.
    plugin_gen: u64,
    plugin_keys: Vec<(ProviderId, String)>,
    /// The registry's first-party agents read by their plugin, as last seen (`registry::readers`).
    reader_keys: Vec<(ProviderId, String)>,
    /// The continuous shadows' tees (`set_shadow`), one per plugin that shadows a provider.
    shadows: Vec<crate::plugins::shadow_run::ShadowTee>,
    /// What the readers' watches saw since each one's last index (`watching`).
    changes: watching::Changes,
    /// Where the watch status goes (`set_watch_status`), and what was written last.
    watch_status: Option<PathBuf>,
    watch_written: Option<WatchStatus>,
    /// Watch the readers' roots (off: every reader indexes every `INDEX_POLL`, as before).
    watching: bool,
}

/// Builds the providers for a config: those of the ids given that are on in it.
type ProviderFactory =
    Arc<dyn Fn(&Config, &BTreeSet<ProviderId>) -> Vec<Box<dyn SessionProvider>> + Send + Sync>;

/// A rebuild job's result: the ids it was for, and each provider built with its first scan's
/// result, or the panic of running that scan. An id with no provider built is off now: its slot
/// goes.
type Rebuilt = (
    BTreeSet<ProviderId>,
    Vec<(Box<dyn SessionProvider>, Result<IndexResult, String>)>,
    Config,
);

impl Engine {
    /// The engine over the providers on in `config` (`providers::registry`), on `platform`.
    pub fn new(config: &Config, platform: impl Platform + 'static) -> Engine {
        let all = registry::manifests().iter().map(|m| m.id).collect();
        let mut engine = Self::with_providers(platform, build_providers(config, &all));
        engine.config = config.clone();
        engine.proc_names = proc_names(config);
        engine
    }

    /// As `new`, with `provider` in place of the Rust reader for its id: the P6 projection
    /// `examples/plugin_idle --plugin-alone` measures (SY-44.10). A config change that builds
    /// that id again builds the Rust reader back. `provider` goes last, and only when its id is
    /// enabled in `config`, as its Rust reader would be.
    #[doc(hidden)]
    pub fn replacing(
        config: &Config,
        platform: impl Platform + 'static,
        provider: Box<dyn SessionProvider>,
    ) -> Engine {
        Self::replacing_all(config, platform, vec![provider])
    }

    /// `replacing` for several providers at once (SY-44.12: the Claude, agy and opencode
    /// plugins alone together), in the order given.
    #[doc(hidden)]
    pub fn replacing_all(
        config: &Config,
        platform: impl Platform + 'static,
        replaced: Vec<Box<dyn SessionProvider>>,
    ) -> Engine {
        let mut all: BTreeSet<ProviderId> = registry::manifests().iter().map(|m| m.id).collect();
        for p in &replaced {
            all.remove(&p.provider());
        }
        let mut providers = build_providers(config, &all);
        let enabled: BTreeSet<ProviderId> = registry::enabled_manifests(&for_providers(config))
            .map(|m| m.id)
            .collect();
        providers.extend(
            replaced
                .into_iter()
                .filter(|p| enabled.contains(&p.provider())),
        );
        let mut engine = Self::with_providers(platform, providers);
        engine.config = config.clone();
        engine.proc_names = proc_names(config);
        engine
    }

    pub fn with_providers(
        platform: impl Platform + 'static,
        providers: Vec<Box<dyn SessionProvider>>,
    ) -> Engine {
        quiet_caught_panics();
        // These are the agents' providers now: one built without a Rust shadow makes its
        // reader's rows the whole truth for the search index again.
        crate::plugins::paired::settle();
        let fast = providers.iter().any(|p| p.live_needs_procs());
        Engine {
            platform: Box::new(platform),
            slots: providers.into_iter().map(Slot::new).collect(),
            machine: host_name(),
            procs: Vec::new(),
            procs_every: if fast { PROCS_POLL_FAST } else { PROCS_POLL },
            live_ids: BTreeSet::new(),
            last_live: None,
            last_procs: None,
            worker: None,
            spawn: spawn_worker,
            pending: None,
            inline_index: false,
            index_timeout: INDEX_TIMEOUT,
            snapshot: Arc::new(Snapshot::empty()),
            base: Vec::new(),
            base_dirty: false,
            tags_seen: None,
            errors: BTreeMap::new(),
            panics: BTreeMap::new(),
            log: None,
            reindex: Reindex::default(),
            urgent: false,
            // Only its class keys matter until `set_config`; no path is read from it.
            config: Config::defaults(&crate::model::Paths {
                home: PathBuf::new(),
                claude_config_dir: None,
                xdg_config_home: None,
                xdg_data_home: None,
            }),
            flips: Arc::default(),
            flips_seen: 0,
            flips_handle: Flips::default(),
            shared: None,
            shared_seen: 0,
            shared_handle: SharedClasses::default(),
            classes_watch: None,
            last_classes: None,
            reclassify_due: false,
            providers_due: false,
            watch: None,
            last_config: None,
            config_status: ConfigStatus::default(),
            make_providers: Arc::new(build_providers),
            rebuild_backoff: None,
            last_flips_try: None,
            stuck: None,
            full_due: false,
            full: FullIndex::default(),
            full_now: BTreeSet::new(),
            rebuild_ids: BTreeSet::new(),
            rebuilding: BTreeSet::new(),
            proc_names: Vec::new(),
            plugin_gen: registry::generation(),
            plugin_keys: registry::plugin_keys(),
            reader_keys: registry::readers(),
            shadows: Vec::new(),
            changes: watching::Changes::default(),
            watch_status: None,
            watch_written: None,
            watching: true,
        }
        .with_proc_names()
    }

    /// `proc_names` for the config as it stands.
    fn with_proc_names(mut self) -> Engine {
        self.proc_names = proc_names(&self.config);
        self
    }

    /// Build providers with `make` when the config changes a key they read (tests).
    #[cfg(test)]
    fn set_make_providers(
        &mut self,
        make: impl Fn(&Config) -> Vec<Box<dyn SessionProvider>> + Send + Sync + 'static,
    ) {
        self.make_providers = Arc::new(move |c, _| make(c));
    }

    /// Use `config` from the next tick on: rows are classified again, and a provider built
    /// again when a key it reads changed (see the module docs; on a `with_providers` engine
    /// that replaces its providers with the registry's).
    pub fn set_config(&mut self, config: Config) {
        if self.config == config {
            return;
        }
        let running = self.slots.iter().map(|s| s.kind);
        let ids = changed_providers(&self.config, &config, running);
        if !ids.is_empty() {
            self.rebuild_ids.extend(ids);
            self.providers_due = true;
            // A new config gets its own try at once.
            self.rebuild_backoff = None;
        }
        self.reclassify_due = true;
        self.config = config;
        self.proc_names = proc_names(&self.config);
        self.config_status.set_current(&self.config);
    }

    /// A plugin approved, revoked, changed or gone (`plugins::active::load`) is built again, or
    /// its slot goes.
    fn poll_plugins(&mut self) {
        let g = registry::generation();
        if g == self.plugin_gen {
            return;
        }
        self.plugin_gen = g;
        let now = registry::plugin_keys();
        let readers = registry::readers();
        let ids: BTreeSet<ProviderId> = now
            .iter()
            .filter(|k| !self.plugin_keys.contains(k))
            .chain(self.plugin_keys.iter().filter(|k| !now.contains(k)))
            .chain(readers.iter().filter(|k| !self.reader_keys.contains(k)))
            .chain(self.reader_keys.iter().filter(|k| !readers.contains(k)))
            .map(|(id, _)| *id)
            .collect();
        self.plugin_keys = now;
        self.reader_keys = readers;
        if !ids.is_empty() {
            self.rebuild_ids.extend(ids);
            self.providers_due = true;
            self.rebuild_backoff = None;
            self.proc_names = proc_names(&self.config);
        }
    }

    /// The config the rows are classified with.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Take the per-project flips from `flips` (one the caller keeps across engine restarts,
    /// which the api sets).
    pub fn set_flips(&mut self, flips: Flips) {
        self.flips_handle = flips;
        self.flips_seen = 0;
    }

    /// Classify with the shared project-classes file `classes` names, and watch the file (see
    /// the module docs). Its problems as of now are among `errors()` (not logged here).
    pub fn set_shared_classes(&mut self, classes: SharedClasses) {
        self.classes_watch = classes.watch();
        self.last_classes = None;
        self.shared_seen = 0;
        match classes.error() {
            Some(e) => self.fail_text((ENGINE, CLASSES), e, false, false),
            None => self.clear((ENGINE, CLASSES)),
        }
        self.shared_handle = classes;
    }

    /// Watch the config file (see the module docs). `error` is the problem of the read the engine
    /// was built from, if it had one (`ConfigWatch::load`).
    pub fn watch_config(&mut self, watch: ConfigWatch, error: Option<String>) {
        self.watch = Some(watch);
        self.last_config = None;
        // Not logged here: the caller logs `errors()` after the prime, as the app does.
        match error {
            Some(e) => self.fail_text((ENGINE, "config"), e, false, false),
            None => self.config_status.set_good(&self.config),
        }
        self.config_status
            .set(self.errors.get(&(ENGINE, "config")).cloned());
    }

    /// Share the config file's problems through `status` (one the caller keeps across engine
    /// restarts).
    pub fn set_config_status(&mut self, status: ConfigStatus) {
        status.set(self.config_status.error());
        status.set_current(&self.config);
        self.config_status = status;
    }

    /// The name stamped on every row (default: the host name up to its first dot).
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// Use another machine name. Rows already read keep the old one until they are read again.
    pub fn set_machine(&mut self, machine: impl Into<String>) {
        self.machine = machine.into();
    }

    /// Run index scans inside `tick` instead of on the index thread.
    pub fn set_inline_index(&mut self, inline: bool) {
        self.inline_index = inline;
    }

    /// How long to wait for an index scan (default `INDEX_TIMEOUT`).
    pub fn set_index_timeout(&mut self, timeout: Duration) {
        self.index_timeout = timeout;
    }

    /// Where errors and caught panics are reported, one line each (default: nowhere; `errors()`
    /// always has the current ones).
    pub fn set_log(&mut self, log: impl Fn(&str) + Send + 'static) {
        self.log = Some(Box::new(log));
    }

    /// The handle that asks this engine for an index scan at once.
    pub fn reindex(&self) -> Reindex {
        self.reindex.clone()
    }

    /// Tee the shadowed provider's raw index deltas and live rows to a continuous shadow
    /// (`plugins::shadow_run`), one per provider (a second for the same provider replaces the
    /// first). Set it before the first index scan, so its first delta is the full one.
    pub fn set_shadow(&mut self, tee: crate::plugins::shadow_run::ShadowTee) {
        self.shadows.retain(|t| t.id() != tee.id());
        self.shadows.push(tee);
    }

    /// Take requests from `reindex` (one the caller keeps across engine restarts). Set it before
    /// the first index scan, so the index thread wakes `run` through it too.
    pub fn set_reindex(&mut self, reindex: Reindex) {
        self.reindex = reindex;
    }

    /// The current snapshot.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(&self.snapshot)
    }

    /// The process table the owners were resolved against.
    pub fn procs(&self) -> &[ProcInfo] {
        &self.procs
    }

    /// The providers whose sessions the current snapshot holds in full (see `FullIndex`). The
    /// app's search index reads it from another thread, so it deletes a provider's sessions
    /// only once they have all been read. It changes with the snapshot (in `rebuild`), so it is
    /// never ahead of the one published.
    pub fn full_index(&self) -> FullIndex {
        self.full.clone()
    }

    /// The `read_full` providers.
    fn read_full(&self) -> BTreeSet<ProviderId> {
        self.slots
            .iter()
            .filter(|s| s.read_full)
            .map(|s| s.kind)
            .collect()
    }

    /// Whether an index scan is running on the index thread.
    pub fn indexing(&self) -> bool {
        self.pending.is_some()
    }

    /// Reads failing as of their last try, as "<provider|engine> <read>: <error>". A failed
    /// provider read keeps that provider's previous rows (live rows for `LIVE_GRACE`).
    pub fn errors(&self) -> Vec<String> {
        self.errors
            .iter()
            .map(|((source, what), e)| format!("{source} {what}: {e}"))
            .collect()
    }

    /// The quick first read (see the module docs). Also restarts the cadence at `now`, with the
    /// full index due at once. Once primed, it only returns the current snapshot.
    pub fn prime(&mut self, now: Instant) -> Arc<Snapshot> {
        if self.primed() {
            return self.snapshot();
        }
        // The first rows get their flips and the shared file's rules already.
        self.take_flips();
        self.take_shared();
        self.read_procs(now);
        // The process table was read just now: don't read it again for the new live id set.
        self.read_live(now, false);
        // A scan that times out is reported and merged by a later tick.
        let _ = self.index_wait(Scan::Live, now);
        self.read_live(now, false);
        self.rebuild();
        self.stamp();
        for slot in &mut self.slots {
            slot.last_index = None;
            slot.last_full = None;
            slot.last_merge = None;
        }
        self.snapshot()
    }

    /// Whether `prime()` has run.
    pub fn primed(&self) -> bool {
        self.last_live.is_some()
    }

    /// Run what is due at `now` (primes first if needed). True when the snapshot's rows changed,
    /// or the config file's error did.
    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.primed() {
            let before = self.snapshot();
            return !self.prime(now).same_rows(&before);
        }
        let mut dirty = false;
        let mut indexed = false;
        let mut config_changed = false;
        if self.watch.is_some() && due(self.last_config, INDEX_POLL, now) {
            config_changed = self.poll_config(now);
        }
        if self.classes_watch.is_some() && due(self.last_classes, INDEX_POLL, now) {
            config_changed |= self.poll_classes(now);
        }
        if let Some(d) = self.poll_index(now) {
            dirty |= d;
            indexed = true;
        }
        if self.pending.is_none() {
            self.urgent = false;
        }
        self.poll_stuck();
        self.poll_plugins();
        // A scan stuck past the index timeout (a path on a hung mount, say) doesn't hold up the
        // providers of a newer config when they can start now: it is abandoned, with its thread.
        // One at a time: while an abandoned scan still runs, the next stuck one is waited for.
        let rebuild_paused = self.rebuild_backoff.is_some_and(|(until, _)| now < until);
        if self.providers_due
            && !rebuild_paused
            && self.stuck.is_none()
            && self.pending.as_ref().is_some_and(|p| p.late)
        {
            self.abandon_scan(now);
        }
        // The new providers start once the running scan (the old ones') is merged.
        if self.providers_due && self.pending.is_none() && !rebuild_paused {
            match self.rebuild_providers(now) {
                Some(d) => {
                    dirty |= d;
                    indexed = true;
                }
                // Its merge wakes `run`, so the new rows don't wait for the next live read.
                None => self.urgent = true,
            }
        }
        if due(self.last_flips_try, INDEX_POLL, now) {
            self.last_flips_try = Some(now);
            self.retry_flips();
        }
        dirty |= self.reclassify();
        self.check_watches(now);
        // A requested scan starts once the running one is merged; it covers every reader.
        let asked = self.pending.is_none() && self.reindex.take();
        if asked || (self.pending.is_none() && self.index_due(now)) {
            let full = std::mem::take(&mut self.full_due);
            let scan = if full { Scan::Full } else { Scan::Changed };
            let all = asked || full;
            let ran = if self.inline_index {
                let jobs = self.jobs(scan, now, all);
                Some(self.apply_results(run_jobs(jobs), scan, now))
            } else {
                let jobs = self.jobs(scan, now, all);
                self.send_jobs(jobs, scan, now)
            };
            match ran {
                Some(d) => {
                    dirty |= d;
                    indexed = true;
                }
                None => self.urgent = asked,
            }
        }
        // After an index merge the live rows are laid over the new index rows at once.
        let live_due = indexed || due(self.last_live, LIVE_POLL, now);
        if live_due {
            dirty |= self.read_live(now, true);
        }
        let changed = (dirty || self.read_full() != self.full_now) && self.rebuild();
        if live_due {
            self.stamp();
        }
        changed || config_changed
    }

    /// An index scan (after the one running, if any), then the live rows over it. Waits up to
    /// the index timeout; past it, the scan is left running and reported. Ok(true) when the
    /// snapshot's rows changed.
    pub fn index_now(&mut self, now: Instant) -> Result<bool, String> {
        let mut dirty = self.index_wait(Scan::Changed, now)?;
        dirty |= self.read_live(now, true);
        let changed = dirty && self.rebuild();
        self.stamp();
        Ok(changed)
    }

    /// When the next read is due (in the past when overdue). `None` before `prime()`.
    pub fn next_due(&self) -> Option<Instant> {
        let live = self.last_live? + LIVE_POLL;
        if self.pending.is_some() {
            // The scan's result is picked up by the next live read, or when it wakes `run`.
            return Some(live);
        }
        if self.reindex.asked() {
            return self.last_live;
        }
        let index = self
            .slots
            .iter()
            .map(|s| self.next_index(s))
            .min()
            .flatten();
        Some(match index {
            Some(t) => live.min(t),
            None if self.slots.is_empty() => live,
            None => self.last_live?,
        })
    }

    /// When slot `s`'s next index is due (`None`: now). Watched: once a change's events settled,
    /// `CHANGE_GAP` after its last index and `REST` after its last merge, and on the fallback
    /// timer from its last index that read everything. Not watched: every `INDEX_POLL`. A paused
    /// one, not before its pause ends.
    fn next_index(&self, s: &Slot) -> Option<Instant> {
        // Not indexed since the prime: due now, or when its pause ends.
        let Some(last) = s.last_index else {
            return s.backoff.map(|(until, _)| until);
        };
        let at = if s.watch.state.on() {
            let fall = s.last_full.unwrap_or(last) + self.fallback();
            let gap = (last + watching::CHANGE_GAP)
                .max(s.last_merge.map_or(last, |m| m + watching::REST));
            match self.changes.ready(s.kind) {
                Some(None) => gap.min(fall),
                Some(Some(t)) => t.max(gap).min(fall),
                None => fall,
            }
        } else {
            last + INDEX_POLL
        };
        Some(match s.backoff {
            Some((until, _)) => at.max(until),
            None => at,
        })
    }

    /// Whether a reader's index is due at `now`. A full scan due after one was given up runs at
    /// the next reader's cadence; `changes_lost` made every watched reader due after its gap.
    fn index_due(&self, now: Instant) -> bool {
        self.slots
            .iter()
            .any(|s| self.next_index(s).is_none_or(|t| t <= now))
    }

    /// The changes the readers' last jobs took are read again: the jobs' results were lost (an
    /// index thread that stopped, a scan given up).
    fn changes_lost(&mut self) {
        for slot in &self.slots {
            self.changes.all(slot.kind);
        }
    }

    /// The fallback index period of a watched reader (`index_fallback_secs`); the counter-check
    /// of a dropped event.
    fn fallback(&self) -> Duration {
        Duration::from_secs(u64::from(self.config.index_fallback_secs.max(1)))
    }

    /// Bring every reader's watch up to date (`SlotWatch::check`); the status file is written
    /// again when a state changed.
    fn check_watches(&mut self, now: Instant) {
        if !self.watching {
            return;
        }
        let mut lines = Vec::new();
        for slot in &mut self.slots {
            let provider = &slot.provider;
            let changed = slot.watch.check(slot.kind, &self.changes, now, || {
                guarded(|| Ok(provider.watch_roots())).ok().flatten()
            });
            // A reader with no roots is the quiet default: nothing to say.
            if changed && !matches!(slot.watch.state, watching::Watching::NoRoots) {
                let line = match slot.watch.status(slot.name) {
                    ReaderWatch {
                        state,
                        why: None,
                        folders,
                        ..
                    } => {
                        format!("[engine] {}: {state} {folders} folders", slot.name)
                    }
                    ReaderWatch {
                        state,
                        why: Some(why),
                        ..
                    } => {
                        format!(
                            "[engine] {}: {state} every {} s: {why}",
                            slot.name,
                            INDEX_POLL.as_secs()
                        )
                    }
                };
                lines.push(line);
            }
        }
        for line in lines {
            self.say(&line);
        }
        // Compared with what was written last: a fallback period edited in the config file
        // shows too.
        self.write_watch_status();
    }

    /// Write the status file (`set_watch_status`), when it differs from the last written.
    fn write_watch_status(&mut self) {
        let Some(path) = self.watch_status.clone() else {
            return;
        };
        let status = self.watch_report();
        if self.watch_written.as_ref() == Some(&status) {
            return;
        }
        // Written or not, not tried again until it changes (a failure is logged once).
        if let Err(e) = status.write(&path) {
            self.say(&format!("[engine] watch status {}: {e}", path.display()));
        }
        self.watch_written = Some(status);
    }

    /// How each reader is indexed now: watched (on change) or polled, and why.
    pub fn watch_report(&self) -> WatchStatus {
        WatchStatus {
            fallback_secs: self.fallback().as_secs(),
            poll_secs: INDEX_POLL.as_secs(),
            readers: self.slots.iter().map(|s| s.watch.status(s.name)).collect(),
        }
    }

    /// Write how each reader is indexed to `path` whenever it changes (`switchyard doctor`
    /// reads it).
    pub fn set_watch_status(&mut self, path: PathBuf) {
        self.watch_status = Some(path);
        self.watch_written = None;
    }

    /// Watch the readers' roots (on by default); off, every reader indexes every `INDEX_POLL`.
    pub fn set_watching(&mut self, on: bool) {
        self.watching = on;
        if !on {
            for slot in &mut self.slots {
                slot.watch = watching::SlotWatch::default();
            }
        }
    }

    /// Prime if needed, then tick until `stop` is set. `publish(snapshot, changed)` gets every
    /// snapshot after a read (`changed`: its rows differ from the previous one's). A tick that
    /// panics (a bug in the engine itself) is logged and the loop goes on. A `reindex` request,
    /// and the end of the scan it started, cut the wait short: the tick runs at once.
    pub fn run(&mut self, stop: &AtomicBool, mut publish: impl FnMut(&Arc<Snapshot>, bool)) {
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            let woken = match self.next_due() {
                // Woken by a regular scan's end: back to waiting for the next read.
                Some(next) if next > now => {
                    self.reindex.wait((next - now).min(LIVE_POLL))
                        && (self.urgent || self.reindex.asked())
                }
                _ => true,
            };
            if woken {
                let now = Instant::now();
                match caught(|| self.tick(now)) {
                    Ok(changed) => {
                        self.clear((ENGINE, "tick"));
                        publish(&self.snapshot, changed);
                    }
                    Err(p) => {
                        let e = ProviderError::Panicked(panic_message(&*p));
                        self.fail((ENGINE, "tick"), &e, true);
                        // Not again at once: the next tick is a live read away.
                        self.last_live = Some(now);
                    }
                }
            }
        }
    }

    /// Read the config file if it changed, and use it if it checks out. True when its error (see
    /// `ConfigStatus`) changed.
    fn poll_config(&mut self, now: Instant) -> bool {
        self.last_config = Some(now);
        let Some(read) = self.watch.as_mut().and_then(ConfigWatch::poll) else {
            return false;
        };
        let key = (ENGINE, "config");
        let before = self.errors.get(&key).cloned();
        match read {
            Ok(config) => {
                self.clear(key);
                self.config_status.set_good(&config);
                if self.config != config {
                    self.say("[engine] config file reloaded");
                    self.set_config(config);
                }
            }
            // The previous config stays.
            Err(e) => self.fail_text(key, e, false, true),
        }
        let after = self.errors.get(&key).cloned();
        let changed = before != after;
        if changed {
            self.config_status.set(after);
        }
        changed
    }

    /// Read the shared project-classes file if it changed: its rules apply at once (through the
    /// handle, which the api reads too); with problems the rules in force stay. True when its
    /// error changed.
    fn poll_classes(&mut self, now: Instant) -> bool {
        self.last_classes = Some(now);
        let Some(read) = self.classes_watch.as_mut().and_then(ClassesWatch::poll) else {
            return false;
        };
        let key = (ENGINE, CLASSES);
        let before = self.errors.get(&key).cloned();
        match &read {
            Ok(rules) => {
                self.clear(key);
                if self.shared.as_deref() != rules.as_ref() {
                    self.say("[engine] project classes reloaded");
                }
            }
            Err(e) => self.fail_text(key, e.clone(), false, true),
        }
        self.shared_handle.read(read);
        before != self.errors.get(&key).cloned()
    }

    /// Take the shared file's newest rules from the handle, if they changed.
    fn take_shared(&mut self) {
        let (version, rules) = self.shared_handle.get();
        if version != self.shared_seen {
            self.shared_seen = version;
            if rules != self.shared {
                self.shared = rules;
                self.reclassify_due = true;
            }
        }
    }

    /// The rules rows are classified with.
    fn rules(&self) -> Rules<'_> {
        Rules {
            config: &self.config,
            shared: self.shared.as_deref(),
            flips: &self.flips,
        }
    }

    /// Read the stored flips again if their first read failed (`Flips::load`).
    fn retry_flips(&mut self) {
        let key = (ENGINE, "class flips");
        match self.flips_handle.retry() {
            None => {}
            Some(Ok(())) => self.clear(key),
            Some(Err(e)) => self.fail_text(key, format!("{e}; none applied yet"), false, true),
        }
    }

    /// Take the newest flips from the handle, if they changed.
    fn take_flips(&mut self) {
        let (version, flips) = self.flips_handle.get();
        if version != self.flips_seen {
            self.flips_seen = version;
            if flips != self.flips {
                self.flips = flips;
                self.reclassify_due = true;
            }
        }
    }

    /// Set every row's class, tooling mark and PR verdict again if the config, the shared file or
    /// the flips changed. True when one changed.
    fn reclassify(&mut self) -> bool {
        self.take_flips();
        self.take_shared();
        if !std::mem::take(&mut self.reclassify_due) {
            return false;
        }
        let rules = Rules {
            config: &self.config,
            shared: self.shared.as_deref(),
            flips: &self.flips,
        };
        let mut changed = false;
        for slot in &mut self.slots {
            for row in slot.index.values_mut() {
                if rules.differs(&row.session) {
                    rules.apply(&mut Arc::make_mut(row).session);
                    changed = true;
                }
            }
            for (live, _) in &mut slot.live {
                changed |= rules.apply(&mut live.session);
            }
        }
        self.base_dirty |= changed;
        changed
    }

    /// Build the providers again from the config and run their first scan (a full one) the way
    /// every scan runs: on the index thread, in one job that also builds them (a provider's
    /// constructor may stat paths the new config names). Until it is merged the old providers
    /// keep answering the live reads and their rows stay; the merge (`apply_rebuild`) swaps the
    /// new ones in and applies their results. `Some(changed)` when the job ran here instead
    /// (inline, or no index thread).
    fn rebuild_providers(&mut self, now: Instant) -> Option<bool> {
        self.providers_due = false;
        let make = Arc::clone(&self.make_providers);
        let cfg = self.config.clone();
        let ids = std::mem::take(&mut self.rebuild_ids);
        self.rebuilding.clone_from(&ids);
        let job: IndexJob = Box::new(move || {
            let built = make(&cfg, &ids)
                .into_iter()
                .filter(|p| ids.contains(&p.provider()))
                .map(|mut provider| {
                    let scan = caught(|| provider.index_job(Scan::Changed)())
                        .map_err(|p| panic_message(&*p));
                    (provider, scan)
                })
                .collect();
            Box::new((ids, built, cfg) as Rebuilt)
        });
        self.say("[engine] providers rebuilt for the new config; indexing again");
        let jobs = vec![(REBUILD, job)];
        if self.inline_index {
            return Some(self.apply_results(run_jobs(jobs), Scan::Changed, now));
        }
        self.send_jobs(jobs, Scan::Changed, now)
    }

    /// Merge a rebuild job: each new provider takes its slot (with the old one's live state,
    /// `adopt_live_since`), or a new slot in registry order, and applies its first scan; the slot
    /// of an id the job built nothing for (a provider turned off) goes, with its rows (the
    /// store keeps them). A job that panicked (making the providers) leaves the old ones in
    /// place and is tried again after a pause.
    fn apply_rebuild(&mut self, result: Result<IndexResult, String>, now: Instant) -> bool {
        let (ids, built, cfg) = match result.map(|r| r.downcast::<Rebuilt>()) {
            Ok(Ok(rebuilt)) => *rebuilt,
            Ok(Err(_)) => return self.rebuild_failed("not a rebuild's result".into(), now),
            Err(panic) => return self.rebuild_failed(panic, now),
        };
        // The shadow takes the config the Rust provider was built with, once it is (the plugin
        // shares its id, so its settings are among the provider's inputs), before the new
        // provider's first scan reaches it: both sides then read with the same config. A rebuild
        // that failed leaves both on the old one.
        for t in self.shadows.iter().filter(|t| ids.contains(&t.id())) {
            t.config(&cfg);
        }
        self.rebuild_backoff = None;
        self.rebuilding.clear();
        self.clear((ENGINE, "providers"));
        let mut changed = false;
        for id in &ids {
            if built.iter().any(|(p, _)| p.provider() == *id) {
                continue;
            }
            if let Some(i) = self.slots.iter().position(|s| s.kind == *id) {
                let gone = self.slots.remove(i);
                let (kind, name) = (gone.kind, gone.name);
                changed |= !gone.index.is_empty() || !gone.live.is_empty();
                // Its watch is stopped (on a thread of its own) and its entry forgotten: a late
                // event of it finds no entry and marks nothing.
                drop(gone);
                self.changes.forget(kind);
                self.errors.retain(|k, _| k.0 != name);
                self.panics.retain(|k, _| k.0 != name);
                self.say(&format!("[engine] {name}: off; its rows are hidden"));
            }
        }
        for (mut provider, scan) in built {
            let kind = provider.provider();
            let i = match self.slots.iter().position(|s| s.kind == kind) {
                Some(i) => i,
                None => {
                    let i = self.slots.partition_point(|s| s.kind < kind);
                    self.slots.insert(i, Slot::new(provider));
                    changed |= self.apply_one(i, scan, Scan::Changed, now);
                    continue;
                }
            };
            let slot = &mut self.slots[i];
            let since = guarded(|| Ok(slot.provider.live_since())).unwrap_or_default();
            let read = guarded(|| Ok(slot.provider.plugin_read())).unwrap_or_default();
            let _ = guarded(|| {
                provider.adopt_live_since(since);
                provider.adopt_plugin_read(read);
                Ok(())
            });
            slot.provider = provider;
            slot.backoff = None;
            // The new provider's roots may differ (a path setting changed): asked for again.
            slot.watch = watching::SlotWatch::default();
            // Not full until the new provider's own scan merges (the rows are the old one's).
            slot.read_full = false;
            changed |= self.apply_one(i, scan, Scan::Changed, now);
        }
        // The replaced providers are gone: see `with_providers`.
        crate::plugins::paired::settle();
        let fast = self.slots.iter().any(|s| s.provider.live_needs_procs());
        self.procs_every = if fast { PROCS_POLL_FAST } else { PROCS_POLL };
        changed
    }

    /// A rebuild that panicked: the old providers stay, and it is due again after a pause.
    fn rebuild_failed(&mut self, panic: String, now: Instant) -> bool {
        let pause = self
            .rebuild_backoff
            .map_or(INDEX_BACKOFF_MIN, |(_, p)| (p * 2).min(INDEX_BACKOFF_MAX));
        self.rebuild_backoff = Some((now + pause, pause));
        self.providers_due = true;
        let ids = std::mem::take(&mut self.rebuilding);
        self.rebuild_ids.extend(ids);
        self.say(&format!(
            "[engine] providers: {panic}; trying again in {} s",
            pause.as_secs()
        ));
        self.fail(
            (ENGINE, "providers"),
            &ProviderError::Panicked(panic),
            false,
        );
        false
    }

    /// Give up on the running scan and its thread (the next scan starts a new one). The thread
    /// ends once the scan does: its results have nowhere to go.
    fn abandon_scan(&mut self, now: Instant) {
        let Some(p) = self.pending.take() else {
            return;
        };
        // Its jobs end dropped: the thread ends once the scan does and its results are read.
        self.stuck = self.worker.take().map(|w| w.results);
        // A rebuild given up is due again, with the newer config's.
        let ids = std::mem::take(&mut self.rebuilding);
        self.rebuild_ids.extend(ids);
        // The scan took the providers' scan state with it: the next one reads everything, and
        // a session deleted meanwhile is dropped by that full scan.
        self.full_due = true;
        self.changes_lost();
        let secs = now.saturating_duration_since(p.started).as_secs();
        self.say(&format!(
            "[engine] index: abandoned a scan running for {secs} s, for the new config's providers"
        ));
        self.clear((ENGINE, "index"));
    }

    /// Whether the abandoned scan (`abandon_scan`) still runs: reported while it does.
    fn poll_stuck(&mut self) {
        let Some(results) = &self.stuck else {
            return;
        };
        let key = (ENGINE, "abandoned scan");
        if let Err(TryRecvError::Empty) = results.try_recv() {
            let text = "still running; a later stuck scan is waited for, not given up".to_owned();
            self.fail_text(key, text, false, true);
        } else {
            self.stuck = None;
            self.clear(key);
        }
    }

    fn say(&self, line: &str) {
        if let Some(log) = &self.log {
            log(line);
        }
    }

    /// Record a failing read. Logged when it starts or its text changes; a panic (when `log`)
    /// at its 1st, 2nd, 4th, 8th, ... time.
    fn fail(&mut self, key: ErrorKey, e: &ProviderError, log: bool) {
        let panicked = matches!(e, ProviderError::Panicked(_));
        self.fail_text(key, e.to_string(), panicked, log);
    }

    fn fail_text(&mut self, key: ErrorKey, text: String, panicked: bool, log: bool) {
        let say = if panicked {
            let n = self.panics.entry(key).or_default();
            *n += 1;
            log.then(|| format!("{} {}: {text} (panic {n})", key.0, key.1))
                .filter(|_| n.is_power_of_two())
        } else {
            (log && self.errors.get(&key) != Some(&text))
                .then(|| format!("{} {}: {text}", key.0, key.1))
        };
        if let Some(line) = say {
            self.say(&format!("[engine] {line}"));
        }
        self.errors.insert(key, text);
    }

    /// A read that succeeded: its error, if any, is cleared (and logged as cleared).
    fn clear(&mut self, key: ErrorKey) {
        self.panics.remove(&key);
        if self.errors.remove(&key).is_some() {
            self.say(&format!("[engine] {} {}: ok again", key.0, key.1));
        }
    }

    /// Re-read the process table. True when it changed. A failed (or panicking) read keeps the
    /// previous table.
    fn read_procs(&mut self, now: Instant) -> bool {
        self.last_procs = Some(now);
        let platform = self.platform.as_ref();
        let key = (ENGINE, "process table");
        let names = &self.proc_names;
        match guarded(|| Ok(platform.process_table_for(names))) {
            Ok(Some(t)) if t != self.procs => {
                self.clear(key);
                self.procs = t;
                true
            }
            Ok(_) => {
                self.clear(key);
                false
            }
            Err(e) => {
                self.fail(key, &e, true);
                false
            }
        }
    }

    /// The jobs of every provider whose scans aren't paused and whose index is due (`all`:
    /// every one). A watched reader indexed for a change is told which roots changed
    /// (`index_changed`); any other index, `None`.
    fn jobs(&mut self, scan: Scan, now: Instant, all: bool) -> Jobs {
        let mut jobs = Vec::new();
        for i in 0..self.slots.len() {
            let slot = &self.slots[i];
            if slot.backoff.is_some_and(|(until, _)| now < until) {
                continue;
            }
            let next = self.next_index(slot);
            if !all && next.is_some_and(|t| t > now) {
                continue;
            }
            // A watched reader's index for a change says what changed; its fallback index
            // (and every other) reads everything. The changes are taken now: one coming in
            // during the scan marks the reader again.
            let watched = slot.watch.state.on();
            let for_change = watched && self.changes.dirty(slot.kind);
            let fallback_due = slot.last_full.is_none_or(|t| now >= t + self.fallback());
            let taken = if watched {
                self.changes.take(slot.kind)
            } else {
                None
            };
            let changed = if for_change && !all && !fallback_due {
                taken
            } else {
                None
            };
            let slot = &mut self.slots[i];
            slot.last_index = Some(now);
            if changed.is_none() {
                slot.last_full = Some(now);
            }
            let provider = &mut slot.provider;
            if let Err(p) = caught(|| provider.index_changed(changed)) {
                self.index_failed(i, ProviderError::Panicked(panic_message(&*p)), now);
                continue;
            }
            let provider = &mut self.slots[i].provider;
            match caught(|| provider.index_job(scan)) {
                Ok(job) => jobs.push((i, job)),
                Err(p) => self.index_failed(i, ProviderError::Panicked(panic_message(&*p)), now),
            }
        }
        jobs
    }

    /// Hand a scan to the index thread, starting one if there is none (a thread that stopped is
    /// replaced). `Some(changed)` when it ran here instead: only when no thread can be started,
    /// and reported. Such a scan has no timeout (nothing could watch it), but without threads
    /// there are no rows at all otherwise; each later scan tries the thread again.
    fn start_index(&mut self, scan: Scan, now: Instant) -> Option<bool> {
        let jobs = self.jobs(scan, now, true);
        self.send_jobs(jobs, scan, now)
    }

    /// `start_index` for jobs already made.
    fn send_jobs(&mut self, mut jobs: Jobs, scan: Scan, now: Instant) -> Option<bool> {
        if jobs.is_empty() {
            return Some(false);
        }
        let key = (ENGINE, "index thread");
        let rebuild = jobs.iter().any(|(i, _)| *i == REBUILD);
        // A thread that took no jobs (it stopped) is replaced once.
        for _ in 0..2 {
            if self.worker.is_none() {
                match (self.spawn)(self.reindex.clone()) {
                    Ok(w) => self.worker = Some(w),
                    Err(e) => {
                        let text = format!("can't start, scanning in place: {e}");
                        self.fail_text(key, text, false, true);
                        return Some(self.apply_results(run_jobs(jobs), scan, now));
                    }
                }
            }
            let sent = match &self.worker {
                Some(w) => w.jobs.send(jobs).map_err(|mpsc::SendError(jobs)| jobs),
                None => Err(jobs),
            };
            match sent {
                Ok(()) => {
                    self.clear(key);
                    self.pending = Some(Pending {
                        started: now,
                        late: false,
                        scan,
                        rebuild,
                    });
                    return None;
                }
                Err(back) => {
                    jobs = back;
                    self.worker = None;
                }
            }
        }
        let text = "stopped as soon as started; scanning in place".to_owned();
        self.fail_text(key, text, false, true);
        Some(self.apply_results(run_jobs(jobs), scan, now))
    }

    /// Merge the running scan if it finished. `Some(changed)` when it did.
    fn poll_index(&mut self, now: Instant) -> Option<bool> {
        let pending = self.pending.as_mut()?;
        let polled = match &self.worker {
            Some(w) => w.results.try_recv(),
            None => Err(TryRecvError::Disconnected),
        };
        match polled {
            Ok(results) => {
                let scan = pending.scan;
                self.pending = None;
                Some(self.apply_results(results, scan, now))
            }
            Err(TryRecvError::Empty) => {
                if !pending.late
                    && now.saturating_duration_since(pending.started) >= self.index_timeout
                {
                    pending.late = true;
                    let text = self.late_text();
                    self.fail_text((ENGINE, "index"), text, false, true);
                }
                None
            }
            Err(TryRecvError::Disconnected) => {
                self.thread_lost(now);
                None
            }
        }
    }

    fn thread_lost(&mut self, now: Instant) {
        // A rebuild is lost with it: build the providers again at the next tick.
        if self.pending.take().is_some_and(|p| p.rebuild) {
            // Its ids are due again, after a pause as a failed rebuild's are.
            let pause = self
                .rebuild_backoff
                .map_or(INDEX_BACKOFF_MIN, |(_, p)| (p * 2).min(INDEX_BACKOFF_MAX));
            self.rebuild_backoff = Some((now + pause, pause));
            self.providers_due = true;
            let ids = std::mem::take(&mut self.rebuilding);
            self.rebuild_ids.extend(ids);
        }
        self.worker = None;
        self.changes_lost();
        // The lost scan's readers wait their cadence from when it started, as after a merge.
        for slot in &mut self.slots {
            slot.last_index.get_or_insert(now);
        }
        self.fail_text((ENGINE, "index thread"), "stopped".into(), false, true);
    }

    fn late_text(&self) -> String {
        format!(
            "scan still running after {:?}; not waiting for it",
            self.index_timeout
        )
    }

    /// An index scan on this thread. True when any row was added, changed or removed.
    fn index_inline(&mut self, scan: Scan, now: Instant) -> bool {
        let jobs = self.jobs(scan, now, true);
        self.apply_results(run_jobs(jobs), scan, now)
    }

    /// An index scan (after the running one), waiting up to the index timeout. Ok(true) when any
    /// row changed.
    fn index_wait(&mut self, scan: Scan, now: Instant) -> Result<bool, String> {
        if self.inline_index {
            return Ok(self.index_inline(scan, now));
        }
        let deadline = Instant::now() + self.index_timeout;
        let mut dirty = self.wait_index(deadline, now)?;
        if let Some(d) = self.start_index(scan, now) {
            return Ok(dirty | d);
        }
        dirty |= self.wait_index(deadline, now)?;
        Ok(dirty)
    }

    /// Wait for the running scan, if any, until `deadline`, and merge it.
    fn wait_index(&mut self, deadline: Instant, now: Instant) -> Result<bool, String> {
        if self.pending.is_none() {
            return Ok(false);
        }
        let got = match &self.worker {
            Some(w) => w
                .results
                .recv_timeout(deadline.saturating_duration_since(Instant::now())),
            None => Err(RecvTimeoutError::Disconnected),
        };
        match got {
            Ok(results) => {
                let scan = self.pending.take().map_or(Scan::Changed, |p| p.scan);
                Ok(self.apply_results(results, scan, now))
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(p) = &mut self.pending {
                    p.late = true;
                }
                let text = self.late_text();
                self.fail_text((ENGINE, "index"), text.clone(), false, true);
                Err(format!("index {text}"))
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.thread_lost(now);
                Err("index thread stopped".into())
            }
        }
    }

    /// An index read failed: recorded, and a panic pauses that provider's scans.
    fn index_failed(&mut self, i: usize, e: ProviderError, now: Instant) {
        let key = (self.slots[i].name, "index");
        // The changes its job took aren't read: the next index (after a pause, if any) reads all.
        self.changes.all(self.slots[i].kind);
        if let ProviderError::Panicked(_) = e {
            let slot = &mut self.slots[i];
            let pause = slot
                .backoff
                .map_or(INDEX_BACKOFF_MIN, |(_, p)| (p * 2).min(INDEX_BACKOFF_MAX));
            slot.backoff = Some((now + pause, pause));
            self.say(&format!(
                "[engine] {} index: {e}; next scan in {} s",
                key.0,
                pause.as_secs()
            ));
            self.fail(key, &e, false);
        } else {
            self.fail(key, &e, true);
        }
    }

    /// Merge one scan's results. True when any row was added, changed or removed.
    fn apply_results(&mut self, results: JobResults, scan: Scan, now: Instant) -> bool {
        self.clear((ENGINE, "index"));
        let mut changed = false;
        for (i, result) in results {
            changed |= if i == REBUILD {
                self.apply_rebuild(result, now)
            } else {
                self.apply_one(i, result, scan, now)
            };
        }
        self.base_dirty |= changed;
        changed
    }

    /// Merge slot `i`'s result of a `scan`. True when any of its rows changed.
    fn apply_one(
        &mut self,
        i: usize,
        result: Result<IndexResult, String>,
        scan: Scan,
        now: Instant,
    ) -> bool {
        // An unwatched reader's cadence runs from the merge, as the one index timer's did; a
        // watched one's from when its job was made, so a change during the scan waits no longer.
        if !self.slots[i].watch.state.on() {
            self.slots[i].last_index = Some(now);
        }
        self.slots[i].last_merge = Some(now);
        let delta = match result {
            Ok(r) => {
                let provider = &mut self.slots[i].provider;
                guarded(|| provider.apply_index(r))
            }
            Err(panic) => Err(ProviderError::Panicked(panic)),
        };
        match delta {
            Ok(d) => {
                let id = self.slots[i].provider.provider();
                // The rollback's shadow compares a Rust reader's rows only.
                if let Some(t) = self
                    .shadows
                    .iter()
                    .find(|t| t.id() == id && !self.slots[i].provider.reads_through_plugin())
                {
                    let provider = &self.slots[i].provider;
                    t.index(&d, &|s| crate::plugins::shadow_run::RustCalls {
                        resume: caught(|| provider.resume_cmd(s)).ok().flatten(),
                        prose: caught(|| provider.prose_source(s)).ok().flatten(),
                    });
                }
                self.slots[i].backoff = None;
                self.clear((self.slots[i].name, "index"));
                self.index_faults(i);
                self.covered_fault(i);
                let changed = self.merge_index(i, d);
                self.slots[i].read_full |= scan != Scan::Live;
                changed
            }
            Err(e) => {
                self.index_failed(i, e, now);
                false
            }
        }
    }

    /// Report the files a provider's scans skip after a panic (`index_faults`), logged when
    /// the list changes.
    fn index_faults(&mut self, i: usize) {
        let provider = &self.slots[i].provider;
        let key = (self.slots[i].name, "index files");
        match guarded(|| Ok(provider.index_faults())) {
            Ok(faults) if faults.is_empty() => self.clear(key),
            Ok(faults) => {
                let text = format!("skipped until changed: {}", faults.join("; "));
                self.fail_text(key, text, false, true);
            }
            Err(e) => self.fail(key, &e, true),
        }
    }

    /// Report the failure a provider covers for with another reader's rows (`covered_fault`),
    /// logged when it changes.
    fn covered_fault(&mut self, i: usize) {
        let provider = &self.slots[i].provider;
        let key = (self.slots[i].name, "plugin");
        match guarded(|| Ok(provider.covered_fault())) {
            Ok(None) => self.clear(key),
            Ok(Some(text)) => self.fail_text(key, text, false, true),
            Err(e) => self.fail(key, &e, true),
        }
    }

    /// The index rows' tags again when a plugin's tags arrived or a `capabilities_from_plugin`
    /// switch changed since they were made: an index row is otherwise retagged only when its
    /// session next changes. The Rust tags first, then the serving plugins' over them, so a
    /// switch turned off gives the Rust tags back. Only slots switched on, or switched off since
    /// the last pass. True when a row's tags changed.
    fn retag_index(&mut self) -> bool {
        use crate::plugins::serve;
        let seen = (
            serve::tags_generation(),
            self.slots
                .iter()
                .map(|s| serve::switched_on(&self.config, s.kind))
                .collect::<Vec<_>>(),
        );
        if self.tags_seen.as_ref() == Some(&seen) {
            return false;
        }
        let was = self.tags_seen.replace(seen.clone()).map(|(_, on)| on);
        let mut sessions: Vec<(usize, Session)> = Vec::new();
        for (i, slot) in self.slots.iter().enumerate() {
            let was_on = was
                .as_ref()
                .is_some_and(|w| w.get(i).copied().unwrap_or(true));
            if !seen.1[i] && !was_on && was.is_some() {
                continue;
            }
            for row in slot.index.values() {
                let mut s = row.session.clone();
                registry::rust_tags(&mut s);
                sessions.push((i, s));
            }
        }
        serve::retag(&self.config, sessions.iter_mut().map(|(_, s)| s));
        let mut changed = false;
        for (i, s) in sessions {
            let Some(row) = self.slots[i].index.get_mut(&s.id) else {
                continue;
            };
            if row.session.instance_tag != s.instance_tag
                || row.session.account_tag != s.account_tag
            {
                let r = Arc::make_mut(row);
                r.session.instance_tag = s.instance_tag;
                r.session.account_tag = s.account_tag;
                self.base_dirty = true;
                changed = true;
            }
        }
        changed
    }

    fn merge_index(&mut self, i: usize, delta: providers::IndexDelta) -> bool {
        let mut changed = false;
        let mut sessions = delta.sessions;
        let rules = self.rules();
        for s in &mut sessions {
            s.machine.clone_from(&self.machine);
            registry::finish(s);
            rules.apply(s);
        }
        crate::plugins::serve::retag(&self.config, sessions.iter_mut());
        let resolved = self.owners_of(i, &sessions.iter().collect::<Vec<_>>());
        let slot = &mut self.slots[i];
        // Unresolved (`owners` panicked): the owner the row had, if any.
        let owners: Vec<Option<SessionOwner>> = match resolved {
            Some(owners) => owners,
            None => sessions
                .iter()
                .map(|s| slot.index.get(&s.id).and_then(|r| r.owner.clone()))
                .collect(),
        };
        let provider = &slot.provider;
        let records: Vec<Option<PathBuf>> = sessions
            .iter()
            .map(|s| caught(|| provider.record(s)).ok().flatten())
            .collect();
        let resumes: Vec<Option<ResumeCmd>> = sessions
            .iter()
            .map(|s| caught(|| provider.resume_cmd(s)).ok().flatten())
            .collect();
        let proses: Vec<Option<ProseSource>> = sessions
            .iter()
            .map(|s| caught(|| provider.prose_source(s)).ok().flatten())
            .collect();
        if delta.full {
            changed |= !slot.index.is_empty();
            slot.index.clear();
        }
        let extras = records.into_iter().zip(resumes).zip(proses);
        for ((session, owner), ((record, resume), prose)) in
            sessions.into_iter().zip(owners).zip(extras)
        {
            let row = Row {
                session,
                status: None,
                owner,
                record,
                resume,
                prose,
            };
            if slot
                .index
                .get(&row.session.id)
                .is_none_or(|old| **old != row)
            {
                changed = true;
                slot.index.insert(row.session.id.clone(), Arc::new(row));
            }
        }
        for id in &delta.removed {
            changed |= slot.index.remove(id).is_some();
        }
        changed
    }

    /// Every provider's live sessions, with the process table read first when it is due by time
    /// and again after the reads if the live id set changed. True when a live row or an owner
    /// changed.
    fn read_live(&mut self, now: Instant, procs_check: bool) -> bool {
        self.last_live = Some(now);
        let retagged = self.retag_index();
        let mut procs_changed = false;
        let timed = procs_check && due(self.last_procs, self.procs_every, now);
        if timed {
            procs_changed |= self.read_procs(now);
        }
        let mut changed = false;
        for i in 0..self.slots.len() {
            let slot = &mut self.slots[i];
            let (provider, platform, procs) =
                (&mut slot.provider, self.platform.as_ref(), &self.procs);
            let key = (slot.name, "live");
            match guarded(|| provider.live(platform, procs)) {
                Ok(mut rows) => {
                    let id = slot.provider.provider();
                    if let Some(t) = self
                        .shadows
                        .iter()
                        .find(|t| t.id() == id && !slot.provider.reads_through_plugin())
                    {
                        t.live(&rows, &self.procs);
                    }
                    slot.live_ok = Some(now);
                    self.clear(key);
                    self.covered_fault(i);
                    for l in &mut rows {
                        l.session.machine.clone_from(&self.machine);
                        registry::finish(&mut l.session);
                        Rules {
                            config: &self.config,
                            shared: self.shared.as_deref(),
                            flips: &self.flips,
                        }
                        .apply(&mut l.session);
                    }
                    crate::plugins::serve::retag(
                        &self.config,
                        rows.iter_mut().map(|l| &mut l.session),
                    );
                    changed |= self.set_live(i, rows);
                }
                Err(e) => {
                    self.fail(key, &e, true);
                    let slot = &mut self.slots[i];
                    // Kept through a short outage, then dropped: they can't pass for current.
                    let expired = slot
                        .live_ok
                        .is_none_or(|t| now.saturating_duration_since(t) >= LIVE_GRACE);
                    if expired && !slot.live.is_empty() {
                        slot.live.clear();
                        changed = true;
                    }
                }
            }
        }
        let ids: BTreeSet<(ProviderId, String)> = self
            .slots
            .iter()
            .flat_map(|s| {
                let p = s.provider.provider();
                s.live.iter().map(move |(l, _)| (p, l.session.id.clone()))
            })
            .collect();
        let ids_changed = ids != self.live_ids;
        self.live_ids = ids;
        if procs_check && ids_changed && !timed {
            procs_changed |= self.read_procs(now);
        }
        if procs_changed {
            changed |= self.resolve_owners();
        }
        changed | retagged
    }

    /// A provider's new live rows. Owners are resolved only for rows that are new or whose
    /// pid, instance or record changed; the others keep theirs (as do all of them, by id, when
    /// `owners` panics). True when anything changed.
    fn set_live(&mut self, i: usize, rows: Vec<LiveSession>) -> bool {
        let old = &self.slots[i].live;
        if old.len() == rows.len() && old.iter().zip(&rows).all(|((o, _), n)| o == n) {
            return false;
        }
        let kept: Vec<Option<Option<SessionOwner>>> = rows
            .iter()
            .map(|n| {
                old.iter()
                    .find(|(o, _)| owner_key(&o.session) == owner_key(&n.session))
                    .map(|(_, owner)| owner.clone())
            })
            .collect();
        let need: Vec<&Session> = rows
            .iter()
            .zip(&kept)
            .filter(|(_, k)| k.is_none())
            .map(|(l, _)| &l.session)
            .collect();
        let mut fresh = self.owners_of(i, &need).map(Vec::into_iter);
        let old = &self.slots[i].live;
        let owners: Vec<Option<SessionOwner>> = rows
            .iter()
            .zip(kept)
            .map(|(n, k)| {
                k.unwrap_or_else(|| match &mut fresh {
                    Some(fresh) => fresh.next().flatten(),
                    None => old
                        .iter()
                        .find(|(o, _)| o.session.id == n.session.id)
                        .and_then(|(_, owner)| owner.clone()),
                })
            })
            .collect();
        self.slots[i].live = rows.into_iter().zip(owners).collect();
        true
    }

    /// The owners of `sessions` of slot `i`, one per session, against the current process table.
    /// `None` when the provider panicked: the caller keeps the owners it had.
    fn owners_of(&mut self, i: usize, sessions: &[&Session]) -> Option<Vec<Option<SessionOwner>>> {
        let key = (self.slots[i].name, "owners");
        match owners_of(&self.slots[i], &self.procs, sessions) {
            Ok(out) => {
                if !sessions.is_empty() {
                    self.clear(key);
                }
                Some(out)
            }
            Err(e) => {
                self.fail(key, &e, true);
                None
            }
        }
    }

    /// Every owner again, against the current process table. True when one changed. A provider
    /// whose `owners` panics keeps the owners its rows had.
    fn resolve_owners(&mut self) -> bool {
        let mut changed = false;
        let mut failed = Vec::new();
        let mut ok = Vec::new();
        for slot in &mut self.slots {
            let index = {
                let s: Vec<&Session> = slot.index.values().map(|r| &r.session).collect();
                owners_of(slot, &self.procs, &s)
            };
            let live = {
                let s: Vec<&Session> = slot.live.iter().map(|(l, _)| &l.session).collect();
                owners_of(slot, &self.procs, &s)
            };
            let key = (slot.name, "owners");
            let (index, live) = match (index, live) {
                (Err(e), live) => {
                    failed.push((key, e));
                    (None, live.ok())
                }
                (index, Err(e)) => {
                    failed.push((key, e));
                    (index.ok(), None)
                }
                (Ok(index), Ok(live)) => {
                    if !slot.index.is_empty() || !slot.live.is_empty() {
                        ok.push(key);
                    }
                    (Some(index), Some(live))
                }
            };
            // `values_mut` visits the rows in the order `values` did: nothing changed between.
            if let Some(index) = index {
                for (row, new) in slot.index.values_mut().zip(index) {
                    if row.owner != new {
                        Arc::make_mut(row).owner = new;
                        changed = true;
                        self.base_dirty = true;
                    }
                }
            }
            if let Some(live) = live {
                for ((_, old), new) in slot.live.iter_mut().zip(live) {
                    if *old != new {
                        *old = new;
                        changed = true;
                    }
                }
            }
        }
        for key in ok {
            self.clear(key);
        }
        for (key, e) in failed {
            self.fail(key, &e, true);
        }
        changed
    }

    /// Build the rows from what the slots hold. True (and published) when they differ from the
    /// current snapshot's. The sorted index rows are kept between calls, so a live change costs
    /// pointer copies and a sort of them, not a copy of every row.
    fn rebuild(&mut self) -> bool {
        if self.base_dirty {
            let mut base: Vec<Arc<Row>> = self
                .slots
                .iter()
                .flat_map(|s| s.index.values().cloned())
                .collect();
            sort_rows(&mut base);
            self.base = base;
            self.base_dirty = false;
        }
        // A live row's record is its index row's, by id (ccsession archives the index row).
        let live: Vec<Row> = self
            .slots
            .iter()
            .flat_map(|s| s.live.iter().map(move |l| (s, l)))
            .map(|(s, (l, owner))| Row {
                session: l.session.clone(),
                status: Some(l.status),
                owner: owner.clone(),
                record: caught(|| s.provider.live_keeps_record(&l.session))
                    .unwrap_or(true)
                    .then(|| s.index.get(&l.session.id).and_then(|r| r.record.clone()))
                    .flatten(),
                resume: caught(|| s.provider.resume_cmd(&l.session)).ok().flatten(),
                prose: caught(|| s.provider.prose_source(&l.session))
                    .ok()
                    .flatten(),
            })
            .collect();
        // ccsessiond's view: the live read replaces the row with its id.
        let by_id: HashMap<(ProviderId, &str), &Row> = live
            .iter()
            .map(|r| ((r.session.provider, r.session.id.as_str()), r))
            .collect();
        let mut laid = false;
        let mut sessions: Vec<Arc<Row>> = self
            .base
            .iter()
            .map(
                |r| match by_id.get(&(r.session.provider, r.session.id.as_str())) {
                    Some(l) => {
                        laid = true;
                        Arc::new((*l).clone())
                    }
                    None => Arc::clone(r),
                },
            )
            .collect();
        if laid {
            sort_rows(&mut sessions);
        }
        let old = &self.snapshot;
        let changed = !(live == old.live && same_list(&sessions, &old.sessions));
        if changed {
            self.snapshot = Arc::new(Snapshot {
                at: old.at,
                live,
                sessions: Arc::new(sessions),
            });
        }
        // The snapshot (new, or equal to the new rows) holds every merged scan now.
        let full = self.read_full();
        if full != self.full_now {
            self.full.set(full.clone());
            self.full_now = full;
        }
        changed
    }

    /// Mark the snapshot current as of now (a live read just happened).
    fn stamp(&mut self) {
        let at = now_ms();
        if self.snapshot.at != at {
            self.snapshot = Arc::new(Snapshot {
                at,
                live: self.snapshot.live.clone(),
                sessions: Arc::clone(&self.snapshot.sessions),
            });
        }
    }
}

/// The config the providers are built with: `provider_paths` left out, so resume commands name
/// the bare program and the opener looks its path up in the config file at each open (a hand edit
/// counts at once, without building the providers again).
fn for_providers(cfg: &Config) -> Config {
    let mut c = cfg.clone();
    c.provider_paths.clear();
    c
}

/// The providers of `ids` that are on in `cfg`, built (the engine's `ProviderFactory`).
fn build_providers(cfg: &Config, ids: &BTreeSet<ProviderId>) -> Vec<Box<dyn SessionProvider>> {
    let c = for_providers(cfg);
    registry::enabled_manifests(&c)
        .filter(|m| ids.contains(&m.id))
        .map(|m| crate::plugins::paired::build(m, &c))
        .collect()
}

/// The process names to read the table for under `cfg`: the enabled providers' and the host's.
fn proc_names(cfg: &Config) -> Vec<&'static str> {
    let mut names = registry::processes(cfg);
    names.extend(crate::platform::HOST_NAMES);
    names
}

/// The part of the config every provider reads: a change there builds them all again. The rest
/// (classification, the plugins' own entries, summaries, tags) is blanked here.
fn shared_inputs(cfg: &Config) -> Config {
    let mut c = cfg.clone();
    c.work_repos.clear();
    c.account_class.clear();
    c.default_class = Class::Personal;
    c.summary_provider = None;
    // In effect: the default follows the enabled providers.
    c.worktree_dirs = Some(cfg.worktree_dirs());
    // Per plugin (`plugin_inputs`); what the resolved fields come from.
    c.plugins.clear();
    c.claude_dir = PathBuf::new();
    c.agy_dir = PathBuf::new();
    c.claude_data_dirs = None;
    c.claude_data_root = PathBuf::new();
    c.opencode_dir = PathBuf::new();
    c.provider_paths.clear();
    c.summary_templates.clear();
    c.tags.clear();
    c.max_input_chars = 0;
    // The engine's own cadence, not a provider input.
    c.index_fallback_secs = 0;
    c
}

/// What one provider reads of its own plugin entry (plugin design §8): whether it is on, and its
/// settings. Its `program_path` and `summary_template` restart nothing.
fn plugin_inputs(cfg: &Config, id: ProviderId) -> PluginInputs {
    let settings = cfg
        .plugin(id)
        .map(|p| p.settings.clone())
        .unwrap_or_default();
    // Which side reads a first-party agent, and whether the other runs beside it (P6 swap): a
    // change builds its provider again.
    let side = (
        crate::plugins::trust::rust_reads(cfg, id),
        crate::plugins::trust::shadow_on(cfg, id),
    );
    (registry::enabled(cfg, id), settings, side)
}

/// What one provider is built from beyond the shared inputs (`plugin_inputs`).
type PluginInputs = (
    bool,
    serde_json::Map<String, serde_json::Value>,
    (bool, bool),
);

/// The providers to build again for a config change from `old` to `new`: every one when a shared
/// key changed, else those whose own entry did (turned on or off included). `running` are the
/// engine's providers now.
fn changed_providers(
    old: &Config,
    new: &Config,
    running: impl Iterator<Item = ProviderId>,
) -> BTreeSet<ProviderId> {
    let mut ids: BTreeSet<ProviderId> = running.collect();
    ids.extend(registry::manifests().iter().map(|m| m.id));
    if shared_inputs(old) != shared_inputs(new) {
        return ids;
    }
    ids.retain(|&id| plugin_inputs(old, id) != plugin_inputs(new, id));
    ids
}

/// Most recently used first (`Session::last_used`; ccsessiond's `query` orders by `last`); ties by
/// provider and id so the order is stable.
fn sort_rows(rows: &mut [Arc<Row>]) {
    rows.sort_by(|a, b| {
        let (a, b) = (&a.session, &b.session);
        b.last_used()
            .cmp(&a.last_used())
            .then_with(|| a.provider.cmp(&b.provider))
            .then_with(|| a.id.cmp(&b.id))
    });
}

/// What a live row's owner depends on (ccsession `owner.resolve`: the record's data dir, the
/// live process's ppid chain).
fn owner_key(s: &Session) -> (&str, Option<u32>, Option<&str>, Option<&str>, Option<&str>) {
    (
        &s.id,
        s.pid,
        s.instance.as_deref(),
        s.account_id.as_deref(),
        s.host_session_id.as_deref(),
    )
}

thread_local! {
    /// How many `caught` calls this thread is inside.
    static CATCHING: Cell<u32> = const { Cell::new(0) };
}

/// `catch_unwind`, for a panic the engine reports itself. The panic hook (`quiet_caught_panics`)
/// prints such a panic only the first time at its place in the code.
pub(crate) fn caught<T>(f: impl FnOnce() -> T) -> std::thread::Result<T> {
    let _ = CATCHING.try_with(|n| n.set(n.get() + 1));
    let out = catch_unwind(AssertUnwindSafe(f));
    let _ = CATCHING.try_with(|n| n.set(n.get().saturating_sub(1)));
    out
}

/// Wrap the panic hook, once per process: a panic inside `caught` goes to the previous hook (the
/// default prints it to stderr) only the first time at its place in the code, since the engine
/// logs it (a panic in a `live()` read would print twice a second). Every other panic is printed
/// as before.
fn quiet_caught_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            let inside = CATCHING.try_with(Cell::get).unwrap_or(0) > 0;
            let place = info
                .location()
                .map(|l| (l.file().to_owned(), l.line(), l.column()));
            if !inside {
                previous(info);
            } else if first_at(place.clone()) {
                // Caught in the engine: its message can quote session text, so it is redacted.
                let at = place.map_or_else(|| "?".into(), |(f, l, c)| format!("{f}:{l}:{c}"));
                eprintln!("caught panic at {at}: {}", panic_message(info.payload()));
            }
        }));
    });
}

/// Whether a caught panic is the first at its place (file, line, column). Unknown places always
/// are; past `CAUGHT_PLACES` places, none is.
fn first_at(place: Option<(String, u32, u32)>) -> bool {
    const CAUGHT_PLACES: usize = 256;
    static SEEN: Mutex<BTreeSet<(String, u32, u32)>> = Mutex::new(BTreeSet::new());
    let Some(place) = place else { return true };
    let mut seen = SEEN.lock().unwrap_or_else(|p| p.into_inner());
    seen.len() < CAUGHT_PLACES && seen.insert(place)
}

/// A provider call with its panic caught as `ProviderError::Panicked`.
fn guarded<T>(f: impl FnOnce() -> Result<T, ProviderError>) -> Result<T, ProviderError> {
    caught(f).unwrap_or_else(|p| Err(ProviderError::Panicked(panic_message(&*p))))
}

/// Run each job, catching a panic as its message so one provider can't take the others down.
fn run_jobs(jobs: Jobs) -> JobResults {
    jobs.into_iter()
        .map(|(i, job)| (i, caught(job).map_err(|p| panic_message(&*p))))
        .collect()
}

fn due(last: Option<Instant>, every: Duration, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= every)
}

/// The owners of `sessions`, one per session, against one process table; the error when the
/// provider panicked.
fn owners_of(
    slot: &Slot,
    procs: &[ProcInfo],
    sessions: &[&Session],
) -> Result<Vec<Option<SessionOwner>>, ProviderError> {
    if sessions.is_empty() {
        return Ok(Vec::new());
    }
    let owners = guarded(|| Ok(slot.provider.owners(sessions, procs)))?;
    let mut out: Vec<Option<SessionOwner>> = owners
        .into_iter()
        .map(|o| {
            let o = o?;
            Some(SessionOwner {
                data_dir: o.data_dir?.to_string_lossy().into_owned(),
                pid: o.pid,
            })
        })
        .collect();
    out.resize(sessions.len(), None);
    Ok(out)
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::AtomicUsize;
    use std::sync::{Condvar, Mutex};

    use super::*;
    use crate::model::SessionKind;
    use crate::model::tests::sample_session;
    use crate::platform::ProcStart;
    use crate::providers::{IndexDelta, Owner, ProseEntry, ResumeCmd, apply_ready};

    /// A process table the test sets, counting reads.
    #[derive(Default)]
    struct PlatState {
        table: Mutex<Option<Vec<ProcInfo>>>,
        reads: AtomicUsize,
        /// Reads panic while set.
        panics: AtomicBool,
    }

    struct FakePlatform(Arc<PlatState>);

    impl Platform for FakePlatform {
        fn is_alive(&self, _: u32) -> bool {
            true
        }
        fn start_time(&self, _: u32) -> Option<ProcStart> {
            None
        }
        fn process_table(&self) -> Option<Vec<ProcInfo>> {
            self.0.reads.fetch_add(1, Ordering::Relaxed);
            if self.0.panics.load(Ordering::Relaxed) {
                panic!("table blew up");
            }
            self.0.table.lock().unwrap().clone()
        }
        fn parent_pid(&self, _: u32) -> Option<u32> {
            None
        }
        fn arguments(&self, _: u32) -> Option<Vec<String>> {
            None
        }
        fn exe(&self, _: u32) -> Option<crate::platform::ProcPath> {
            None
        }
        fn cwd(&self, _: u32) -> Option<crate::platform::ProcPath> {
            None
        }
        fn open_files(&self, _: u32) -> Option<Vec<PathBuf>> {
            None
        }
    }

    /// Holds index jobs until opened.
    #[derive(Default)]
    struct Gate {
        open: Mutex<bool>,
        cv: Condvar,
    }

    impl Gate {
        fn wait(&self) {
            let mut open = self.open.lock().unwrap();
            while !*open {
                open = self.cv.wait(open).unwrap();
            }
        }
        fn open(&self) {
            *self.open.lock().unwrap() = true;
            self.cv.notify_all();
        }
    }

    /// What the fake provider returns, and what it was asked.
    #[derive(Default)]
    struct ProvState {
        /// Report as Claude Code (default: opencode).
        claude: bool,
        needs_procs: bool,
        live: Vec<LiveSession>,
        live_fails: bool,
        live_panics: bool,
        /// Index jobs panic while set.
        index_panics: bool,
        /// Returned by the next index job; otherwise an empty delta.
        next_delta: Option<IndexDelta>,
        /// Index jobs wait for it.
        gate: Option<Arc<Gate>>,
        index_calls: Vec<Scan>,
        live_calls: usize,
        /// The process table the last live read was given.
        live_procs: Vec<ProcInfo>,
        owner_batches: usize,
        /// `owners` panics while set.
        owners_panics: bool,
        /// Its `live_since` (handed over at a rebuild).
        since: crate::providers::LiveSince,
        /// Its `watch_roots`.
        roots: Option<Vec<PathBuf>>,
        /// What each `index_changed` was told.
        changed_calls: Vec<Option<Vec<PathBuf>>>,
    }

    struct FakeProvider(Arc<Mutex<ProvState>>);

    impl SessionProvider for FakeProvider {
        fn provider(&self) -> ProviderId {
            if self.0.lock().unwrap().claude {
                crate::providers::claude_code::ID
            } else {
                crate::providers::opencode::ID
            }
        }
        fn live_since(&self) -> crate::providers::LiveSince {
            self.0.lock().unwrap().since.clone()
        }
        fn adopt_live_since(&mut self, since: crate::providers::LiveSince) {
            self.0.lock().unwrap().since = since;
        }
        fn live(
            &mut self,
            _: &dyn Platform,
            procs: &[ProcInfo],
        ) -> Result<Vec<LiveSession>, ProviderError> {
            let mut st = self.0.lock().unwrap();
            st.live_calls += 1;
            st.live_procs = procs.to_vec();
            if st.live_panics {
                drop(st);
                panic!("live blew up");
            }
            if st.live_fails {
                return Err(ProviderError::Format("broken".into()));
            }
            Ok(st.live.clone())
        }
        fn live_needs_procs(&self) -> bool {
            self.0.lock().unwrap().needs_procs
        }
        fn watch_roots(&self) -> Option<Vec<PathBuf>> {
            self.0.lock().unwrap().roots.clone()
        }
        fn index_changed(&mut self, changed: Option<Vec<PathBuf>>) {
            self.0.lock().unwrap().changed_calls.push(changed);
        }
        fn index_job(&mut self, scan: Scan) -> IndexJob {
            let mut st = self.0.lock().unwrap();
            st.index_calls.push(scan);
            if st.index_panics {
                return Box::new(|| panic!("scan blew up"));
            }
            let delta = st.next_delta.take().unwrap_or(IndexDelta {
                full: scan == Scan::Full,
                ..IndexDelta::default()
            });
            let gate = st.gate.clone();
            Box::new(move || {
                if let Some(g) = gate {
                    g.wait();
                }
                Box::new(delta) as IndexResult
            })
        }
        fn apply_index(&mut self, result: IndexResult) -> Result<IndexDelta, ProviderError> {
            apply_ready(result)
        }
        fn prose(&self, _: &str) -> Result<Vec<ProseEntry>, ProviderError> {
            Ok(Vec::new())
        }
        /// Owned by the lowest pid in the table.
        fn owner(&self, _: &Session, procs: &[ProcInfo]) -> Option<Owner> {
            Some(Owner {
                pid: procs.first().map(|p| p.pid),
                data_dir: Some("/data".into()),
            })
        }
        fn owners(&self, of: &[&Session], procs: &[ProcInfo]) -> Vec<Option<Owner>> {
            let mut st = self.0.lock().unwrap();
            st.owner_batches += 1;
            if st.owners_panics {
                drop(st);
                panic!("owners blew up");
            }
            drop(st);
            of.iter().map(|s| self.owner(s, procs)).collect()
        }
        fn resume_cmd(&self, of: &Session) -> Option<ResumeCmd> {
            // Live rows carry the live pid, index rows none: tells which session it came from.
            Some(ResumeCmd {
                cwd: "/w".into(),
                argv: vec![of.id.clone(), format!("{:?}", of.pid)],
            })
        }
        fn record(&self, of: &Session) -> Option<PathBuf> {
            Some(format!("/records/{}.json", of.id).into())
        }
        fn prose_source(&self, of: &Session) -> Option<ProseSource> {
            Some(ProseSource {
                provider: crate::providers::claude_code::ID,
                path: format!("/transcripts/{}.jsonl", of.id).into(),
                id: of.id.clone(),
                search: false,
            })
        }
    }

    fn proc(pid: u32) -> ProcInfo {
        ProcInfo {
            pid,
            ppid: 1,
            start: None,
            args: vec![],
            exe: None,
            cwd: None,
        }
    }

    fn shadow_tee_for_opencode() -> (
        crate::plugins::shadow_run::ShadowTee,
        crate::plugins::shadow_run::TestTee,
    ) {
        use crate::plugins::host::PluginEntry;
        use crate::plugins::manifest::PluginManifest;
        let mut m = crate::plugins::manifest::tests::sample();
        m["id"] = serde_json::json!("opencode");
        m["processes"] = serde_json::json!(["opencode"]);
        crate::plugins::shadow_run::test_tee(Arc::new(PluginEntry {
            manifest: PluginManifest::parse(&m.to_string(), false).unwrap(),
            dir: PathBuf::from("/synthetic/plugin"),
            hash: "h".into(),
            settings: serde_json::Map::new(),
        }))
    }

    #[test]
    fn the_shadow_tee_gets_the_shadowed_providers_raw_results_only() {
        let mut rig = Rig::new();
        let (tee, taken) = shadow_tee_for_opencode();
        rig.engine.set_shadow(tee);
        rig.engine.prime(rig.at(0));
        // The prime's full scan (three rows, unfinished) and its live read; the table's one
        // process isn't an opencode process, so the shadow doesn't get it.
        let (results, rows, live, _) = taken.taken();
        assert!(results >= 1 && rows == 3, "{results} {rows}");
        assert!(live.is_some_and(|(_, procs)| procs == 0), "{live:?}");
        // Another provider's results don't reach it; a new config does.
        rig.prov().claude = true;
        rig.tick(10_000);
        assert_eq!(taken.taken(), (0, 3, None, false));
        let mut cfg = rig.engine.config().clone();
        cfg.projects_root = "/elsewhere".into();
        rig.engine.set_config(cfg);
        rig.tick(10_000);
        assert!(taken.taken().3);
    }

    /// Index rows sort by last use: an opened session whose `last` is newest but whose last
    /// message is old goes after one used since; no message yet falls back to `last`.
    #[test]
    fn rows_sort_by_last_use() {
        let row = |id: &str, last: i64, msg: Option<i64>| {
            Arc::new(Row {
                session: Session {
                    last_message: msg,
                    ..session(id, last)
                },
                status: None,
                owner: None,
                record: None,
                resume: None,
                prose: None,
            })
        };
        let mut rows = vec![
            row("opened", 90, Some(10)),
            row("used", 50, Some(40)),
            row("new", 30, None),
        ];
        sort_rows(&mut rows);
        let ids: Vec<&str> = rows.iter().map(|r| r.session.id.as_str()).collect();
        assert_eq!(ids, ["used", "new", "opened"]);
    }

    fn session(id: &str, last: i64) -> Session {
        Session {
            id: id.into(),
            provider: crate::providers::opencode::ID,
            last: Some(last),
            ..sample_session()
        }
    }

    fn live(id: &str, status: LiveStatus) -> LiveSession {
        LiveSession {
            session: Session {
                pid: Some(4242),
                ..session(id, 9)
            },
            status,
        }
    }

    fn delta(full: bool, sessions: Vec<Session>, removed: &[&str]) -> Option<IndexDelta> {
        Some(IndexDelta {
            full,
            sessions,
            removed: removed.iter().map(|s| s.to_string()).collect(),
        })
    }

    struct Rig {
        engine: Engine,
        plat: Arc<PlatState>,
        prov: Arc<Mutex<ProvState>>,
        logged: Arc<Mutex<Vec<String>>>,
        t0: Instant,
    }

    impl Rig {
        /// Index jobs inline; the prime's scan finds a, b, c.
        fn new() -> Rig {
            Self::with(|_| {})
        }

        fn with(set: impl FnOnce(&mut ProvState)) -> Rig {
            let plat = Arc::new(PlatState::default());
            *plat.table.lock().unwrap() = Some(vec![proc(7)]);
            let prov = Arc::new(Mutex::new(ProvState::default()));
            {
                let mut st = prov.lock().unwrap();
                st.next_delta = delta(
                    true,
                    vec![session("a", 1), session("b", 3), session("c", 2)],
                    &[],
                );
                set(&mut st);
            }
            let mut engine = Engine::with_providers(
                FakePlatform(Arc::clone(&plat)),
                vec![Box::new(FakeProvider(Arc::clone(&prov)))],
            );
            engine.set_machine("box");
            engine.set_inline_index(true);
            let logged = Arc::new(Mutex::new(Vec::new()));
            let sink = Arc::clone(&logged);
            engine.set_log(move |l| sink.lock().unwrap().push(l.to_owned()));
            Rig {
                engine,
                plat,
                prov,
                logged,
                t0: Instant::now(),
            }
        }

        fn at(&self, ms: u64) -> Instant {
            self.t0 + Duration::from_millis(ms)
        }

        fn tick(&mut self, ms: u64) -> bool {
            let now = self.at(ms);
            self.engine.tick(now)
        }

        fn prov(&self) -> std::sync::MutexGuard<'_, ProvState> {
            self.prov.lock().unwrap()
        }

        fn reads(&self) -> usize {
            self.plat.reads.load(Ordering::Relaxed)
        }

        /// (index calls, live calls, process-table reads)
        fn calls(&self) -> (Vec<Scan>, usize, usize) {
            let st = self.prov();
            (st.index_calls.clone(), st.live_calls, self.reads())
        }

        fn ids(&self) -> Vec<String> {
            let snap = self.engine.snapshot();
            snap.sessions.iter().map(|r| r.session.id.clone()).collect()
        }

        fn owner_pids(&self) -> Vec<Option<u32>> {
            let snap = self.engine.snapshot();
            snap.live
                .iter()
                .chain(snap.sessions.iter().map(|r| &**r))
                .map(|r| r.owner.as_ref().unwrap().pid)
                .collect()
        }

        fn logged(&self) -> Vec<String> {
            self.logged.lock().unwrap().clone()
        }

        /// Tick until the index thread's scan is merged (real time, at most 5 s), from `ms` on
        /// one ms per tick. The ms of the merging tick.
        fn until_merged(&mut self, mut ms: u64) -> u64 {
            let deadline = Instant::now() + Duration::from_secs(5);
            while self.engine.indexing() {
                assert!(Instant::now() < deadline, "the scan never finished");
                std::thread::sleep(Duration::from_millis(5));
                self.tick(ms);
                ms += 1;
            }
            ms - 1
        }
    }

    use Scan::{Changed, Live};

    #[test]
    fn empty_snapshot_serialises_to_empty_lists() {
        let v = serde_json::to_value(Snapshot::empty()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "at": 0, "live": [], "sessions": [] })
        );
    }

    #[test]
    fn prime_reads_procs_live_a_live_only_index_and_live_again() {
        let mut r = Rig::new();
        r.prov().live = vec![live("b", LiveStatus::Busy)];
        let snap = r.engine.prime(r.t0);
        assert_eq!(r.calls(), (vec![Live], 2, 1));
        assert!(snap.at > 0);
        // Most recently used first (no last messages here: newest `last`).
        assert_eq!(r.ids(), ["b", "c", "a"]);
        assert_eq!(snap.live.len(), 1);
        assert_eq!(snap.live[0].status, Some(LiveStatus::Busy));
        // The live row stands in for its index row.
        assert_eq!(snap.sessions[0].status, Some(LiveStatus::Busy));
        assert_eq!(snap.sessions[0].session.pid, Some(4242));
        assert_eq!(snap.sessions[1].status, None);
        for row in snap.live.iter().chain(snap.sessions.iter().map(|r| &**r)) {
            assert_eq!(row.session.machine, "box");
            assert_eq!(
                row.owner,
                Some(SessionOwner {
                    data_dir: "/data".into(),
                    pid: Some(7)
                })
            );
        }
        // The full index is due at once.
        assert_eq!(r.engine.next_due(), Some(r.t0));
    }

    #[test]
    fn a_second_prime_changes_nothing() {
        let mut r = Rig::new();
        let first = r.engine.prime(r.t0);
        r.tick(0);
        let before = (r.calls(), r.engine.next_due());
        let again = r.engine.prime(r.at(100));
        assert!(Arc::ptr_eq(&again, &r.engine.snapshot()));
        assert!(again.same_rows(&first));
        assert_eq!((r.calls(), r.engine.next_due()), before);
    }

    #[test]
    fn cadence_live_every_half_second_index_every_two_procs_every_ten() {
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        // The full index right after the prime, with a live read over it.
        r.tick(0);
        assert_eq!(r.calls(), (vec![Live, Changed], 3, 1));
        r.tick(499);
        assert_eq!(r.calls(), (vec![Live, Changed], 3, 1), "nothing due yet");
        r.tick(500);
        assert_eq!(r.calls(), (vec![Live, Changed], 4, 1));
        r.tick(1000);
        r.tick(1500);
        assert_eq!(r.calls(), (vec![Live, Changed], 6, 1));
        r.tick(2000);
        assert_eq!(r.calls(), (vec![Live, Changed, Changed], 7, 1));
        for ms in (2500..10_000).step_by(500) {
            r.tick(ms);
        }
        let (index, live_calls, reads) = r.calls();
        assert_eq!((index.len(), live_calls, reads), (6, 22, 1));
        assert!(index[1..].iter().all(|s| *s == Changed));
        r.tick(10_000);
        assert_eq!(r.reads(), 2, "process table every PROCS_POLL");
        r.tick(10_500);
        assert_eq!(r.reads(), 2);
        assert_eq!(r.engine.next_due(), Some(r.at(11_000)));
    }

    #[test]
    fn a_provider_that_reads_the_process_table_gets_it_every_two_seconds() {
        let mut r = Rig::with(|st| st.needs_procs = true);
        r.engine.prime(r.t0);
        r.tick(0);
        assert_eq!(r.reads(), 1);
        r.tick(500);
        r.tick(1500);
        assert_eq!(r.reads(), 1);
        // Read before the live read, so a process started since shows up in this tick's rows.
        *r.plat.table.lock().unwrap() = Some(vec![proc(5), proc(7)]);
        r.tick(2000);
        assert_eq!(r.reads(), 2);
        assert_eq!(r.engine.procs(), &[proc(5), proc(7)]);
        assert_eq!(
            r.prov().live_procs,
            [proc(5), proc(7)],
            "the live read got it"
        );
        r.tick(4000);
        assert_eq!(r.reads(), 3);
    }

    #[test]
    fn a_late_tick_runs_each_read_once() {
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        r.tick(0);
        r.tick(60_000);
        assert_eq!(r.calls(), (vec![Live, Changed, Changed], 4, 2));
    }

    #[test]
    fn a_new_live_id_rereads_the_process_table_at_once() {
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        r.tick(0);
        r.prov().live = vec![live("a", LiveStatus::Idle)];
        *r.plat.table.lock().unwrap() = Some(vec![proc(5), proc(7)]);
        assert!(r.tick(500));
        assert_eq!(r.reads(), 2);
        assert!(
            r.owner_pids().iter().all(|p| *p == Some(5)),
            "live and index owners re-resolved"
        );
        // Same ids, a different status: no process-table read.
        r.prov().live = vec![live("a", LiveStatus::Waiting)];
        assert!(r.tick(1000));
        assert_eq!(r.reads(), 2);
        // Gone: the id set changed again.
        r.prov().live.clear();
        assert!(r.tick(1500));
        assert_eq!(r.reads(), 3);
    }

    #[test]
    fn owners_are_resolved_only_for_new_rows_or_a_new_table() {
        let mut r = Rig::new();
        r.prov().live = vec![live("a", LiveStatus::Idle)];
        r.engine.prime(r.t0);
        // Prime: the live row, then the index rows.
        assert_eq!(r.prov().owner_batches, 2);
        r.tick(0);
        r.prov().owner_batches = 0;
        // Unchanged live reads and empty scans resolve nothing.
        for ms in (500..=8500).step_by(500) {
            r.tick(ms);
        }
        assert_eq!(r.prov().owner_batches, 0);
        // A status change keeps the row's owner.
        r.prov().live = vec![live("a", LiveStatus::Busy)];
        assert!(r.tick(9_000));
        assert_eq!(r.prov().owner_batches, 0);
        // A new pid is resolved.
        r.prov().live[0].session.pid = Some(4243);
        assert!(r.tick(9_500));
        assert_eq!(r.prov().owner_batches, 1);
        // A new table: index and live rows, one batch each.
        r.prov().owner_batches = 0;
        *r.plat.table.lock().unwrap() = Some(vec![proc(3)]);
        assert!(r.tick(10_000));
        assert_eq!(r.prov().owner_batches, 2);
        assert!(r.owner_pids().iter().all(|p| *p == Some(3)));
    }

    #[test]
    fn a_failed_process_table_read_keeps_the_previous_table() {
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        r.tick(0);
        *r.plat.table.lock().unwrap() = None;
        for ms in (500..=10_000).step_by(500) {
            assert!(!r.tick(ms), "{ms}");
        }
        assert_eq!(r.reads(), 2);
        assert_eq!(r.engine.procs(), &[proc(7)]);
        assert!(r.owner_pids().iter().all(|p| *p == Some(7)));
        // A changed table moves the owners and counts as a change.
        *r.plat.table.lock().unwrap() = Some(vec![proc(3)]);
        assert!(r.tick(20_000));
        assert!(r.owner_pids().iter().all(|p| *p == Some(3)));
    }

    #[test]
    fn tick_reports_changes_only_and_keeps_the_snapshot_current() {
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        r.tick(0);
        let first = r.engine.snapshot();
        std::thread::sleep(Duration::from_millis(2));
        assert!(!r.tick(500));
        let second = r.engine.snapshot();
        assert!(second.at > first.at, "at moves on every live read");
        assert!(second.same_rows(&first));
        assert!(Arc::ptr_eq(&first.sessions, &second.sessions));
        // An index delta that changes nothing visible is not a change.
        r.prov().next_delta = delta(false, vec![session("a", 1)], &[]);
        assert!(!r.tick(2000));
        // One that does is.
        r.prov().next_delta = delta(false, vec![session("a", 5), session("d", 4)], &["c"]);
        assert!(r.tick(4000));
        assert_eq!(r.ids(), ["a", "d", "b"]);
        // Unchanged rows are shared with the previous snapshot.
        let before = r.engine.snapshot();
        r.prov().next_delta = delta(false, vec![session("d", 6)], &[]);
        assert!(r.tick(6000));
        let after = r.engine.snapshot();
        let b = |s: &Snapshot, id: &str| {
            Arc::clone(s.sessions.iter().find(|r| r.session.id == id).unwrap())
        };
        assert!(Arc::ptr_eq(&b(&before, "b"), &b(&after, "b")));
        // A full scan replaces everything.
        r.prov().next_delta = delta(true, vec![session("z", 1)], &[]);
        assert_eq!(r.engine.index_now(r.at(6100)), Ok(true));
        assert_eq!(r.ids(), ["z"]);
    }

    #[test]
    fn a_live_row_stands_in_for_its_index_row_by_id() {
        // Claude Code: a desktop transcript resumed in a terminal is another session by
        // `same_session` (kind code, live row without the record's host session id), yet
        // ccsessiond's view shows the live row under the id.
        let mut r = Rig::with(|st| {
            st.claude = true;
            let desktop = Session {
                provider: crate::providers::claude_code::ID,
                kind: SessionKind::Code,
                host_session_id: Some("local_x".into()),
                ..session("a", 1)
            };
            st.next_delta = delta(true, vec![desktop], &[]);
            let mut terminal = live("a", LiveStatus::Waiting);
            terminal.session.provider = crate::providers::claude_code::ID;
            terminal.session.kind = SessionKind::Cli;
            terminal.session.host_session_id = None;
            st.live = vec![terminal];
        });
        let snap = r.engine.prime(r.t0);
        let index_row = Session {
            provider: crate::providers::claude_code::ID,
            kind: SessionKind::Code,
            host_session_id: Some("local_x".into()),
            ..session("a", 1)
        };
        assert!(!crate::providers::claude_code::same_session(
            &index_row,
            &snap.live[0].session
        ));
        assert_eq!(snap.sessions.len(), 1);
        assert_eq!(*snap.sessions[0], snap.live[0]);
        assert_eq!(snap.sessions[0].status, Some(LiveStatus::Waiting));
        assert_eq!(snap.sessions[0].session.kind, SessionKind::Cli);
    }

    #[test]
    fn a_long_index_scan_does_not_hold_up_the_live_reads() {
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        r.engine.prime(r.t0);
        let gate = Arc::new(Gate::default());
        {
            let mut st = r.prov();
            st.gate = Some(Arc::clone(&gate));
            st.next_delta = delta(false, vec![session("d", 4)], &[]);
        }
        r.tick(0);
        assert!(r.engine.indexing());
        r.prov().live = vec![live("a", LiveStatus::Waiting)];
        assert!(r.tick(500), "live rows move while the scan runs");
        assert!(!r.tick(1000));
        assert_eq!(r.calls().0, [Live, Changed], "one scan at a time");
        assert_eq!(r.ids(), ["a", "b", "c"]);
        assert_eq!(r.engine.next_due(), Some(r.at(1500)));
        gate.open();
        let merged = r.until_merged(1500);
        assert_eq!(r.ids(), ["a", "d", "b", "c"]);
        // The next scan is due INDEX_POLL after the merge, on the same thread.
        r.prov().gate = None;
        r.tick(merged + 1999);
        assert_eq!(r.calls().0.len(), 2);
        r.tick(merged + 2000);
        assert_eq!(r.calls().0.len(), 3);
        r.until_merged(merged + 2001);
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
    }

    #[test]
    fn a_provider_is_full_after_its_first_full_scan_not_the_prime() {
        let full = |r: &Rig| r.engine.full_index().providers();
        let opencode = BTreeSet::from([crate::providers::opencode::ID]);
        // Inline scans. The first full scan changes no row (the prime read them all here): the
        // set still moves.
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        assert!(
            full(&r).is_empty(),
            "the prime reads the live sessions only"
        );
        assert!(!r.tick(0));
        assert_eq!(full(&r), opencode);
        // On the index thread: set when the scan is merged, not when it starts.
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        r.engine.prime(r.t0);
        let gate = Arc::new(Gate::default());
        r.prov().gate = Some(Arc::clone(&gate));
        r.tick(0);
        assert!(r.engine.indexing());
        r.tick(500);
        assert!(full(&r).is_empty());
        gate.open();
        r.until_merged(1000);
        assert_eq!(full(&r), opencode);
        // A provider whose scans fail (or are paused) holds only the prime's rows: not full
        // until one of its scans merges.
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        r.prov().index_panics = true;
        r.tick(0);
        r.tick(2000);
        assert!(full(&r).is_empty());
        r.prov().index_panics = false;
        r.tick(4000);
        assert_eq!(full(&r), opencode);
    }

    #[test]
    fn a_reindex_request_scans_at_the_next_tick() {
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        r.tick(0);
        assert_eq!(r.calls().0, [Live, Changed]);
        r.tick(100);
        assert_eq!(r.calls().0.len(), 2, "not due yet");
        let reindex = r.engine.reindex();
        reindex.request();
        reindex.request();
        assert!(reindex.asked());
        assert!(r.engine.next_due().unwrap() <= r.at(100), "due at once");
        r.prov().next_delta = delta(false, vec![session("d", 4)], &[]);
        assert!(r.tick(150), "scanned and merged, INDEX_POLL early");
        assert_eq!(r.calls().0, [Live, Changed, Changed]);
        assert_eq!(r.ids(), ["d", "b", "c", "a"]);
        assert!(!reindex.asked());
        // Two requests made one scan; the poll restarts from it.
        r.tick(2149);
        assert_eq!(r.calls().0.len(), 3);
        r.tick(2150);
        assert_eq!(r.calls().0.len(), 4);
    }

    #[test]
    fn a_reindex_request_during_a_scan_scans_again_after_it() {
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        r.engine.prime(r.t0);
        let gate = Arc::new(Gate::default());
        r.prov().gate = Some(Arc::clone(&gate));
        r.tick(0);
        assert!(r.engine.indexing());
        // Asked while a scan (started before the write) runs: another scan follows it.
        r.engine.reindex().request();
        r.tick(10);
        assert_eq!(r.calls().0, [Live, Changed]);
        r.prov().gate = None;
        gate.open();
        let merged = r.until_merged(20);
        r.tick(merged + 1);
        assert_eq!(r.calls().0, [Live, Changed, Changed]);
        r.until_merged(merged + 2);
        assert!(!r.engine.reindex().asked());
    }

    #[test]
    fn run_wakes_for_a_reindex_request_and_publishes_the_scan() {
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        let reindex = Reindex::default();
        r.engine.set_reindex(reindex.clone());
        let prov = Arc::clone(&r.prov);
        let stop = AtomicBool::new(false);
        let published = Mutex::new(Vec::<(Instant, Vec<String>, bool)>::new());
        let scans = || prov.lock().unwrap().index_calls.len();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                r.engine.run(&stop, |snap, changed| {
                    let ids = snap.sessions.iter().map(|r| r.session.id.clone()).collect();
                    published
                        .lock()
                        .unwrap()
                        .push((Instant::now(), ids, changed));
                });
            });
            // The prime's scan and the full one right after it.
            let deadline = Instant::now() + Duration::from_secs(5);
            while scans() < 2 {
                assert!(Instant::now() < deadline, "no first scans");
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(100));
            prov.lock().unwrap().next_delta = delta(false, vec![session("d", 4)], &[]);
            let asked = Instant::now();
            reindex.request();
            let deadline = asked + Duration::from_secs(5);
            let seen = loop {
                let found = published
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|(_, ids, changed)| *changed && ids.contains(&"d".to_owned()))
                    .map(|(at, _, _)| *at);
                if let Some(at) = found {
                    break at;
                }
                assert!(Instant::now() < deadline, "the requested scan never showed");
                std::thread::sleep(Duration::from_millis(5));
            };
            stop.store(true, Ordering::Relaxed);
            // Well inside INDEX_POLL (2 s): the request woke the loop, and the scan's end woke it
            // again for the merge (milliseconds here; the bound leaves room for a loaded CI box).
            let took = seen.saturating_duration_since(asked);
            assert!(took < INDEX_POLL / 2, "{took:?}");
        });
        assert_eq!(r.prov().index_calls.len(), 3);
    }

    #[test]
    fn records_come_from_the_index_row_by_id() {
        let mut r = Rig::new();
        // "b" is live over its index row; "z" is live with no index row.
        r.prov().live = vec![live("b", LiveStatus::Busy), live("z", LiveStatus::Idle)];
        let snap = r.engine.prime(r.t0);
        let record = |row: &Row| row.record.clone().map(|p| p.display().to_string());
        let rows: Vec<(String, Option<String>)> = snap
            .sessions
            .iter()
            .map(|r| (r.session.id.clone(), record(r)))
            .collect();
        assert_eq!(
            rows[0],
            ("b".to_owned(), Some("/records/b.json".to_owned()))
        );
        assert!(
            rows.iter()
                .all(|(id, rec)| rec.as_deref() == Some(&*format!("/records/{id}.json")))
        );
        assert_eq!(record(&snap.live[0]).as_deref(), Some("/records/b.json"));
        assert_eq!(snap.live[1].session.id, "z");
        assert_eq!(record(&snap.live[1]), None);
        // The resume command comes from the row's own session: the live one for a live row.
        let argv = |row: &Row| row.resume.clone().unwrap().argv;
        assert_eq!(argv(&snap.live[0]), ["b", "Some(4242)"]);
        assert_eq!(argv(&snap.sessions[0]), ["b", "Some(4242)"]);
        let ended = snap.sessions.iter().find(|r| r.status.is_none()).unwrap();
        assert_eq!(argv(ended)[1], "None");
        // Every row says where its turns are, a live row with no index row too.
        let prose = |row: &Row| row.prose.clone().map(|p| p.path.display().to_string());
        assert_eq!(
            prose(&snap.live[1]).as_deref(),
            Some("/transcripts/z.jsonl")
        );
        assert!(
            snap.sessions
                .iter()
                .all(|r| prose(r).as_deref()
                    == Some(&*format!("/transcripts/{}.jsonl", r.session.id)))
        );
        // `record`, `resume` and `prose` aren't serialised: the snapshot JSON is unchanged.
        let v = serde_json::to_value(&*snap.sessions[0]).unwrap();
        assert!(v.get("record").is_none() && v.get("resume").is_none());
        assert!(v.get("prose").is_none());
    }

    #[test]
    fn a_hung_index_scan_is_reported_and_not_waited_for() {
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        r.engine.set_index_timeout(Duration::from_millis(50));
        r.engine.prime(r.t0);
        let gate = Arc::new(Gate::default());
        r.prov().gate = Some(Arc::clone(&gate));
        r.prov().next_delta = delta(false, vec![session("d", 4)], &[]);
        let t = Instant::now();
        let err = r.engine.index_now(r.at(0)).unwrap_err();
        assert!(t.elapsed() < Duration::from_secs(5));
        assert!(err.contains("still running"), "{err}");
        assert!(r.engine.indexing());
        // Ticks go on, live reads included, and start no other scan.
        r.prov().live = vec![live("a", LiveStatus::Idle)];
        assert!(r.tick(500));
        r.tick(5000);
        assert_eq!(r.calls().0, [Live, Changed]);
        assert_eq!(r.engine.errors().len(), 1, "{:?}", r.engine.errors());
        // It comes back: merged, the report cleared.
        gate.open();
        r.until_merged(5001);
        assert!(r.ids().contains(&"d".to_owned()));
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
    }

    #[test]
    fn a_tick_notices_a_scan_running_past_the_timeout() {
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        r.engine.prime(r.t0);
        let gate = Arc::new(Gate::default());
        r.prov().gate = Some(Arc::clone(&gate));
        r.tick(0);
        r.tick(59_500);
        assert!(r.engine.errors().is_empty());
        r.tick(60_000);
        assert_eq!(
            r.engine.errors(),
            ["engine index: scan still running after 60s; not waiting for it"]
        );
        assert_eq!(r.logged().len(), 1);
        r.tick(60_500);
        assert_eq!(r.logged().len(), 1, "reported once");
        gate.open();
        r.until_merged(60_501);
    }

    #[test]
    fn no_index_thread_scans_in_place_and_stays_reported() {
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        r.engine.spawn = |_| Err(std::io::Error::other("no threads"));
        r.engine.prime(r.t0);
        assert_eq!(r.ids(), ["b", "c", "a"], "scanned in place");
        r.tick(0);
        assert!(!r.engine.indexing());
        assert_eq!(
            r.engine.errors(),
            ["engine index thread: can't start, scanning in place: no threads"]
        );
        // A thread at last: the report clears.
        r.engine.spawn = spawn_worker;
        r.tick(2000);
        r.until_merged(2001);
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
    }

    #[test]
    fn a_panicking_index_job_is_reported_and_backs_off() {
        let mut r = Rig::new();
        r.engine.prime(r.t0);
        r.tick(0);
        r.prov().index_panics = true;
        r.tick(2000);
        assert_eq!(
            r.engine.errors(),
            ["opencode index: panicked: scan blew up"]
        );
        assert_eq!(r.ids(), ["b", "c", "a"], "the rows are kept");
        // Paused 4 s, then 8 s, 16 s: one log line per pause.
        let scans = |r: &Rig| r.calls().0.len();
        assert_eq!(scans(&r), 3);
        r.tick(4000);
        assert_eq!(scans(&r), 3);
        r.tick(6000);
        assert_eq!(scans(&r), 4);
        r.tick(10_000);
        assert_eq!(scans(&r), 4);
        r.tick(14_000);
        assert_eq!(scans(&r), 5);
        assert_eq!(
            r.logged(),
            [
                "[engine] opencode index: panicked: scan blew up; next scan in 4 s",
                "[engine] opencode index: panicked: scan blew up; next scan in 8 s",
                "[engine] opencode index: panicked: scan blew up; next scan in 16 s",
            ]
        );
        // Recovered: scans every INDEX_POLL again.
        r.prov().index_panics = false;
        r.tick(30_000);
        assert!(r.engine.errors().is_empty());
        r.tick(32_000);
        assert_eq!(scans(&r), 7);
    }

    #[test]
    fn panicking_provider_calls_are_contained_and_logged() {
        let mut r = Rig::new();
        r.prov().live = vec![live("a", LiveStatus::Busy)];
        r.engine.prime(r.t0);
        r.tick(0);
        r.prov().live_panics = true;
        for ms in (500..=2000).step_by(500) {
            r.tick(ms);
        }
        assert_eq!(r.engine.errors(), ["opencode live: panicked: live blew up"]);
        assert_eq!(
            r.logged(),
            [
                "[engine] opencode live: panicked: live blew up (panic 1)",
                "[engine] opencode live: panicked: live blew up (panic 2)",
                "[engine] opencode live: panicked: live blew up (panic 4)",
            ]
        );
        r.prov().live_panics = false;
        r.tick(2500);
        assert!(r.engine.errors().is_empty());
        assert_eq!(
            r.logged().last().unwrap(),
            "[engine] opencode live: ok again"
        );
    }

    #[test]
    fn a_panicking_owners_keeps_the_owners_the_rows_had() {
        let mut r = Rig::new();
        r.prov().live = vec![live("a", LiveStatus::Idle)];
        r.engine.prime(r.t0);
        r.tick(0);
        assert!(r.owner_pids().iter().all(|p| *p == Some(7)));
        r.prov().owners_panics = true;
        // A new table: nothing resolves, every row keeps its owner.
        *r.plat.table.lock().unwrap() = Some(vec![proc(3)]);
        r.tick(10_000);
        assert!(r.owner_pids().iter().all(|p| *p == Some(7)));
        assert_eq!(
            r.engine.errors(),
            ["opencode owners: panicked: owners blew up"]
        );
        // So do a changed index row and a live row with a new pid.
        r.prov().next_delta = delta(false, vec![session("b", 4)], &[]);
        r.prov().live[0].session.pid = Some(4243);
        assert!(r.tick(12_000));
        assert!(r.owner_pids().iter().all(|p| *p == Some(7)));
        // Fixed: the next table resolves every row and clears the error.
        r.prov().owners_panics = false;
        *r.plat.table.lock().unwrap() = Some(vec![proc(5)]);
        assert!(r.tick(20_000));
        assert!(r.owner_pids().iter().all(|p| *p == Some(5)));
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
        assert_eq!(
            r.logged(),
            [
                "[engine] opencode owners: panicked: owners blew up (panic 1)",
                "[engine] opencode owners: panicked: owners blew up (panic 2)",
                "[engine] opencode owners: ok again",
            ]
        );
    }

    #[test]
    fn a_panicking_process_table_read_keeps_the_previous_table() {
        let mut r = Rig::new();
        r.plat.panics.store(true, Ordering::Relaxed);
        let snap = r.engine.prime(r.t0);
        assert_eq!(snap.sessions.len(), 3, "primed all the same");
        assert!(r.engine.procs().is_empty());
        assert_eq!(
            r.engine.errors(),
            ["engine process table: panicked: table blew up"]
        );
        r.plat.panics.store(false, Ordering::Relaxed);
        assert!(r.tick(10_000));
        assert_eq!(r.engine.procs(), &[proc(7)]);
        assert!(r.owner_pids().iter().all(|p| *p == Some(7)));
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
    }

    #[test]
    fn a_stopped_index_thread_is_replaced_not_scanned_in_place() {
        let mut r = Rig::new();
        r.engine.set_inline_index(false);
        r.engine.prime(r.t0);
        // The thread is gone: it takes no more jobs.
        let (jobs, inbox) = mpsc::channel();
        drop(inbox);
        let (_outbox, results) = mpsc::channel();
        r.engine.worker = Some(Worker { jobs, results });
        r.prov().next_delta = delta(false, vec![session("d", 4)], &[]);
        r.tick(0);
        assert!(r.engine.indexing(), "handed to a new thread");
        r.until_merged(1);
        assert!(r.ids().contains(&"d".to_owned()));
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
    }

    #[test]
    fn a_caught_panic_is_printed_once_per_place() {
        let at = |line| Some(("engine-test-place.rs".to_owned(), line, 1));
        assert!(first_at(at(1)));
        assert!(!first_at(at(1)));
        assert!(first_at(at(2)));
        assert!(first_at(None));
    }

    #[test]
    fn a_failing_provider_keeps_its_rows_for_a_grace_period() {
        let mut r = Rig::new();
        r.prov().live = vec![live("a", LiveStatus::Busy)];
        r.engine.prime(r.t0);
        r.tick(0);
        {
            let mut st = r.prov();
            st.live_fails = true;
            st.live.clear();
        }
        assert!(!r.tick(500));
        assert_eq!(r.engine.snapshot().live.len(), 1);
        assert_eq!(
            r.engine.errors(),
            ["opencode live: unexpected format: broken"]
        );
        assert_eq!(
            r.logged(),
            ["[engine] opencode live: unexpected format: broken"]
        );
        for ms in (1000..5000).step_by(500) {
            assert!(!r.tick(ms), "{ms}");
        }
        assert_eq!(r.engine.snapshot().live.len(), 1);
        // LIVE_GRACE after the last good read: dropped, the index row is plain again.
        assert!(r.tick(5000));
        let snap = r.engine.snapshot();
        assert!(snap.live.is_empty());
        assert!(snap.sessions.iter().all(|r| r.status.is_none()));
        assert_eq!(r.logged().len(), 1, "logged once");
        r.prov().live_fails = false;
        assert!(!r.tick(5500));
        assert!(r.engine.errors().is_empty());
    }

    #[test]
    fn flips_apply_at_the_next_tick_to_index_and_live_rows() {
        let mut r = Rig::with(|st| st.live = vec![live("b", LiveStatus::Busy)]);
        let flips = Flips::default();
        r.engine.set_flips(flips.clone());
        r.tick(0);
        let classes = |r: &Rig| -> Vec<Class> {
            let snap = r.engine.snapshot();
            snap.live
                .iter()
                .chain(snap.sessions.iter().map(|r| &**r))
                .map(|r| r.session.class)
                .collect()
        };
        assert_eq!(classes(&r), [Class::Personal; 4]);
        // Every sample session's project is "switchyard".
        flips.set(ClassFlips::from([("switchyard".to_owned(), Class::Work)]));
        assert!(r.tick(100));
        assert_eq!(classes(&r), [Class::Work; 4]);
        assert!(!r.tick(200), "applied once");
        // Cleared: back to the base rule.
        flips.set(ClassFlips::new());
        assert!(r.tick(300));
        assert_eq!(classes(&r), [Class::Personal; 4]);
    }

    #[test]
    fn the_shared_classes_file_wins_reloads_and_keeps_its_rules_through_a_bad_edit() {
        let dir = std::env::temp_dir().join(format!("switchyard-engine-pc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-classes.json");
        let edit = |text: &str| {
            std::thread::sleep(Duration::from_millis(15));
            std::fs::write(&file, text).unwrap();
        };
        edit(r#"{"_doc": "x", "work": ["light*"]}"#);
        let mut r = Rig::with(|st| {
            st.live = vec![in_lighthouse(live("b", LiveStatus::Busy))];
            st.next_delta = delta(
                true,
                ["a", "b", "c"]
                    .iter()
                    .map(|id| Session {
                        project: Some("lighthouse".into()),
                        ..session(id, 1)
                    })
                    .collect(),
                &[],
            );
        });
        let flips = Flips::default();
        // Every session's project is "lighthouse"; its stored flip says personal.
        flips.set(ClassFlips::from([(
            "lighthouse".to_owned(),
            Class::Personal,
        )]));
        r.engine.set_flips(flips);
        let classes = SharedClasses::open(file.clone(), None);
        r.engine.set_shared_classes(classes.clone());
        let all = |r: &Rig| -> BTreeSet<Class> {
            let snap = r.engine.snapshot();
            snap.live
                .iter()
                .chain(snap.sessions.iter().map(|r| &**r))
                .map(|r| r.session.class)
                .collect()
        };
        r.tick(0);
        assert_eq!(
            all(&r),
            BTreeSet::from([Class::Work]),
            "the file wins over the flip"
        );
        r.tick(500); // the first poll, and the full index
        // An edit: applied at the next poll, no restart.
        edit(r#"{"_doc": "x", "work": []}"#);
        assert!(!r.tick(1000), "not polled before INDEX_POLL");
        assert!(r.tick(2500));
        assert_eq!(all(&r), BTreeSet::from([Class::Personal]));
        assert_eq!(
            r.logged()
                .iter()
                .filter(|l| l.contains("project classes reloaded"))
                .count(),
            1
        );
        // A bad edit: reported, the rules in force stay.
        edit(r#"{"work": "lighthouse"}"#);
        r.tick(4500); // young: read once more first
        assert!(r.tick(6500), "the error is a change");
        let errors = r.engine.errors();
        assert!(
            errors
                .iter()
                .any(|e| e == "engine project classes: `work` must be a list of project keys"),
            "{errors:?}"
        );
        assert!(classes.error().is_some() && classes.in_use());
        assert_eq!(all(&r), BTreeSet::from([Class::Personal]));
        // Fixed, then a write through the handle (the api's): applied at the next tick.
        edit(r#"{"work": []}"#);
        assert!(r.tick(8500));
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
        let tooling = |r: &Rig| -> BTreeSet<bool> {
            let snap = r.engine.snapshot();
            snap.live
                .iter()
                .chain(snap.sessions.iter().map(|r| &**r))
                .map(|r| r.session.tooling)
                .collect()
        };
        assert_eq!(tooling(&r), BTreeSet::from([false]));
        classes.set_rules(Some(ProjectClasses {
            default: Class::Personal,
            tooling: vec!["lighthouse".into()],
            ..ProjectClasses::default()
        }));
        assert!(r.tick(8600));
        assert_eq!(all(&r), BTreeSet::from([Class::Work]), "tooling is work");
        assert_eq!(tooling(&r), BTreeSet::from([true]));
        // Gone: the legacy rule (the flip) at the second poll.
        std::fs::remove_file(&file).unwrap();
        r.tick(10_500);
        r.tick(12_500);
        assert!(!classes.in_use());
        assert_eq!(all(&r), BTreeSet::from([Class::Personal]));
        assert_eq!(tooling(&r), BTreeSet::from([false]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `l` with its session in the project "lighthouse".
    fn in_lighthouse(mut l: LiveSession) -> LiveSession {
        l.session.project = Some("lighthouse".into());
        l
    }

    #[test]
    fn stored_flips_that_cannot_be_read_are_reported_and_read_again() {
        let mut r = Rig::new();
        r.tick(0);
        let readable = Arc::new(AtomicBool::new(false));
        let ok = Arc::clone(&readable);
        let flips = Flips::default();
        let first = flips.load(move || {
            if ok.load(Ordering::Relaxed) {
                Ok(ClassFlips::from([("switchyard".to_owned(), Class::Work)]))
            } else {
                Err("database is locked".into())
            }
        });
        assert_eq!(first, Err("database is locked".into()));
        r.engine.set_flips(flips.clone());
        r.tick(100);
        assert_eq!(
            r.engine.errors(),
            ["engine class flips: database is locked; none applied yet"]
        );
        readable.store(true, Ordering::Relaxed);
        r.tick(1000);
        assert!(!r.engine.errors().is_empty(), "not again before INDEX_POLL");
        assert!(r.tick(2100), "read, and applied");
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
        let snap = r.engine.snapshot();
        assert!(snap.sessions.iter().all(|r| r.session.class == Class::Work));
        // One change on the current set (a stored override that couldn't be read back).
        let flips = Flips::default();
        flips.set(ClassFlips::from([("a".to_owned(), Class::Work)]));
        flips.change("b", Some(Class::Personal));
        flips.change("a", None);
        let want = ClassFlips::from([("b".to_owned(), Class::Personal)]);
        assert_eq!((flips.get().0, &*flips.get().1), (3, &want));
        // An override's set wins over a read still pending.
        let flips = Flips::default();
        assert!(flips.load(|| Err("locked".into())).is_err());
        flips.set(ClassFlips::new());
        assert_eq!(flips.retry(), None);
    }

    #[test]
    fn a_provider_rebuild_scans_on_the_index_thread_while_live_reads_go_on() {
        let mut r = Rig::with(|st| st.live = vec![live("b", LiveStatus::Busy)]);
        r.tick(0);
        r.engine.set_inline_index(false);
        // Were the scan waited for in `tick`, the gate would hold it this long.
        r.engine.set_index_timeout(Duration::from_secs(3));
        // The new provider: its first scan waits at a gate, then finds x and y; x is live.
        let gate = Arc::new(Gate::default());
        let next = Arc::new(Mutex::new(ProvState::default()));
        {
            let mut st = next.lock().unwrap();
            st.gate = Some(Arc::clone(&gate));
            st.next_delta = delta(true, vec![session("x", 5), session("y", 4)], &[]);
            st.live = vec![live("x", LiveStatus::Waiting)];
        }
        // The old provider's live state, for the new one.
        let waiting = (LiveStatus::Waiting, Some("permission".to_owned()), 111);
        r.prov().since = HashMap::from([("b".to_owned(), waiting.clone())]);
        let made = Arc::clone(&next);
        let built_on = Arc::new(Mutex::new(None));
        let on = Arc::clone(&built_on);
        r.engine.set_make_providers(move |_| {
            *on.lock().unwrap() = Some(std::thread::current().id());
            vec![Box::new(FakeProvider(Arc::clone(&made))) as Box<dyn SessionProvider>]
        });
        let mut cfg = r.engine.config().clone();
        cfg.projects_root = "/elsewhere".into();
        r.engine.set_config(cfg);
        let started = Instant::now();
        r.tick(100);
        assert!(
            started.elapsed() < Duration::from_secs(1),
            "tick didn't wait"
        );
        assert!(r.engine.indexing(), "the scan runs on the index thread");
        assert_eq!(r.ids(), ["b", "c", "a"], "the old rows stay");
        // Live reads go on every LIVE_POLL, from the old provider.
        r.prov().live = vec![live("b", LiveStatus::Waiting)];
        assert!(r.tick(600));
        assert_eq!(
            r.engine.snapshot().live[0].status,
            Some(LiveStatus::Waiting)
        );
        r.prov().live = vec![live("b", LiveStatus::Idle)];
        assert!(r.tick(1100));
        assert_eq!(r.engine.snapshot().live[0].status, Some(LiveStatus::Idle));
        assert!(started.elapsed() < Duration::from_secs(1), "never blocked");
        assert_eq!(
            next.lock().unwrap().live_calls,
            0,
            "not read before its index"
        );
        // The scan ends: the new provider takes over, its rows replace the old.
        gate.open();
        r.until_merged(1200);
        assert_eq!(r.ids(), ["x", "y"]);
        let snap = r.engine.snapshot();
        assert_eq!(snap.live.len(), 1);
        assert_eq!(snap.live[0].session.id, "x");
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
        // Built on the index thread, not the engine's; the live state handed over.
        let on = built_on.lock().unwrap().expect("built");
        assert_ne!(on, std::thread::current().id());
        assert_eq!(next.lock().unwrap().since["b"], waiting);
    }

    /// The config's projects_root changed, so the providers are due again.
    fn new_root(r: &mut Rig, root: &str) {
        let mut cfg = r.engine.config().clone();
        cfg.projects_root = root.into();
        r.engine.set_config(cfg);
    }

    #[test]
    fn a_class_key_edit_reclassifies_without_a_rebuild_or_a_scan() {
        let mut r = Rig::new();
        r.tick(0);
        r.tick(100); // the full index
        let built = Arc::new(AtomicUsize::new(0));
        let n = Arc::clone(&built);
        r.engine.set_make_providers(move |_| {
            n.fetch_add(1, Ordering::Relaxed);
            Vec::new()
        });
        let scans = r.calls().0.len();
        let mut cfg = r.engine.config().clone();
        // Every sample session's project is "switchyard".
        cfg.work_repos = vec!["switchyard".into()];
        r.engine.set_config(cfg);
        assert!(r.tick(200), "reclassified");
        let snap = r.engine.snapshot();
        assert!(snap.sessions.iter().all(|r| r.session.class == Class::Work));
        assert_eq!(r.calls().0.len(), scans, "no index scan");
        assert_eq!(built.load(Ordering::Relaxed), 0, "no providers built");
    }

    #[test]
    fn a_rebuild_that_panics_keeps_the_providers_and_is_tried_again_after_a_pause() {
        let mut r = Rig::new();
        // A shadow of the fake (opencode) provider takes the new config only once it is built.
        let (tee, taken) = shadow_tee_for_opencode();
        r.engine.set_shadow(tee);
        r.tick(0);
        let next = Arc::new(Mutex::new(ProvState::default()));
        next.lock().unwrap().next_delta = delta(true, vec![session("x", 5)], &[]);
        let tries = Arc::new(AtomicUsize::new(0));
        let (made, n) = (Arc::clone(&next), Arc::clone(&tries));
        r.engine.set_make_providers(move |_| {
            if n.fetch_add(1, Ordering::Relaxed) == 0 {
                panic!("can't build");
            }
            vec![Box::new(FakeProvider(Arc::clone(&made))) as Box<dyn SessionProvider>]
        });
        new_root(&mut r, "/elsewhere");
        r.tick(100);
        assert_eq!(tries.load(Ordering::Relaxed), 1);
        assert_eq!(r.ids(), ["b", "c", "a"], "the old providers stay");
        assert!(
            !taken.taken().3,
            "no config for the shadow while the old provider stays"
        );
        assert!(
            r.engine.errors().iter().any(|e| e.contains("can't build")),
            "{:?}",
            r.engine.errors()
        );
        let pause = INDEX_BACKOFF_MIN.as_millis() as u64;
        r.tick(100 + pause - 100);
        assert_eq!(tries.load(Ordering::Relaxed), 1, "paused");
        r.tick(100 + pause);
        assert_eq!(tries.load(Ordering::Relaxed), 2, "tried again");
        assert_eq!(r.ids(), ["x"]);
        assert!(
            taken.taken().3,
            "the shadow has the config the provider was built with"
        );
        assert!(r.engine.errors().is_empty(), "{:?}", r.engine.errors());
    }

    #[test]
    fn a_stuck_scan_is_abandoned_once_and_only_for_a_rebuild_that_can_start() {
        let mut r = Rig::new();
        r.tick(0);
        r.tick(100); // the full index
        r.engine.set_inline_index(false);
        r.engine.set_index_timeout(Duration::from_secs(1));
        // The old provider's scans hang (a hung mount); every build of new ones panics.
        let hung = Arc::new(Gate::default());
        r.prov().gate = Some(Arc::clone(&hung));
        r.engine
            .set_make_providers(|_| -> Vec<Box<dyn SessionProvider>> { panic!("can't build") });
        r.tick(2200);
        assert!(r.engine.indexing(), "a regular scan, hanging");
        new_root(&mut r, "/elsewhere");
        // Late: given up for the rebuild, which panics on a new thread and pauses.
        let ms = r.until_merged(3300);
        assert!(r.engine.errors().iter().any(|e| e.contains("can't build")));
        let abandoned = |r: &Rig| {
            let logged = r.logged();
            logged
                .iter()
                .filter(|l| l.contains("abandoned a scan"))
                .count()
        };
        assert_eq!(abandoned(&r), 1);
        // The next scan is a full one (the abandoned scan took the scan state), and hangs too.
        r.tick(ms + 2000);
        assert!(r.engine.indexing());
        assert_eq!(r.prov().index_calls.last(), Some(&Scan::Full));
        // Late while the rebuild is paused: not given up.
        r.tick(ms + 3100);
        assert_eq!(abandoned(&r), 1, "paused rebuild: kept");
        // Late with the rebuild due again, but the first abandoned scan still runs: kept, and
        // the stall reported.
        r.tick(ms + 5000);
        assert!(r.engine.indexing());
        assert_eq!(abandoned(&r), 1, "one abandoned thread at a time");
        assert!(
            r.engine
                .errors()
                .iter()
                .any(|e| e.starts_with("engine abandoned scan: still running")),
            "{:?}",
            r.engine.errors()
        );
        // The mount comes back: both scans end, the report clears.
        hung.open();
        r.until_merged(ms + 5001);
        std::thread::sleep(Duration::from_millis(20));
        r.tick(ms + 5100);
        assert!(
            !r.engine
                .errors()
                .iter()
                .any(|e| e.contains("abandoned scan")),
            "{:?}",
            r.engine.errors()
        );
    }

    #[test]
    fn a_stuck_rebuild_is_abandoned_for_a_newer_config() {
        let mut r = Rig::new();
        r.tick(0);
        r.engine.set_inline_index(false);
        r.engine.set_index_timeout(Duration::from_secs(1));
        // The first rebuild's scan never ends (a path on a hung mount); the next one's does.
        let stuck = Arc::new(Gate::default());
        let tries = Arc::new(AtomicUsize::new(0));
        let (gate, n) = (Arc::clone(&stuck), Arc::clone(&tries));
        r.engine.set_make_providers(move |_| {
            let mut st = ProvState::default();
            if n.fetch_add(1, Ordering::Relaxed) == 0 {
                st.gate = Some(Arc::clone(&gate));
                st.next_delta = delta(true, vec![session("bad", 5)], &[]);
            } else {
                st.next_delta = delta(true, vec![session("good", 5)], &[]);
            }
            vec![Box::new(FakeProvider(Arc::new(Mutex::new(st)))) as Box<dyn SessionProvider>]
        });
        new_root(&mut r, "/hung");
        r.tick(100);
        assert!(r.engine.indexing());
        // The first build has run (on its thread) before the revert's.
        let deadline = Instant::now() + Duration::from_secs(5);
        while tries.load(Ordering::Relaxed) == 0 {
            assert!(Instant::now() < deadline, "the build never ran");
            std::thread::sleep(Duration::from_millis(1));
        }
        // Reverted while the scan hangs: past the timeout it is given up, and the revert's
        // providers go ahead on a new thread.
        new_root(&mut r, "/back");
        r.tick(600);
        assert!(r.engine.indexing(), "within the timeout: still waiting");
        r.tick(1200);
        assert!(r.engine.indexing(), "the revert's rebuild runs");
        r.until_merged(1201);
        assert_eq!(tries.load(Ordering::Relaxed), 2);
        assert_eq!(r.ids(), ["good"]);
        assert!(
            r.logged().iter().any(|l| l.contains("abandoned a scan")),
            "{:?}",
            r.logged()
        );
        // The stuck scan ends late: nothing of it is merged.
        stuck.open();
        std::thread::sleep(Duration::from_millis(50));
        r.tick(1700);
        assert_eq!(r.ids(), ["good"]);
    }

    #[test]
    fn only_keys_the_providers_read_rebuild_them_and_a_plugin_key_only_its_own() {
        use crate::providers::{agy, claude_code, opencode};
        let base = Config::defaults(&crate::model::Paths {
            home: "/h".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        let changed = |c: &Config| changed_providers(&base, c, std::iter::empty());
        let all: BTreeSet<ProviderId> = crate::providers::FIRST_PARTY.into_iter().collect();
        let mut c = base.clone();
        c.work_repos = vec!["garden".into()];
        c.default_class = Class::Work;
        c.summary_provider = Some(agy::ID);
        c.plugin_mut(agy::ID).program_path = Some("/x/agy".into());
        c.plugin_mut(opencode::ID).summary_template = Some("opencode run".into());
        c.max_input_chars = 5;
        assert!(changed(&c).is_empty(), "{:?}", changed(&c));
        for change in [
            |c: &mut Config| c.projects_root = "/elsewhere".into(),
            |c: &mut Config| c.cli_account = "me".into(),
            // The providers drop summary runs by it.
            |c: &mut Config| c.summary_dir = "/elsewhere/summaries".into(),
        ] {
            let mut c = base.clone();
            change(&mut c);
            assert_eq!(changed(&c), all);
        }
        let mut c = base.clone();
        c.plugin_mut(claude_code::ID)
            .settings
            .insert("data_dirs".into(), serde_json::json!([]));
        assert_eq!(changed(&c), BTreeSet::from([claude_code::ID]));
        let mut c = base.clone();
        c.plugin_mut(opencode::ID).enabled = Some(false);
        assert_eq!(changed(&c), BTreeSet::from([opencode::ID]));
        // Turned off: its process names go.
        assert!(!proc_names(&c).contains(&"opencode"));
        assert!(proc_names(&c).contains(&"node"));
    }

    #[test]
    fn turning_a_provider_off_drops_its_slot_and_turning_it_on_builds_it_alone() {
        let mut r = Rig::new();
        r.tick(0);
        r.tick(100);
        assert_eq!(r.ids(), ["b", "c", "a"]);
        let built = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&built);
        r.engine.set_make_providers(move |c| {
            let on = registry::enabled(c, crate::providers::opencode::ID);
            seen.lock().unwrap().push(on);
            if !on {
                return Vec::new();
            }
            let st = ProvState {
                next_delta: delta(true, vec![session("x", 5)], &[]),
                ..ProvState::default()
            };
            vec![Box::new(FakeProvider(Arc::new(Mutex::new(st)))) as Box<dyn SessionProvider>]
        });
        let mut cfg = r.engine.config().clone();
        cfg.plugin_mut(crate::providers::opencode::ID).enabled = Some(false);
        r.engine.set_config(cfg.clone());
        assert!(r.tick(200));
        assert!(r.ids().is_empty(), "its rows are hidden");
        assert!(r.engine.slots.is_empty());
        // A key of another plugin's: nothing here is built again.
        cfg.plugin_mut(crate::providers::agy::ID)
            .settings
            .insert("data_dir".into(), "/elsewhere".into());
        r.engine.set_config(cfg.clone());
        r.tick(300);
        assert!(r.engine.slots.is_empty());
        cfg.plugin_mut(crate::providers::opencode::ID).enabled = None;
        r.engine.set_config(cfg);
        assert!(r.tick(400));
        assert_eq!(r.ids(), ["x"]);
        assert_eq!(*built.lock().unwrap(), [false, false, true]);
    }

    #[test]
    fn the_process_names_of_every_provider_and_the_host_are_agent_names() {
        let base = Config::defaults(&crate::model::Paths {
            home: "/h".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        let mut names = proc_names(&base);
        names.sort_unstable();
        let mut agent = crate::platform::AGENT_NAMES.to_vec();
        agent.sort_unstable();
        assert_eq!(names, agent);
    }

    #[test]
    fn tick_before_prime_primes() {
        let mut r = Rig::new();
        assert_eq!(r.engine.next_due(), None);
        assert!(r.tick(0));
        assert!(r.engine.primed());
        assert_eq!(r.calls(), (vec![Live], 2, 1));
    }

    #[test]
    fn run_publishes_until_stopped() {
        let mut r = Rig::new();
        let stop = AtomicBool::new(false);
        let mut seen = Vec::new();
        r.engine.run(&stop, |snap, changed| {
            seen.push((snap.sessions.len(), changed));
            if seen.len() == 3 {
                stop.store(true, Ordering::Relaxed);
            }
        });
        // The prime, the full index right after it, a live read.
        assert_eq!(seen, [(3, true), (3, false), (3, false)]);
    }

    // Index on change (SY-44.11), over a real watch of a temp dir and the real clock.

    #[cfg(target_os = "macos")]
    /// A temp dir (canonical: FSEvents reports real paths), removed on drop.
    struct Tmp(PathBuf);

    #[cfg(target_os = "macos")]
    impl Tmp {
        fn new(tag: &str) -> Tmp {
            static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "switchyard-watch-{}-{}-{tag}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Tmp(std::fs::canonicalize(&dir).unwrap())
        }
    }

    #[cfg(target_os = "macos")]
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    impl Rig {
        fn indexes(&self) -> usize {
            self.prov().index_calls.len()
        }

        fn state(&self) -> ReaderWatch {
            self.engine.watch_report().readers.remove(0)
        }
    }

    #[cfg(target_os = "macos")]
    impl Rig {
        /// A rig whose reader lists `roots`, primed now.
        fn watching(roots: Vec<PathBuf>) -> Rig {
            let mut r = Rig::with(|st| st.roots = Some(roots));
            r.engine.prime(Instant::now());
            r
        }

        /// Tick on the real clock every 50 ms for `ms`, or until `until` holds.
        fn run_for(&mut self, ms: u64, mut until: impl FnMut(&Rig) -> bool) -> Duration {
            let start = Instant::now();
            while start.elapsed() < Duration::from_millis(ms) {
                self.engine.tick(Instant::now());
                if until(self) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            start.elapsed()
        }

        /// Tick on the real clock until the watch is no longer starting (it starts on a thread).
        fn started(&mut self) {
            self.run_for(10_000, |r| r.state().state != "starting");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_watched_reader_indexes_once_per_burst_and_not_while_idle() {
        let dir = Tmp::new("burst");
        let mut r = Rig::watching(vec![dir.0.clone()]);
        r.started();
        assert_eq!(r.state().state, "watching", "{:?}", r.state());
        // Arming counts as a change: an index reads all, then quiet.
        let armed = r.indexes();
        r.run_for(5000, |r| r.indexes() > armed);
        assert_eq!(r.indexes(), armed + 1, "the arm's index");
        assert_eq!(r.prov().changed_calls.last(), Some(&None));
        // Past CHANGE_GAP, so a late event from making the temp dir has been indexed.
        r.run_for(2500, |_| false);
        let idle = r.indexes();
        r.run_for(2500, |_| false);
        assert_eq!(
            r.indexes(),
            idle,
            "no index while nothing changes, past INDEX_POLL"
        );
        for i in 0..50 {
            std::fs::write(dir.0.join(format!("f{i}")), "x").unwrap();
        }
        let took = r.run_for(2000, |r| r.indexes() > idle);
        assert!(took < Duration::from_secs(2), "{took:?}");
        r.run_for(1500, |_| false);
        assert_eq!(r.indexes(), idle + 1, "the burst is one index");
        assert_eq!(
            r.prov().changed_calls.last(),
            Some(&Some(vec![dir.0.clone()])),
            "told which root changed"
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_watched_reader_still_indexes_on_the_fallback_timer() {
        let dir = Tmp::new("fallback");
        let mut r = Rig::watching(vec![dir.0.clone()]);
        r.engine.config.index_fallback_secs = 2;
        r.started();
        // The arm's index, then only the fallback.
        let armed = r.indexes();
        r.run_for(2500, |r| r.indexes() > armed);
        let after_arm = r.indexes();
        r.run_for(2600, |r| r.indexes() > after_arm);
        assert_eq!(r.indexes(), after_arm + 1, "the fallback index");
        assert_eq!(r.prov().changed_calls.last(), Some(&None), "reads all");
        assert_eq!(r.engine.watch_report().fallback_secs, 2);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_change_under_nested_roots_names_both() {
        let dir = Tmp::new("nested");
        let sub = dir.0.join("logs");
        std::fs::create_dir(&sub).unwrap();
        let mut r = Rig::watching(vec![dir.0.clone(), sub.clone()]);
        r.started();
        assert_eq!(r.state().state, "watching", "{:?}", r.state());
        let armed = r.indexes();
        r.run_for(2500, |r| r.indexes() > armed);
        r.run_for(2500, |_| false);
        let n = r.indexes();
        std::fs::write(sub.join("s.jsonl"), "x").unwrap();
        r.run_for(2000, |r| r.indexes() > n);
        let mut got = r.prov().changed_calls.last().cloned().flatten().unwrap();
        got.sort();
        assert_eq!(got, vec![dir.0.clone(), sub]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_fallback_reads_everything_while_changes_keep_coming() {
        let dir = Tmp::new("busy");
        let mut r = Rig::watching(vec![dir.0.clone()]);
        r.engine.config.index_fallback_secs = 3;
        r.started();
        let armed = r.indexes();
        r.run_for(2500, |r| r.indexes() > armed);
        let from = r.prov().changed_calls.len();
        // A write every 400 ms for 7 s: change indexes, and the fallback's read-all among them.
        let start = Instant::now();
        let mut i = 0;
        while start.elapsed() < Duration::from_secs(7) {
            std::fs::write(dir.0.join(format!("f{i}")), "x").unwrap();
            i += 1;
            r.run_for(400, |_| false);
        }
        let calls = r.prov().changed_calls[from..].to_vec();
        assert!(calls.iter().any(Option::is_some), "{calls:?}");
        assert!(calls.iter().any(Option::is_none), "{calls:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_root_not_there_yet_is_polled_then_watched_once_it_appears() {
        let dir = Tmp::new("later");
        let later = dir.0.join("later");
        let mut r = Rig::watching(vec![later.clone()]);
        r.engine.tick(Instant::now());
        let st = r.state();
        assert_eq!(st.state, "polling");
        assert!(
            st.why.as_deref().unwrap().contains("isn't there yet"),
            "{st:?}"
        );
        // Polled as before: an index every INDEX_POLL.
        let before = r.indexes();
        r.run_for(2600, |_| false);
        assert!(r.indexes() > before, "polled");
        std::fs::create_dir(&later).unwrap();
        let took = r.run_for(4000, |r| r.state().state == "watching");
        assert_eq!(r.state().state, "watching", "{took:?}");
        // A write after that (past `CHANGE_GAP`) is seen.
        r.run_for(2100, |_| false);
        let n = r.indexes();
        std::fs::write(later.join("s.jsonl"), "{}").unwrap();
        let took = r.run_for(2000, |r| r.indexes() > n);
        assert!(r.indexes() > n && took < Duration::from_secs(2), "{took:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_root_watches_its_folder() {
        let dir = Tmp::new("file");
        let file = dir.0.join("db");
        std::fs::write(&file, "").unwrap();
        let mut r = Rig::watching(vec![file.clone()]);
        r.started();
        let st = r.state();
        assert_eq!(st.state, "watching", "{st:?}");
        r.run_for(2100, |_| false);
        let n = r.indexes();
        std::fs::write(&file, "x").unwrap();
        let took = r.run_for(2000, |r| r.indexes() > n);
        assert!(r.indexes() > n && took < Duration::from_secs(2), "{took:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_lost_root_polls_until_it_is_back() {
        let dir = Tmp::new("lost");
        let root = dir.0.join("root");
        std::fs::create_dir(&root).unwrap();
        let mut r = Rig::watching(vec![root.clone()]);
        r.started();
        assert_eq!(r.state().state, "watching");
        std::fs::remove_dir_all(&root).unwrap();
        r.run_for(2000, |r| r.state().state != "watching");
        let st = r.state();
        assert_eq!(st.state, "polling", "{st:?}");
        std::fs::create_dir(&root).unwrap();
        // Looked for at the next roots check (2 s), then started on a thread (slow under load).
        r.run_for(10_000, |r| r.state().state == "watching");
        assert_eq!(r.state().state, "watching");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_status_file_says_how_each_reader_is_indexed() {
        let dir = Tmp::new("status");
        let file = dir.0.join(WATCH_FILE);
        let mut r = Rig::watching(vec![dir.0.clone(), dir.0.join("gone")]);
        r.engine.set_watch_status(file.clone());
        r.started();
        let status = WatchStatus::read(&file).expect("written");
        assert_eq!(status, r.engine.watch_report());
        assert_eq!(status.poll_secs, INDEX_POLL.as_secs());
        let st = &status.readers[0];
        assert_eq!((st.state.as_str(), st.folders), ("watching", 1));
        assert_eq!(st.missing, [dir.0.join("gone").display().to_string()]);
    }

    #[test]
    fn a_reader_with_no_roots_and_watching_off_keep_the_old_cadence() {
        for off in [false, true] {
            let mut r = Rig::new();
            r.engine.set_watching(!off);
            r.tick(0);
            r.tick(1);
            assert_eq!(r.state().state, if off { "starting" } else { "polling" });
            let n = r.indexes();
            r.tick(1000);
            assert_eq!(r.indexes(), n);
            r.tick(INDEX_POLL.as_millis() as u64 + 10);
            assert_eq!(r.indexes(), n + 1);
        }
    }
}
