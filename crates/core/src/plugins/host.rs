//! The Rust side of the plugin host (plugin design §5 Runtime and Protocol, P0 shape B): one
//! Deno process (`plugins/host/main.ts`), started lazily on the first call to a plugin, with
//! each plugin context in its own Worker.
//!
//! Protocol: JSON-RPC 2.0 over newline-delimited stdio, both ways. Messages to and from a plugin
//! carry two routing members, `plugin` and `ctx` (`main`: live, prose, resume and the optional
//! calls; `index`: index, so a scan never blocks live). A host-service reply carrying bulk bytes
//! is a binary frame: its JSON line has `"result": {"$bytes": n, …}` and the `n` raw bytes follow
//! at once (JSON strings cost 2.7 to 3.75 times as much, P0).
//!
//! Per plugin context: `host.load`, then `initialize` (protocol version, host version, the
//! plugin's settings). A plugin that answers with another protocol is marked incompatible and is
//! never loaded again until its folder changes (no restart loop). Every request has a deadline;
//! a missed one is cancelled (`$/cancelRequest`) and the Worker terminated, as is a Worker that
//! dies; either way the context waits out a backoff (1 s doubling to 60 s) before it is loaded
//! again, and the caller (the engine) keeps the plugin's last good rows meanwhile. A Deno process
//! that exits takes every context down and is started again on the next call, after its own
//! backoff. stdout carries the protocol only; stderr goes to the log, capped.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::manifest::PROTOCOL;
use super::roots::Roots;
use super::services::{self, Reply, Served, ServiceError};

/// The longest line read from the Deno host (an index result), in bytes. A longer one kills the
/// process: a plugin can't make the host buffer without bound.
pub const LINE_MAX: usize = 64 * 1024 * 1024;

/// The largest host-service request a Worker may send, in bytes: a request is parsed and queued
/// before it is served, so this and the queue's length bound what a plugin can make the app hold.
pub const CALL_MAX: usize = 1024 * 1024;

/// How many bytes may wait to be written to the Deno host. A service reply waits for room, in
/// turn; the host's own requests never wait, and the reader's refusals are dropped past
/// `OUT_HARD_MAX`. A frame stuck `WRITE_DEADLINE` in one write means the Deno host stopped
/// reading: the process is killed and started again, so nothing blocks on its pipe.
const OUT_MAX: usize = 96 * 1024 * 1024;
const OUT_HARD_MAX: usize = OUT_MAX + 16 * 1024 * 1024;
const WRITE_DEADLINE: Duration = Duration::from_secs(20);

/// How long `deno info` may take for an import check, and the most output it may print.
/// Longer in unit tests, where dozens of Deno processes start at once on a busy machine.
const INFO_DEADLINE: Duration = Duration::from_secs(if cfg!(test) { 60 } else { 20 });
const INFO_OUT_MAX: u64 = 16 * 1024 * 1024;

/// The most stderr lines logged per minute, and the most characters of each.
const STDERR_PER_MINUTE: usize = 20;
const STDERR_LINE_MAX: usize = 300;

/// Backoff after a context fails, doubling up to the max (as the engine's per-provider backoff).
pub const BACKOFF_START: Duration = Duration::from_secs(1);
pub const BACKOFF_MAX: Duration = Duration::from_secs(60);

/// Deadline for loading a context and its `initialize`.
/// Longer in unit tests, where dozens of Deno processes start at once on a busy machine.
pub const INIT_DEADLINE: Duration = Duration::from_secs(if cfg!(test) { 45 } else { 15 });

/// A plugin context: `main` or `index` (§5 Runtime), or `serve`: a first-party plugin's calls
/// made in place of its Rust provider and the shadow's prose sample (`plugins::serve`, P6
/// prep), kept apart so a slow one never unloads the contexts the shadow compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ctx {
    Main,
    Index,
    Serve,
}

impl Ctx {
    pub const ALL: [Ctx; 3] = [Ctx::Main, Ctx::Index, Ctx::Serve];

    pub fn as_str(self) -> &'static str {
        match self {
            Ctx::Main => "main",
            Ctx::Index => "index",
            Ctx::Serve => "serve",
        }
    }
    fn parse(s: &str) -> Option<Ctx> {
        match s {
            "main" => Some(Ctx::Main),
            "index" => Some(Ctx::Index),
            "serve" => Some(Ctx::Serve),
            _ => None,
        }
    }
}

/// Why a call to a plugin failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallError {
    /// No Deno to run it (none found, or it can't start).
    NoRuntime(String),
    /// The context is waiting out a backoff after a failure.
    Backoff { left: Duration, last: String },
    /// The plugin speaks another protocol: not loaded until its folder changes.
    Incompatible(String),
    /// Refused before loading (an import from outside its folder).
    Refused(String),
    /// The deadline passed; the Worker was terminated.
    Timeout(&'static str),
    /// The Worker or the Deno process died.
    Crashed(String),
    /// The context was unloaded on purpose while the call was in flight (another call's timeout,
    /// a new folder, a settings change): not the plugin's failure, so no backoff.
    Unloaded(String),
    /// Still loading on its own thread (`Host::load_for`).
    Loading,
    /// The plugin answered with a JSON-RPC error.
    Rpc { code: i64, message: String },
}

impl std::fmt::Display for CallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CallError::NoRuntime(m) => write!(f, "no plugin runtime: {m}"),
            CallError::Backoff { left, last } => {
                write!(f, "restarting in {} s after: {last}", left.as_secs().max(1))
            }
            CallError::Incompatible(m) => write!(f, "incompatible: {m}"),
            CallError::Refused(m) => write!(f, "refused: {m}"),
            CallError::Timeout(m) => write!(f, "{m} timed out"),
            CallError::Crashed(m) => write!(f, "crashed: {m}"),
            CallError::Unloaded(m) => write!(f, "unloaded: {m}"),
            CallError::Loading => write!(f, "still loading"),
            CallError::Rpc { code, message } => write!(f, "error {code}: {message}"),
        }
    }
}

/// What the host knows about a plugin to serve it: its manifest, folder, roots and settings.
pub struct PluginEntry {
    pub manifest: super::manifest::PluginManifest,
    /// The folder, canonical.
    pub dir: PathBuf,
    /// The hash approved (or, first-party, found) when this entry was made.
    pub hash: String,
    /// The user's settings (`plugins.<id>.settings`).
    pub settings: Map<String, Value>,
}

/// Where the runtime's parts are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Runtime {
    /// The `deno` binary.
    pub deno: PathBuf,
    /// The app's `plugins` dir: `host/main.ts` and `sdk/`.
    pub dir: PathBuf,
    /// A private dir for Deno's cache and the import map.
    pub cache: PathBuf,
}

/// The Deno release the host runs on (P0).
pub const DENO_VERSION: &str = "2.9.8";

impl Runtime {
    /// The app's `plugins` dir: `SWITCHYARD_PLUGINS_RUNTIME`, else next to the executable (a
    /// bundle's `Resources/plugins` on macOS, `<exe dir>/plugins`), else this source tree's.
    pub fn find_dir() -> Option<PathBuf> {
        let ok = |p: PathBuf| p.join("host/main.ts").is_file().then_some(p);
        if let Some(p) = std::env::var_os("SWITCHYARD_PLUGINS_RUNTIME") {
            return ok(PathBuf::from(p)).and_then(|p| std::fs::canonicalize(p).ok());
        }
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            for c in [dir.join("../Resources/plugins"), dir.join("plugins")] {
                if let Some(p) = ok(c) {
                    return std::fs::canonicalize(&p).ok().or(Some(p));
                }
            }
        }
        ok(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugins"))
            .and_then(|p| std::fs::canonicalize(p).ok())
    }

    /// The `deno` binary: `SWITCHYARD_DENO`, else next to the executable, else the one
    /// `scripts/fetch-deno.sh` put in this tree's `target/deno`, else `deno` on PATH.
    pub fn find_deno() -> Option<PathBuf> {
        if let Some(p) = std::env::var_os("SWITCHYARD_DENO") {
            return Some(PathBuf::from(p)).filter(|p| p.is_file());
        }
        let mut cands = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            cands.push(dir.join("deno"));
            cands.push(dir.join("../Resources/deno"));
        }
        cands.push(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../target/deno")
                .join(DENO_VERSION)
                .join("deno"),
        );
        if let Some(path) = std::env::var_os("PATH") {
            cands.extend(std::env::split_paths(&path).map(|d| d.join("deno")));
        }
        cands.into_iter().find(|p| p.is_file())
    }

    /// Both found, with `cache` as the cache dir.
    pub fn find(cache: PathBuf) -> Result<Runtime, String> {
        let dir = Self::find_dir().ok_or("the plugin host's files (plugins/host) aren't there")?;
        let deno = Self::find_deno().ok_or(
            "no deno binary (set SWITCHYARD_DENO, or run scripts/fetch-deno.sh in a source tree)",
        )?;
        Ok(Runtime { deno, dir, cache })
    }

    fn sdk(&self) -> PathBuf {
        self.dir.join("sdk")
    }
}

type Pending = HashMap<u64, SyncSender<Result<Value, CallError>>>;
/// A context: (plugin id, ctx).
type CtxKey = (String, Ctx);
/// A host-service request to serve: the message, the context it came from, and that context's
/// load (`Proc::epochs`), so a request queued for a Worker since unloaded isn't served.
type ServiceSender = SyncSender<(Value, String, Ctx, u64)>;

/// Frames waiting for the writer thread, and their size.
#[derive(Default)]
struct Out {
    frames: VecDeque<Vec<u8>>,
    bytes: usize,
    /// When the writer started the frame it is writing now.
    writing_since: Option<Instant>,
    closed: bool,
    /// Large frames are let in in the order they asked: the next ticket, and the one served.
    next_ticket: u64,
    serving: u64,
}

/// Who queues a frame, which decides whether it waits for room (`Proc::queue`).
#[derive(Clone, Copy)]
enum Sender {
    Host,
    Service,
    Reader,
}

fn stalled(out: &Out) -> bool {
    out.writing_since
        .is_some_and(|t| t.elapsed() > WRITE_DEADLINE)
}

/// One running Deno process.
struct Proc {
    child: Mutex<Child>,
    /// Written by one thread of its own (`writer`), so no caller ever blocks on the pipe.
    out: Mutex<Out>,
    out_cv: Condvar,
    pending: Mutex<Pending>,
    /// Contexts loaded in it, by (plugin, ctx).
    loaded: Mutex<HashSet<(String, Ctx)>>,
    alive: AtomicBool,
    /// Stopped on purpose (a restart for a new folder, shutdown): its exit isn't a crash.
    stopping: AtomicBool,
    /// Requests in flight: the (plugin, ctx) a reply must come from, `None` for the Deno
    /// host's own `host.*` calls (answered with no routing members). A dead Worker fails its
    /// own callers at once, and a reply from anyone else is dropped.
    owners: Mutex<HashMap<u64, Option<(String, Ctx)>>>,
    /// Each context's load count, bumped when it is unloaded or dies.
    epochs: Mutex<HashMap<CtxKey, u64>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Proc {
    /// Queue one of the host's own requests or notifications: it never waits, so a call keeps
    /// its own deadline however full the queue is (the engine's rate bounds these).
    fn write(&self, msg: &Value, bytes: Option<&[u8]>) -> std::io::Result<()> {
        self.queue(msg, bytes, Sender::Host)
    }

    /// Queue a host-service reply: it waits for room in turn, so the replies a plugin's calls
    /// make can't grow the queue past its budget or keep another plugin's out.
    fn reply(&self, msg: &Value, bytes: Option<&[u8]>) -> std::io::Result<()> {
        self.queue(msg, bytes, Sender::Service)
    }

    /// Queue a small refusal from the stdout reader, which must keep reading: dropped when the
    /// queue is far over its budget (a Worker flooding the host goes unanswered).
    fn write_now(&self, msg: &Value) -> std::io::Result<()> {
        self.queue(msg, None, Sender::Reader)
    }

    fn queue(&self, msg: &Value, bytes: Option<&[u8]>, from: Sender) -> std::io::Result<()> {
        let mut frame = serde_json::to_vec(msg)?;
        frame.push(b'\n');
        if let Some(b) = bytes {
            frame.extend_from_slice(b);
        }
        let gone = || std::io::Error::new(std::io::ErrorKind::BrokenPipe, "the runtime stopped");
        let mut out = lock(&self.out);
        if out.closed {
            return Err(gone());
        }
        if stalled(&out) {
            return self.kill_stalled(out);
        }
        match from {
            Sender::Host => {}
            Sender::Reader => {
                if out.bytes > OUT_HARD_MAX {
                    return Ok(());
                }
            }
            Sender::Service => {
                // In ticket order, so a stream of small replies can't keep a large one out.
                let ticket = out.next_ticket;
                out.next_ticket += 1;
                loop {
                    if out.closed {
                        return Err(gone());
                    }
                    if stalled(&out) {
                        return self.kill_stalled(out);
                    }
                    if out.serving == ticket
                        && (out.bytes + frame.len() <= OUT_MAX || out.frames.is_empty())
                    {
                        break;
                    }
                    out = self
                        .out_cv
                        .wait_timeout(out, Duration::from_millis(200))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
                out.serving += 1;
            }
        }
        out.bytes += frame.len();
        out.frames.push_back(frame);
        drop(out);
        self.out_cv.notify_all();
        Ok(())
    }

    /// The Deno host stopped reading (one frame stuck in the pipe for `WRITE_DEADLINE`): kill
    /// it, so it is started again rather than holding every caller.
    fn kill_stalled(&self, mut out: MutexGuard<'_, Out>) -> std::io::Result<()> {
        out.closed = true;
        drop(out);
        self.out_cv.notify_all();
        let _ = lock(&self.child).kill();
        Err(std::io::Error::new(
            std::io::ErrorKind::TimedOut,
            "the plugin runtime stopped reading",
        ))
    }

    /// The writer thread: frames to the Deno host's stdin in order, until it closes.
    fn writer(&self, mut stdin: ChildStdin) {
        loop {
            let frame = {
                let mut out = lock(&self.out);
                loop {
                    if out.closed {
                        return;
                    }
                    if let Some(f) = out.frames.pop_front() {
                        out.writing_since = Some(Instant::now());
                        break f;
                    }
                    out = self
                        .out_cv
                        .wait(out)
                        .unwrap_or_else(PoisonError::into_inner);
                }
            };
            let ok = stdin.write_all(&frame).and_then(|()| stdin.flush()).is_ok();
            let mut out = lock(&self.out);
            out.bytes -= frame.len();
            out.writing_since = None;
            if !ok {
                out.closed = true;
            }
            drop(out);
            self.out_cv.notify_all();
            if !ok {
                return;
            }
        }
    }

    fn close_out(&self) {
        lock(&self.out).closed = true;
        self.out_cv.notify_all();
    }

    fn epoch(&self, plugin: &str, ctx: Ctx) -> u64 {
        lock(&self.epochs)
            .get(&(plugin.to_owned(), ctx))
            .copied()
            .unwrap_or(0)
    }

    fn fail_all(&self, err: impl Fn() -> CallError) {
        self.alive.store(false, Ordering::SeqCst);
        self.close_out();
        let pending: Vec<_> = lock(&self.pending).drain().collect();
        for (_, tx) in pending {
            let _ = tx.try_send(Err(err()));
        }
        lock(&self.owners).clear();
        lock(&self.loaded).clear();
    }

    /// Fail the requests in flight to (plugin, ctx) (its Worker died or was unloaded).
    fn fail_ctx(&self, plugin: &str, ctx: Ctx, err: impl Fn() -> CallError) {
        *lock(&self.epochs)
            .entry((plugin.to_owned(), ctx))
            .or_default() += 1;
        let ids: Vec<u64> = {
            let mut owners = lock(&self.owners);
            let ids: Vec<u64> = owners
                .iter()
                .filter(|(_, o)| o.as_ref().is_some_and(|(p, c)| p == plugin && *c == ctx))
                .map(|(id, _)| *id)
                .collect();
            for id in &ids {
                owners.remove(id);
            }
            ids
        };
        let mut pending = lock(&self.pending);
        for id in ids {
            if let Some(tx) = pending.remove(&id) {
                let _ = tx.try_send(Err(err()));
            }
        }
        lock(&self.loaded).remove(&(plugin.to_owned(), ctx));
    }
}

/// A context's health: when it may be loaded again after failing.
#[derive(Debug, Clone, Default)]
struct Health {
    backoff: Option<(Instant, Duration)>,
    last_error: String,
    incompatible: Option<String>,
    refused: Option<(String, String)>,
    /// When a refusal is checked again: a folder caught mid-write, or a `deno info` that failed
    /// once, mustn't keep a plugin off until the app restarts.
    refused_until: Option<Instant>,
    restarts: u64,
}

/// How long a refusal stands before the folder is checked again.
#[cfg(not(test))]
const REFUSED_FOR: Duration = Duration::from_secs(30);
#[cfg(test)]
const REFUSED_FOR: Duration = Duration::from_secs(1);

impl Health {
    fn refuse(&mut self, hash: &str, why: &str) {
        self.refused = Some((hash.to_owned(), why.to_owned()));
        self.refused_until = Some(Instant::now() + REFUSED_FOR);
    }
}

/// A log line sink.
pub type Log = Arc<dyn Fn(&str) + Send + Sync>;

/// The plugin host. Cheap to share (`Arc`).
pub struct Host {
    runtime: Result<Runtime, String>,
    proc: Mutex<Option<Arc<Proc>>>,
    proc_backoff: Mutex<Option<(Instant, Duration)>>,
    next: AtomicU64,
    plugins: Mutex<HashMap<String, Arc<PluginEntry>>>,
    health: Mutex<HashMap<(String, Ctx), Health>>,
    log: Log,
    platform: Arc<dyn crate::platform::Platform>,
    /// Times the Deno process was started (for tests and doctor).
    starts: AtomicU64,
    /// The plugin folders the running process may read (its `--allow-read`).
    read_dirs: Mutex<HashSet<PathBuf>>,
    /// One load at a time per (plugin, ctx): a second caller waits for the first's load
    /// instead of replacing its Worker halfway through `initialize`.
    loading: Mutex<HashMap<CtxKey, Arc<Mutex<()>>>>,
    /// Contexts being loaded on a thread of their own (`load_for`).
    loading_off_thread: Mutex<HashSet<CtxKey>>,
    /// Per plugin, once its index has answered: what the last index result shared
    /// (`IndexResult.shared`) with its version, `None` when it never shared anything. A context
    /// other than the index's can't see the index, so `call_shared` hands it this.
    shared: Mutex<HashMap<String, Option<(u64, Value)>>>,
    /// The shared version each context said it holds, after its last `call_shared`.
    shared_held: Mutex<HashMap<CtxKey, u64>>,
    /// Per plugin: its read roots, what they granted and when that was worked out
    /// (`granted_read_roots`).
    granted: Mutex<HashMap<String, GrantedAt>>,
}

/// A plugin's read roots, the folders they granted and when that was worked out.
type GrantedAt = (Roots, Instant, Arc<Vec<PathBuf>>);

/// How long the folders a plugin's read roots grant are taken as they were (SY-44.12): working
/// them out lists the folder of each glob (`Claude*` under the data root) and canonicalizes each
/// match, and that on every host call was half the engine's cost of the Claude plugin's live
/// reads. A root that appears is seen at once (a path left outside is checked against the
/// grant as it is now); one that goes, or a root that is itself a symlink repointed elsewhere,
/// keeps its old target readable for up to this long. Every path is still checked against the
/// file system as it is (`Roots::check_in`), so no symlink inside a path leads out of the
/// roots.
pub const GRANTED_FOR: Duration = Duration::from_secs(1);

impl std::fmt::Debug for Host {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Host")
            .field("runtime", &self.runtime)
            .finish()
    }
}

impl Host {
    pub fn new(
        runtime: Result<Runtime, String>,
        platform: Arc<dyn crate::platform::Platform>,
        log: Log,
    ) -> Arc<Host> {
        Arc::new(Host {
            runtime,
            proc: Mutex::new(None),
            proc_backoff: Mutex::new(None),
            next: AtomicU64::new(1),
            plugins: Mutex::new(HashMap::new()),
            health: Mutex::new(HashMap::new()),
            log,
            platform,
            starts: AtomicU64::new(0),
            read_dirs: Mutex::new(HashSet::new()),
            loading: Mutex::new(HashMap::new()),
            loading_off_thread: Mutex::new(HashSet::new()),
            shared: Mutex::new(HashMap::new()),
            shared_held: Mutex::new(HashMap::new()),
            granted: Mutex::new(HashMap::new()),
        })
    }

    /// Plugin `entry`'s read roots under its settings and the folders they grant, the grant
    /// worked out again once it is `GRANTED_FOR` old or the roots changed.
    pub(crate) fn granted_read_roots(&self, entry: &PluginEntry) -> (Roots, Arc<Vec<PathBuf>>) {
        let roots = super::services::read_roots(entry);
        let id = entry.manifest.id.as_str();
        let now = Instant::now();
        if let Some((r, at, g)) = lock(&self.granted).get(id)
            && *r == roots
            && now.saturating_duration_since(*at) < GRANTED_FOR
        {
            return (roots, Arc::clone(g));
        }
        let g = Arc::new(roots.granted());
        lock(&self.granted).insert(id.to_owned(), (roots.clone(), now, Arc::clone(&g)));
        (roots, g)
    }

    /// How many times the Deno process was started.
    pub fn starts(&self) -> u64 {
        self.starts.load(Ordering::SeqCst)
    }

    /// The Deno process's pid, while it runs.
    pub fn pid(&self) -> Option<u32> {
        let p = lock(&self.proc).clone()?;
        p.alive.load(Ordering::SeqCst).then(|| lock(&p.child).id())
    }

    pub fn runtime(&self) -> Result<&Runtime, &str> {
        self.runtime.as_ref().map_err(String::as_str)
    }

    /// Register (or replace) a plugin the host may load. A replaced entry with another folder
    /// or hash unloads its contexts and clears its incompatible mark and import verdict; one
    /// with other settings unloads its contexts.
    pub fn register(&self, entry: PluginEntry) {
        let id = entry.manifest.id.as_str().to_owned();
        let (changed, settings) = match lock(&self.plugins).get(&id) {
            None => (true, false),
            Some(old) => (
                old.hash != entry.hash || old.dir != entry.dir,
                old.settings != entry.settings,
            ),
        };
        if changed {
            self.unload_plugin(&id);
            lock(&self.health).retain(|(p, _), _| *p != id);
        } else if settings {
            // Its Workers got the old settings at `initialize`: loaded again with these.
            self.unload_plugin(&id);
        }
        if changed || settings {
            // What its index shared came from the old code or settings: not until it answers
            // again.
            self.forget_shared(&id);
        }
        lock(&self.plugins).insert(id, Arc::new(entry));
    }

    /// Settings changed: the plugin is loaded again with the new ones (design §8: one plugin
    /// restarts, the rest are untouched).
    pub fn update_settings(&self, id: &str, settings: Map<String, Value>) {
        let entry = lock(&self.plugins).get(id).cloned();
        if let Some(old) = entry
            && old.settings != settings
        {
            self.unload_plugin(id);
            self.forget_shared(id);
            lock(&self.plugins).insert(
                id.to_owned(),
                Arc::new(PluginEntry {
                    manifest: old.manifest.clone(),
                    dir: old.dir.clone(),
                    hash: old.hash.clone(),
                    settings,
                }),
            );
        }
    }

    /// Forget a plugin: its contexts are unloaded.
    pub fn unregister(&self, id: &str) {
        self.unload_plugin(id);
        lock(&self.plugins).remove(id);
        lock(&self.health).retain(|(p, _), _| p != id);
        self.forget_shared(id);
    }

    fn forget_shared(&self, id: &str) {
        lock(&self.shared).remove(id);
        lock(&self.shared_held).retain(|(p, _), _| p != id);
    }

    /// Plugin `id`'s index answered, sharing `shared` (`IndexResult.shared`; `None`: nothing new,
    /// so what it shared before stands).
    pub(crate) fn indexed(&self, id: &str, shared: Option<&Value>) {
        let mut all = lock(&self.shared);
        let slot = all.entry(id.to_owned()).or_insert(None);
        if let Some(v) = shared {
            // One counter for every plugin and registration, never reset: a context still
            // holding a value from before `forget_shared` can't match a later one's version.
            static VERSION: AtomicU64 = AtomicU64::new(1);
            *slot = Some((VERSION.fetch_add(1, Ordering::SeqCst), v.clone()));
        }
    }

    /// Whether plugin `id`'s index has answered since it was registered, or since its code or
    /// settings last changed.
    pub(crate) fn has_indexed(&self, id: &str) -> bool {
        lock(&self.shared).contains_key(id)
    }

    /// `call`, handing the context what the plugin's index last shared (its version always, the
    /// value when the context may not hold it), as `live` gets it: a context that answers it
    /// holds another version (it was loaded again since) gets the same call again, with it.
    pub(crate) fn call_shared(
        self: &Arc<Self>,
        plugin: &str,
        ctx: Ctx,
        method: &str,
        mut params: Value,
        deadline: Duration,
    ) -> Result<Value, CallError> {
        let Some((version, value)) = lock(&self.shared).get(plugin).cloned().flatten() else {
            return self.call(plugin, ctx, method, params, deadline);
        };
        let key = (plugin.to_owned(), ctx);
        params["shared_version"] = json!(version);
        let sent = lock(&self.shared_held).get(&key) != Some(&version);
        if sent {
            params["shared"] = value.clone();
        }
        let mut v = self.call(plugin, ctx, method, params.clone(), deadline)?;
        if !sent && v["shared_version"].as_u64() != Some(version) {
            params["shared"] = value;
            v = self.call(plugin, ctx, method, params, deadline)?;
        }
        let mut held = lock(&self.shared_held);
        match v["shared_version"].as_u64() {
            Some(n) => held.insert(key, n),
            None => held.remove(&key),
        };
        Ok(v)
    }

    pub fn entry(&self, id: &str) -> Option<Arc<PluginEntry>> {
        lock(&self.plugins).get(id).cloned()
    }

    /// Why plugin `id` can't run, if it is marked incompatible or refused. A refusal stays until
    /// a load succeeds, whatever its expiry (`ensure` tries again after it).
    pub fn blocked(&self, id: &str) -> Option<String> {
        let h = lock(&self.health);
        Ctx::ALL.iter().find_map(|c| {
            let h = h.get(&(id.to_owned(), *c))?;
            h.incompatible
                .clone()
                .map(|m| format!("incompatible: {m}"))
                .or_else(|| h.refused.as_ref().map(|(_, m)| format!("refused: {m}")))
        })
    }

    /// Whether plugin `id` is marked incompatible (on any context): unlike a refusal, it isn't
    /// tried again until its folder changes.
    pub fn incompatible(&self, id: &str) -> bool {
        let h = lock(&self.health);
        Ctx::ALL.iter().any(|c| {
            h.get(&(id.to_owned(), *c))
                .is_some_and(|h| h.incompatible.is_some())
        })
    }

    /// Restarts of plugin `id`'s contexts so far.
    pub fn restarts(&self, id: &str) -> u64 {
        let h = lock(&self.health);
        Ctx::ALL
            .iter()
            .filter_map(|c| h.get(&(id.to_owned(), *c)))
            .map(|h| h.restarts)
            .sum()
    }

    fn unload_plugin(&self, id: &str) {
        let Some(p) = lock(&self.proc).clone() else {
            return;
        };
        for ctx in Ctx::ALL {
            if lock(&p.loaded).remove(&(id.to_owned(), ctx)) {
                let _ = p.write(
                    &json!({"jsonrpc": "2.0", "method": "host.unload",
                            "params": {"plugin": id, "ctx": ctx.as_str()}}),
                    None,
                );
                p.fail_ctx(id, ctx, || CallError::Unloaded("plugin unloaded".into()));
            }
        }
    }

    /// Stop the Deno process (tests; the app on quit drops it).
    pub fn shutdown(&self) {
        if let Some(p) = lock(&self.proc).take() {
            p.stopping.store(true, Ordering::SeqCst);
            p.fail_all(|| CallError::Unloaded("shut down".into()));
            let mut c = lock(&p.child);
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn import_map(&self, rt: &Runtime) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&rt.cache)?;
        let url = |p: PathBuf| file_url(&p);
        let folder = |p: &Path| {
            let mut u = file_url(p);
            if !u.ends_with('/') {
                u.push('/');
            }
            u
        };
        // Every other file URL maps to a place that doesn't exist, so neither `deno info` nor a
        // Worker reads a file outside the runtime and the plugin folders (`/dev/zero` included)
        // before the import check refuses it.
        let mut imports = Map::new();
        imports.insert("file:///".into(), json!(REFUSED_URL));
        imports.insert(folder(&rt.dir), json!(folder(&rt.dir)));
        for e in lock(&self.plugins).values() {
            imports.insert(folder(&e.dir), json!(folder(&e.dir)));
        }
        imports.insert("switchyard:sdk".into(), json!(url(rt.sdk().join("mod.ts"))));
        imports.insert(
            "switchyard:sdk-runtime".into(),
            json!(url(rt.sdk().join("runtime.ts"))),
        );
        let map = json!({ "imports": imports });
        let file = rt.cache.join("import_map.json");
        std::fs::write(&file, map.to_string())?;
        Ok(file)
    }

    fn deno_command(&self, rt: &Runtime) -> Command {
        let mut c = Command::new(&rt.deno);
        c.env_clear()
            .env("DENO_DIR", rt.cache.join("deno"))
            .env("NO_COLOR", "1")
            .env("DENO_NO_UPDATE_CHECK", "1")
            .env("DENO_NO_PROMPT", "1");
        if let Some(h) = std::env::var_os("HOME") {
            c.env("HOME", h);
        }
        c
    }

    /// The Deno process, started if it isn't running (after its backoff).
    fn process(self: &Arc<Self>) -> Result<Arc<Proc>, CallError> {
        let mut slot = lock(&self.proc);
        if let Some(p) = slot.as_ref()
            && p.alive.load(Ordering::SeqCst)
        {
            return Ok(Arc::clone(p));
        }
        if let Some((until, _)) = *lock(&self.proc_backoff) {
            let now = Instant::now();
            if now < until {
                return Err(CallError::Backoff {
                    left: until - now,
                    last: "the plugin runtime exited".into(),
                });
            }
        }
        let rt = self
            .runtime
            .as_ref()
            .map_err(|e| CallError::NoRuntime(e.clone()))?;
        if rt.dir.to_string_lossy().contains(',') {
            return Err(CallError::NoRuntime(format!(
                "{}: a path with a comma can't be granted to the plugin runtime",
                rt.dir.display()
            )));
        }
        let map = self
            .import_map(rt)
            .map_err(|e| CallError::NoRuntime(format!("import map: {e}")))?;
        let dirs: HashSet<PathBuf> = lock(&self.plugins)
            .values()
            .map(|e| e.dir.clone())
            .collect();
        let mut read = vec![rt.sdk().display().to_string()];
        read.extend(
            dirs.iter()
                .map(|p| p.display().to_string())
                .filter(|p| !p.contains(',')),
        );
        let mut cmd = self.deno_command(rt);
        cmd.arg("run")
            .args([
                "--no-remote",
                "--no-npm",
                "--no-config",
                "--no-lock",
                "--no-prompt",
                "--unstable-worker-options",
            ])
            .arg(format!("--allow-read={}", read.join(",")))
            .arg(format!("--import-map={}", map.display()))
            // As a URL in the import map's own encoding, so its folder key matches.
            .arg(file_url(&rt.dir.join("host/main.ts")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = cmd
            .spawn()
            .map_err(|e| CallError::NoRuntime(format!("{}: {e}", rt.deno.display())))?;
        self.starts.fetch_add(1, Ordering::SeqCst);
        let stdin = child.stdin.take().expect("piped");
        let stdout = child.stdout.take().expect("piped");
        let stderr = child.stderr.take().expect("piped");
        let p = Arc::new(Proc {
            child: Mutex::new(child),
            out: Mutex::new(Out::default()),
            out_cv: Condvar::new(),
            pending: Mutex::new(HashMap::new()),
            loaded: Mutex::new(HashSet::new()),
            alive: AtomicBool::new(true),
            stopping: AtomicBool::new(false),
            owners: Mutex::new(HashMap::new()),
            epochs: Mutex::new(HashMap::new()),
        });
        let proc = Arc::clone(&p);
        std::thread::Builder::new()
            .name("plugin-host-in".into())
            .spawn(move || proc.writer(stdin))
            .map_err(|e| CallError::NoRuntime(e.to_string()))?;
        let (me, proc) = (Arc::clone(self), Arc::clone(&p));
        std::thread::Builder::new()
            .name("plugin-host-out".into())
            .spawn(move || me.read_stdout(proc, stdout))
            .map_err(|e| CallError::NoRuntime(e.to_string()))?;
        let log = Arc::clone(&self.log);
        std::thread::Builder::new()
            .name("plugin-host-err".into())
            .spawn(move || read_stderr(stderr, log))
            .map_err(|e| CallError::NoRuntime(e.to_string()))?;
        *lock(&self.read_dirs) = dirs;
        *slot = Some(Arc::clone(&p));
        Ok(p)
    }

    /// A thread serving one (plugin, ctx)'s host-service requests in order, so a scan's reads
    /// never hold up live's and one plugin's slow calls never hold up another's.
    fn service_queue(self: &Arc<Self>, p: &Arc<Proc>) -> ServiceSender {
        let (tx, rx): (ServiceSender, Receiver<_>) = sync_channel(256);
        let (me, proc) = (Arc::clone(self), Arc::clone(p));
        let _ = std::thread::Builder::new()
            .name("plugin-host-svc".into())
            .spawn(move || {
                for (msg, plugin, ctx, epoch) in rx {
                    // Queued for a Worker since unloaded: its successor mustn't get the answer.
                    if proc.epoch(&plugin, ctx) == epoch {
                        me.serve(&proc, msg, &plugin, ctx);
                    }
                }
            });
        tx
    }

    fn serve(&self, p: &Proc, msg: Value, plugin: &str, ctx: Ctx) {
        let id = msg.get("id").cloned().unwrap_or(Value::Null);
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);
        let route = |mut v: Value| {
            v["plugin"] = Value::String(plugin.to_owned());
            v["ctx"] = Value::String(ctx.as_str().to_owned());
            v
        };
        let reply = match self.entry(plugin) {
            Some(entry) => services::handle(self, &entry, method, &params),
            None => Err(ServiceError::invalid("unknown plugin")),
        };
        let _ = match reply {
            Ok(Served(Reply::Json(result))) => p.reply(
                &route(json!({"jsonrpc": "2.0", "id": id, "result": result})),
                None,
            ),
            Ok(Served(Reply::Bytes(mut meta, bytes))) => {
                meta.insert("$bytes".into(), json!(bytes.len()));
                p.reply(
                    &route(json!({"jsonrpc": "2.0", "id": id, "result": meta})),
                    Some(&bytes),
                )
            }
            Err(e) => p.reply(
                &route(json!({"jsonrpc": "2.0", "id": id, "error": {
                    "code": -32010, "message": e.message, "data": {"code": e.code}}})),
                None,
            ),
        };
    }

    fn read_stdout(self: &Arc<Self>, p: Arc<Proc>, stdout: std::process::ChildStdout) {
        let mut queues: HashMap<CtxKey, ServiceSender> = HashMap::new();
        let mut busy_logged: HashSet<CtxKey> = HashSet::new();
        let mut r = BufReader::with_capacity(256 * 1024, stdout);
        let mut line = Vec::new();
        let why = loop {
            line.clear();
            match (&mut r)
                .take(LINE_MAX as u64 + 1)
                .read_until(b'\n', &mut line)
            {
                Ok(0) => break "the plugin runtime exited".to_owned(),
                Ok(_) if line.len() > LINE_MAX => {
                    break format!("a message over {LINE_MAX} bytes");
                }
                Ok(_) => {}
                Err(e) => break format!("reading the plugin runtime: {e}"),
            }
            let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
                continue;
            };
            let plugin = msg.get("plugin").and_then(Value::as_str).map(str::to_owned);
            let ctx = msg.get("ctx").and_then(Value::as_str).and_then(Ctx::parse);
            if let Some(method) = msg.get("method").and_then(Value::as_str) {
                // Only the Deno host itself says a Worker exited: it sends this with no routing
                // members, and it drops any `host.` method a Worker sends.
                if method == "host.exited" && plugin.is_none() {
                    let params = &msg["params"];
                    let (Some(pl), Some(c)) = (
                        params["plugin"].as_str(),
                        params["ctx"].as_str().and_then(Ctx::parse),
                    ) else {
                        continue;
                    };
                    let why = format!(
                        "exited: {}",
                        crate::providers::redact_panic(params["message"].as_str().unwrap_or(""))
                    );
                    p.fail_ctx(pl, c, || CallError::Crashed(why.clone()));
                    continue;
                }
                let (Some(plugin), Some(ctx)) = (plugin, ctx) else {
                    continue;
                };
                if let Some(id) = msg.get("id").cloned() {
                    let refuse = |code: &str, message: &str| {
                        let _ = p.write_now(&json!({"jsonrpc": "2.0", "id": id, "plugin": plugin,
                                "ctx": ctx.as_str(), "error": {"code": -32010,
                                "message": message, "data": {"code": code}}}));
                    };
                    if line.len() > CALL_MAX {
                        refuse("too_large", "a host call over 1 MiB");
                        continue;
                    }
                    let k = (plugin.clone(), ctx);
                    let q = queues
                        .entry(k.clone())
                        .or_insert_with(|| self.service_queue(&p));
                    let epoch = p.epoch(&plugin, ctx);
                    if q.try_send((msg, plugin.clone(), ctx, epoch)).is_err() {
                        refuse("busy", "too many host calls at once");
                        if busy_logged.insert(k) {
                            self.say(&format!("plugin {plugin}: too many host calls at once"));
                        }
                    }
                } else if method == "live_uses_procs" {
                    // Reported again with every live result; nothing to do here.
                }
                continue;
            }
            let Some(id) = msg.get("id").and_then(Value::as_u64) else {
                continue;
            };
            // A reply counts only from the context the request went to (the Deno host tags each
            // Worker's messages with its own `plugin` and `ctx`), so one plugin can't answer
            // another's calls.
            {
                let mut owners = lock(&p.owners);
                let from = plugin.clone().zip(ctx);
                match owners.get(&id) {
                    Some(o) if *o == from => {
                        owners.remove(&id);
                    }
                    _ => continue,
                }
            }
            if let Some(tx) = lock(&p.pending).remove(&id) {
                let out = match msg.get("error") {
                    Some(e) => Err(CallError::Rpc {
                        code: e["code"].as_i64().unwrap_or(-32000),
                        message: crate::providers::redact_panic(
                            e["message"].as_str().unwrap_or(""),
                        ),
                    }),
                    None => Ok(msg.get("result").cloned().unwrap_or(Value::Null)),
                };
                let _ = tx.try_send(out);
            }
        };
        if p.stopping.load(Ordering::SeqCst) {
            p.close_out();
            return;
        }
        p.fail_all(|| CallError::Crashed(why.clone()));
        let mut c = lock(&p.child);
        let _ = c.kill();
        let _ = c.wait();
        drop(c);
        self.say(&format!("plugin runtime: {why}"));
        let mut b = lock(&self.proc_backoff);
        let pause = b.map_or(BACKOFF_START, |(_, d)| (d * 2).min(BACKOFF_MAX));
        *b = Some((Instant::now() + pause, pause));
    }

    fn say(&self, line: &str) {
        (self.log)(line);
    }

    /// A line for the host's log (never session text).
    pub fn log(&self, line: &str) {
        self.say(line);
    }

    fn send(
        &self,
        p: &Proc,
        plugin: &str,
        ctx: Ctx,
        method: &str,
        params: Value,
        deadline: Duration,
    ) -> Result<Value, CallError> {
        let id = self.next.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = sync_channel(1);
        lock(&p.pending).insert(id, tx);
        let host_call = method.starts_with("host.");
        lock(&p.owners).insert(id, (!host_call).then(|| (plugin.to_owned(), ctx)));
        let mut msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if !host_call {
            msg["plugin"] = Value::String(plugin.to_owned());
            msg["ctx"] = Value::String(ctx.as_str().to_owned());
        }
        if let Err(e) = p.write(&msg, None) {
            lock(&p.pending).remove(&id);
            lock(&p.owners).remove(&id);
            let why = format!("writing to the plugin runtime: {e}");
            p.fail_all(|| CallError::Crashed(why.clone()));
            return Err(CallError::Crashed(e.to_string()));
        }
        match rx.recv_timeout(deadline) {
            Ok(r) => r,
            Err(_) => {
                lock(&p.pending).remove(&id);
                lock(&p.owners).remove(&id);
                let _ = p.write(
                    &json!({"jsonrpc": "2.0", "method": "$/cancelRequest", "params": {"id": id},
                            "plugin": plugin, "ctx": ctx.as_str()}),
                    None,
                );
                Err(CallError::Timeout(if method == "initialize" {
                    "loading the plugin"
                } else {
                    "the call"
                }))
            }
        }
    }

    fn failed(&self, plugin: &str, ctx: Ctx, why: &str) {
        let mut all = lock(&self.health);
        let h = all.entry((plugin.to_owned(), ctx)).or_default();
        let pause = h
            .backoff
            .map_or(BACKOFF_START, |(_, d)| (d * 2).min(BACKOFF_MAX));
        h.backoff = Some((Instant::now() + pause, pause));
        h.last_error = why.to_owned();
        h.restarts += 1;
        drop(all);
        self.say(&format!(
            "plugin {plugin} ({}): {why}; restarting in {} s",
            ctx.as_str(),
            pause.as_secs()
        ));
    }

    /// `check_imports`, run once per process for each passing (runtime, folder, permission hash):
    /// the folder was just checked against that hash, so its modules are the ones that passed.
    /// Every `deno info` is an exec of the whole Deno binary, and on a Mac whose endpoint
    /// security scans each exec they queue machine-wide (about 1.3 s each for Deno's 99 MB,
    /// measured for SY-44.7.1): one per context and per host pushed a busy machine's checks past
    /// `INFO_DEADLINE`. Checks run one at a time, so the wait for a turn isn't spent inside a
    /// check's deadline and a context that waited finds the result its sibling just recorded. A
    /// refusal is shared the same way for `REFUSED_FOR`, so a plugin's contexts don't each run
    /// a check bound to fail, then checked again. A pass is kept only if the folder still has
    /// the hash after the check: one changed while `deno info` read it isn't trusted. The SDK
    /// under `rt.dir` is the app's own and isn't checked again in a process.
    fn imports_checked(&self, rt: &Runtime, entry: &PluginEntry) -> Result<(), String> {
        type Key = (PathBuf, PathBuf, PathBuf, String);
        static PASSED: Mutex<Vec<Key>> = Mutex::new(Vec::new());
        static REFUSED: Mutex<Vec<(Key, Instant, String)>> = Mutex::new(Vec::new());
        static CHECKING: Mutex<()> = Mutex::new(());
        let key = (
            rt.deno.clone(),
            rt.dir.clone(),
            entry.dir.clone(),
            entry.hash.clone(),
        );
        let known = || -> Option<Result<(), String>> {
            if lock(&PASSED).contains(&key) {
                return Some(Ok(()));
            }
            let mut refused = lock(&REFUSED);
            refused.retain(|(_, until, _)| *until > Instant::now());
            refused
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, _, m)| Err(m.clone()))
        };
        if let Some(r) = known() {
            return r;
        }
        let _turn = lock(&CHECKING);
        if let Some(r) = known() {
            return r;
        }
        #[cfg(test)]
        lock(&tests::INFO_RUNS).push(entry.dir.clone());
        let r = self.check_imports(rt, entry).and_then(|()| {
            match super::trust::permission_hash(&entry.dir, &entry.manifest) {
                Ok(h) if h == entry.hash => Ok(()),
                _ => Err("its folder changed while its imports were checked".to_owned()),
            }
        });
        match &r {
            Ok(()) => lock(&PASSED).push(key),
            Err(m) => lock(&REFUSED).push((key, Instant::now() + REFUSED_FOR, m.clone())),
        }
        r
    }

    /// Check that the plugin's module graph stays inside its folder and the SDK (design §10):
    /// Deno's own `deno info` lists every module the entry loads.
    fn check_imports(&self, rt: &Runtime, entry: &PluginEntry) -> Result<(), String> {
        // `--allow-read` is a comma-separated list with no escape, so such a folder can't be
        // granted on its own.
        if entry.dir.to_string_lossy().contains(',') {
            return Err(
                "its folder's path has a comma, which the plugin runtime can't grant".into(),
            );
        }
        let map = self.import_map(rt).map_err(|e| e.to_string())?;
        let out = self
            .deno_command(rt)
            .args([
                "info",
                "--json",
                "--no-remote",
                "--no-npm",
                "--no-config",
                "--no-lock",
            ])
            .arg(format!("--import-map={}", map.display()))
            .arg(file_url(&entry.dir.join(&entry.manifest.entry)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("deno info: {e}"))
            .and_then(|c| bounded_output(c, INFO_DEADLINE, INFO_OUT_MAX))?;
        if !out.status.success() {
            return Err("its modules don't load (deno info failed)".into());
        }
        let info: Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("deno info: {e}"))?;
        // A plugin's own modules may import each other and `switchyard:sdk` (sdk/mod.ts) only;
        // the SDK's modules may import each other.
        let sdk = rt.sdk();
        let sdk_mod = sdk.join("mod.ts");
        let real = |s: &str| {
            s.strip_prefix("file://")
                .map(percent_decode)
                .and_then(|p| std::fs::canonicalize(p).ok())
        };
        let refuse = |s: &str| {
            format!("it imports {s:?}; plugins import only their own files and switchyard:sdk")
        };
        for m in info["modules"].as_array().into_iter().flatten() {
            if m.get("error").is_some() {
                return Err("a module doesn't load".into());
            }
            let Some(spec) = m["specifier"].as_str() else {
                continue;
            };
            let from = real(spec).ok_or_else(|| refuse(spec))?;
            let in_sdk = from.starts_with(&sdk);
            let mine = from
                .strip_prefix(&entry.dir)
                .is_ok_and(|rel| !super::trust::unhashed(rel));
            if !in_sdk && !mine {
                return Err(refuse(spec));
            }
            for d in m["dependencies"].as_array().into_iter().flatten() {
                for k in ["code", "type"] {
                    let Some(s) = d[k]["specifier"].as_str() else {
                        continue;
                    };
                    let to = real(s).ok_or_else(|| refuse(s))?;
                    let ok = if in_sdk {
                        to.starts_with(&sdk)
                    } else {
                        to == sdk_mod
                            || to
                                .strip_prefix(&entry.dir)
                                .is_ok_and(|rel| !super::trust::unhashed(rel))
                    };
                    if !ok {
                        return Err(refuse(s));
                    }
                }
            }
        }
        Ok(())
    }

    /// Load (plugin, ctx) if it isn't: the import check, `host.load`, `initialize`.
    fn ensure(self: &Arc<Self>, plugin: &str, ctx: Ctx) -> Result<Arc<Proc>, CallError> {
        let entry = self
            .entry(plugin)
            .ok_or_else(|| CallError::Refused("not registered".into()))?;
        {
            let h = lock(&self.health);
            if let Some(h) = h.get(&(plugin.to_owned(), ctx)) {
                if let Some(m) = &h.incompatible {
                    return Err(CallError::Incompatible(m.clone()));
                }
                if let Some((hash, m)) = &h.refused
                    && *hash == entry.hash
                    && h.refused_until.is_some_and(|t| Instant::now() < t)
                {
                    return Err(CallError::Refused(m.clone()));
                }
                if let Some((until, _)) = h.backoff {
                    let now = Instant::now();
                    if now < until {
                        return Err(CallError::Backoff {
                            left: until - now,
                            last: h.last_error.clone(),
                        });
                    }
                }
            }
        }
        if entry.manifest.protocol != PROTOCOL {
            let m = format!(
                "it speaks protocol {}, this app speaks {PROTOCOL}",
                entry.manifest.protocol
            );
            lock(&self.health)
                .entry((plugin.to_owned(), ctx))
                .or_default()
                .incompatible = Some(m.clone());
            return Err(CallError::Incompatible(m));
        }
        let p = self.process()?;
        if lock(&p.loaded).contains(&(plugin.to_owned(), ctx)) {
            return Ok(p);
        }
        // A plugin folder added after the process started isn't in its --allow-read: start it
        // again with every folder.
        if !self.process_reads(&entry.dir) {
            self.restart_process();
            return self.ensure(plugin, ctx);
        }
        let gate = Arc::clone(
            lock(&self.loading)
                .entry((plugin.to_owned(), ctx))
                .or_default(),
        );
        let _one = lock(&gate);
        if lock(&p.loaded).contains(&(plugin.to_owned(), ctx)) {
            return Ok(p);
        }
        if !p.alive.load(Ordering::SeqCst) {
            drop(_one);
            return self.ensure(plugin, ctx);
        }
        let rt = self.runtime.as_ref().expect("process() checked it");
        // Its folder as approved, still: a file changed since (by an update, or by anything
        // writing into the folder) isn't run until it is approved again (design §10).
        match super::trust::permission_hash(&entry.dir, &entry.manifest) {
            Ok(h) if h == entry.hash => {
                if let Some(h) = lock(&self.health).get_mut(&(plugin.to_owned(), ctx)) {
                    h.refused = None;
                }
            }
            Ok(_) | Err(_) => {
                let m = "its folder changed since it was approved".to_owned();
                self.say(&format!("plugin {plugin}: not loaded: {m}"));
                lock(&self.health)
                    .entry((plugin.to_owned(), ctx))
                    .or_default()
                    .refuse(&entry.hash, &m);
                return Err(CallError::Refused(m));
            }
        }
        if let Err(m) = self.imports_checked(rt, &entry) {
            lock(&self.health)
                .entry((plugin.to_owned(), ctx))
                .or_default()
                .refuse(&entry.hash, &m);
            self.say(&format!("plugin {plugin}: refused: {m}"));
            return Err(CallError::Refused(m));
        }
        let url = file_url(&entry.dir.join(&entry.manifest.entry));
        let load = self.send(
            &p,
            plugin,
            ctx,
            "host.load",
            json!({"plugin": plugin, "ctx": ctx.as_str(), "entry": url}),
            INIT_DEADLINE,
        );
        if let Err(e) = load {
            self.failed(plugin, ctx, &e.to_string());
            return Err(e);
        }
        let init = self.send(
            &p,
            plugin,
            ctx,
            "initialize",
            json!({
                "protocol": PROTOCOL,
                "host_version": env!("CARGO_PKG_VERSION"),
                "plugin": {"id": plugin},
                "ctx": ctx.as_str(),
                "settings": services::settings_view(&entry),
            }),
            INIT_DEADLINE,
        );
        match init {
            Ok(v) => {
                let theirs = v["protocol"].as_u64();
                if theirs != Some(u64::from(PROTOCOL)) {
                    let m = format!(
                        "it answered protocol {}, this app speaks {PROTOCOL}",
                        theirs.map_or("none".to_owned(), |t| t.to_string())
                    );
                    lock(&self.health)
                        .entry((plugin.to_owned(), ctx))
                        .or_default()
                        .incompatible = Some(m.clone());
                    self.unload_ctx(&p, plugin, ctx);
                    self.say(&format!("plugin {plugin}: incompatible: {m}"));
                    return Err(CallError::Incompatible(m));
                }
                lock(&p.loaded).insert((plugin.to_owned(), ctx));
                // The runtime started and served a plugin: its next exit starts from the first
                // backoff step again.
                *lock(&self.proc_backoff) = None;
                Ok(p)
            }
            Err(e) => {
                self.unload_ctx(&p, plugin, ctx);
                self.failed(plugin, ctx, &e.to_string());
                Err(e)
            }
        }
    }

    /// Whether the running process was started with `dir` in its `--allow-read`.
    fn process_reads(&self, dir: &Path) -> bool {
        lock(&self.read_dirs).contains(dir)
    }

    fn restart_process(&self) {
        if let Some(p) = lock(&self.proc).take() {
            p.stopping.store(true, Ordering::SeqCst);
            p.fail_all(|| CallError::Unloaded("restarting for a new plugin folder".into()));
            let mut c = lock(&p.child);
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn unload_ctx(&self, p: &Proc, plugin: &str, ctx: Ctx) {
        // Other calls in flight there fail now, not at their own deadline (when they would
        // unload a context loaded again since).
        p.fail_ctx(plugin, ctx, || {
            CallError::Unloaded("its context was unloaded".into())
        });
        let _ = p.write(
            &json!({"jsonrpc": "2.0", "method": "host.unload",
                    "params": {"plugin": plugin, "ctx": ctx.as_str()}}),
            None,
        );
    }

    /// Call `method` on plugin `plugin`'s context `ctx`, loading it first. A timeout or a crash
    /// terminates the context and starts its backoff.
    pub fn call(
        self: &Arc<Self>,
        plugin: &str,
        ctx: Ctx,
        method: &str,
        params: Value,
        deadline: Duration,
    ) -> Result<Value, CallError> {
        let p = self.ensure(plugin, ctx)?;
        match self.send(&p, plugin, ctx, method, params, deadline) {
            Ok(v) => {
                // The backoff starts over only after a healthy spell, so a plugin that answers
                // once and then hangs again keeps doubling it.
                if let Some(h) = lock(&self.health).get_mut(&(plugin.to_owned(), ctx))
                    && h.backoff
                        .is_some_and(|(until, _)| until.elapsed() > BACKOFF_MAX)
                {
                    h.backoff = None;
                }
                Ok(v)
            }
            Err(e @ (CallError::Rpc { .. } | CallError::Unloaded(_))) => Err(e),
            Err(e) => {
                self.unload_ctx(&p, plugin, ctx);
                self.failed(plugin, ctx, &e.to_string());
                Err(e)
            }
        }
    }

    /// Whether (plugin, ctx) is loaded in a running process.
    pub fn is_loaded(&self, plugin: &str, ctx: Ctx) -> bool {
        lock(&self.proc).as_ref().is_some_and(|p| {
            p.alive.load(Ordering::SeqCst) && lock(&p.loaded).contains(&(plugin.to_owned(), ctx))
        })
    }

    /// Load (plugin, ctx) on a thread of its own, waiting at most `wait` for it: a load can
    /// take up to `INIT_DEADLINE` (and longer while another Worker spins), which the engine's
    /// live tick mustn't wait out. `Ok` once it is loaded; else the load goes on and a later
    /// call finds it done.
    pub fn load_for(
        self: &Arc<Self>,
        plugin: &str,
        ctx: Ctx,
        wait: Duration,
    ) -> Result<(), CallError> {
        if self.is_loaded(plugin, ctx) {
            return Ok(());
        }
        let k = (plugin.to_owned(), ctx);
        if !lock(&self.loading_off_thread).insert(k.clone()) {
            return Err(CallError::Loading);
        }
        let (tx, rx) = sync_channel(1);
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("plugin-load".into())
            .spawn(move || {
                let r = me.ensure(&k.0, k.1).map(|_| ());
                lock(&me.loading_off_thread).remove(&k);
                let _ = tx.try_send(r);
            });
        if let Err(e) = spawned {
            lock(&self.loading_off_thread).remove(&(plugin.to_owned(), ctx));
            return Err(CallError::NoRuntime(e.to_string()));
        }
        rx.recv_timeout(wait).unwrap_or(Err(CallError::Loading))
    }

    /// Send a notification to a loaded context (nothing when it isn't loaded).
    /// Whether it was sent: only to a context that is loaded.
    pub fn notify(&self, plugin: &str, ctx: Ctx, method: &str, params: Value) -> bool {
        let Some(p) = lock(&self.proc).clone() else {
            return false;
        };
        lock(&p.loaded).contains(&(plugin.to_owned(), ctx))
            && p.write(
                &json!({"jsonrpc": "2.0", "method": method, "params": params,
                        "plugin": plugin, "ctx": ctx.as_str()}),
                None,
            )
            .is_ok()
    }

    pub(crate) fn platform(&self) -> &dyn crate::platform::Platform {
        self.platform.as_ref()
    }
}

/// A `file://` URL for an absolute path, every byte outside the unreserved set and `/` escaped,
/// so a `#`, `?` or `%` in a folder name can't change which file Deno loads.
/// Where the import map sends a file URL outside the runtime and the plugin folders.
const REFUSED_URL: &str = "file:///nonexistent/switchyard-refused-import/";

/// Wait for `child` at most `deadline`, reading at most `max` bytes of its stdout; killed when it
/// takes longer or prints more.
fn bounded_output(
    mut child: Child,
    deadline: Duration,
    max: u64,
) -> Result<std::process::Output, String> {
    let mut stdout = child.stdout.take().expect("piped");
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = (&mut stdout).take(max + 1).read_to_end(&mut buf);
        buf
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) if start.elapsed() < deadline => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("deno info took over {} s", deadline.as_secs()));
            }
        }
    };
    let stdout = reader.join().unwrap_or_default();
    if stdout.len() as u64 > max {
        return Err("deno info printed too much".into());
    }
    Ok(std::process::Output {
        status,
        stdout,
        stderr: Vec::new(),
    })
}

fn file_url(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in p.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `%xx` escapes in a file URL's path decoded (Deno escapes spaces and the like).
fn percent_decode(p: &str) -> PathBuf {
    let b = p.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(v) = u8::from_str_radix(&p[i + 1..i + 3], 16)
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    use std::os::unix::ffi::OsStringExt;
    PathBuf::from(std::ffi::OsString::from_vec(out))
}

/// Log Deno's stderr: at most `STDERR_PER_MINUTE` lines a minute, each cut to
/// `STDERR_LINE_MAX` characters.
fn read_stderr(stderr: std::process::ChildStderr, log: Log) {
    let r = BufReader::new(stderr);
    let mut window = Instant::now();
    let (mut n, mut dropped) = (0usize, 0usize);
    for line in r.split(b'\n') {
        let Ok(line) = line else { break };
        if window.elapsed() >= Duration::from_secs(60) {
            if dropped > 0 {
                log(&format!(
                    "plugin runtime: {dropped} more stderr lines not logged"
                ));
            }
            window = Instant::now();
            n = 0;
            dropped = 0;
        }
        if n >= STDERR_PER_MINUTE {
            dropped += 1;
            continue;
        }
        n += 1;
        let text = String::from_utf8_lossy(&line);
        let cut: String = text.chars().take(STDERR_LINE_MAX).collect();
        log(&format!("plugin runtime: {cut}"));
    }
}

#[cfg(test)]
mod tests;
