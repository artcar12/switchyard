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

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::manifest::PROTOCOL;
use super::services::{self, Reply, Served, ServiceError};

/// The longest line read from the Deno host (an index result), in bytes. A longer one kills the
/// process: a plugin can't make the host buffer without bound.
pub const LINE_MAX: usize = 64 * 1024 * 1024;

/// The most stderr lines logged per minute, and the most characters of each.
const STDERR_PER_MINUTE: usize = 20;
const STDERR_LINE_MAX: usize = 300;

/// Backoff after a context fails, doubling up to the max (as the engine's per-provider backoff).
pub const BACKOFF_START: Duration = Duration::from_secs(1);
pub const BACKOFF_MAX: Duration = Duration::from_secs(60);

/// Deadline for loading a context and its `initialize`.
pub const INIT_DEADLINE: Duration = Duration::from_secs(15);

/// A plugin context: `main` or `index` (§5 Runtime).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Ctx {
    Main,
    Index,
}

impl Ctx {
    pub fn as_str(self) -> &'static str {
        match self {
            Ctx::Main => "main",
            Ctx::Index => "index",
        }
    }
    fn parse(s: &str) -> Option<Ctx> {
        match s {
            "main" => Some(Ctx::Main),
            "index" => Some(Ctx::Index),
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
            return ok(PathBuf::from(p));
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

/// One running Deno process.
struct Proc {
    child: Mutex<Child>,
    stdin: Mutex<ChildStdin>,
    pending: Mutex<Pending>,
    /// Contexts loaded in it, by (plugin, ctx).
    loaded: Mutex<HashSet<(String, Ctx)>>,
    alive: AtomicBool,
    /// Requests in flight, by (plugin, ctx), so a dead Worker fails its own callers at once.
    owners: Mutex<HashMap<u64, (String, Ctx)>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Proc {
    fn write(&self, msg: &Value, bytes: Option<&[u8]>) -> std::io::Result<()> {
        let mut line = serde_json::to_vec(msg)?;
        line.push(b'\n');
        let mut w = lock(&self.stdin);
        w.write_all(&line)?;
        if let Some(b) = bytes {
            w.write_all(b)?;
        }
        w.flush()
    }

    fn fail_all(&self, why: &str) {
        self.alive.store(false, Ordering::SeqCst);
        let pending: Vec<_> = lock(&self.pending).drain().collect();
        for (_, tx) in pending {
            let _ = tx.try_send(Err(CallError::Crashed(why.to_owned())));
        }
        lock(&self.loaded).clear();
    }

    /// Fail the requests in flight to (plugin, ctx) (its Worker died).
    fn fail_ctx(&self, plugin: &str, ctx: Ctx, why: &str) {
        let ids: Vec<u64> = lock(&self.owners)
            .iter()
            .filter(|(_, (p, c))| p == plugin && *c == ctx)
            .map(|(id, _)| *id)
            .collect();
        let mut pending = lock(&self.pending);
        for id in ids {
            if let Some(tx) = pending.remove(&id) {
                let _ = tx.try_send(Err(CallError::Crashed(why.to_owned())));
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
    /// The hash the import check passed for.
    imports_ok: Option<String>,
    refused: Option<(String, String)>,
    restarts: u64,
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
}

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
        })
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
    /// or hash unloads its contexts and clears its incompatible mark and import verdict.
    pub fn register(&self, entry: PluginEntry) {
        let id = entry.manifest.id.as_str().to_owned();
        let changed = lock(&self.plugins)
            .get(&id)
            .is_none_or(|old| old.hash != entry.hash || old.dir != entry.dir);
        if changed {
            self.unload_plugin(&id);
            lock(&self.health).retain(|(p, _), _| *p != id);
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
    }

    pub fn entry(&self, id: &str) -> Option<Arc<PluginEntry>> {
        lock(&self.plugins).get(id).cloned()
    }

    /// Why plugin `id` can't run, if it is marked incompatible or refused.
    pub fn blocked(&self, id: &str) -> Option<String> {
        let h = lock(&self.health);
        [Ctx::Main, Ctx::Index].iter().find_map(|c| {
            let h = h.get(&(id.to_owned(), *c))?;
            h.incompatible
                .clone()
                .map(|m| format!("incompatible: {m}"))
                .or_else(|| h.refused.as_ref().map(|(_, m)| format!("refused: {m}")))
        })
    }

    /// Restarts of plugin `id`'s contexts so far.
    pub fn restarts(&self, id: &str) -> u64 {
        let h = lock(&self.health);
        [Ctx::Main, Ctx::Index]
            .iter()
            .filter_map(|c| h.get(&(id.to_owned(), *c)))
            .map(|h| h.restarts)
            .sum()
    }

    fn unload_plugin(&self, id: &str) {
        let Some(p) = lock(&self.proc).clone() else {
            return;
        };
        for ctx in [Ctx::Main, Ctx::Index] {
            if lock(&p.loaded).remove(&(id.to_owned(), ctx)) {
                let _ = p.write(
                    &json!({"jsonrpc": "2.0", "method": "host.unload",
                            "params": {"plugin": id, "ctx": ctx.as_str()}}),
                    None,
                );
                p.fail_ctx(id, ctx, "unloaded");
            }
        }
    }

    /// Stop the Deno process (tests; the app on quit drops it).
    pub fn shutdown(&self) {
        if let Some(p) = lock(&self.proc).take() {
            p.fail_all("shut down");
            let mut c = lock(&p.child);
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn import_map(&self, rt: &Runtime) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(&rt.cache)?;
        let url = |p: PathBuf| format!("file://{}", p.display());
        let map = json!({"imports": {
            "switchyard:sdk": url(rt.sdk().join("mod.ts")),
            "switchyard:sdk-runtime": url(rt.sdk().join("runtime.ts")),
        }});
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
        let map = self
            .import_map(rt)
            .map_err(|e| CallError::NoRuntime(format!("import map: {e}")))?;
        let dirs: HashSet<PathBuf> = lock(&self.plugins)
            .values()
            .map(|e| e.dir.clone())
            .collect();
        let mut read = vec![rt.sdk().display().to_string()];
        read.extend(dirs.iter().map(|p| p.display().to_string()));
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
            .arg(rt.dir.join("host/main.ts"))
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
            stdin: Mutex::new(stdin),
            pending: Mutex::new(HashMap::new()),
            loaded: Mutex::new(HashSet::new()),
            alive: AtomicBool::new(true),
            owners: Mutex::new(HashMap::new()),
        });
        let (svc_main, svc_index) = (self.service_queue(&p), self.service_queue(&p));
        let (me, proc) = (Arc::clone(self), Arc::clone(&p));
        std::thread::Builder::new()
            .name("plugin-host-out".into())
            .spawn(move || me.read_stdout(proc, stdout, svc_main, svc_index))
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

    /// A thread serving host-service requests in order; one for `main`, one for `index`, so a
    /// scan's reads never hold up live's.
    fn service_queue(self: &Arc<Self>, p: &Arc<Proc>) -> SyncSender<(Value, String, Ctx)> {
        let (tx, rx): (SyncSender<(Value, String, Ctx)>, Receiver<_>) = sync_channel(256);
        let (me, proc) = (Arc::clone(self), Arc::clone(p));
        let _ = std::thread::Builder::new()
            .name("plugin-host-svc".into())
            .spawn(move || {
                for (msg, plugin, ctx) in rx {
                    me.serve(&proc, msg, &plugin, ctx);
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
            Ok(Served(Reply::Json(result))) => p.write(
                &route(json!({"jsonrpc": "2.0", "id": id, "result": result})),
                None,
            ),
            Ok(Served(Reply::Bytes(mut meta, bytes))) => {
                meta.insert("$bytes".into(), json!(bytes.len()));
                p.write(
                    &route(json!({"jsonrpc": "2.0", "id": id, "result": meta})),
                    Some(&bytes),
                )
            }
            Err(e) => p.write(
                &route(json!({"jsonrpc": "2.0", "id": id, "error": {
                    "code": -32010, "message": e.message, "data": {"code": e.code}}})),
                None,
            ),
        };
    }

    fn read_stdout(
        &self,
        p: Arc<Proc>,
        stdout: std::process::ChildStdout,
        svc_main: SyncSender<(Value, String, Ctx)>,
        svc_index: SyncSender<(Value, String, Ctx)>,
    ) {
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
                if method == "host.exited" {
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
                    p.fail_ctx(pl, c, &why);
                    continue;
                }
                let (Some(plugin), Some(ctx)) = (plugin, ctx) else {
                    continue;
                };
                if msg.get("id").is_some() {
                    let q = if ctx == Ctx::Index {
                        &svc_index
                    } else {
                        &svc_main
                    };
                    if q.try_send((msg, plugin.clone(), ctx)).is_err() {
                        self.say(&format!("plugin {plugin}: too many host calls at once"));
                    }
                } else if method == "live_uses_procs" {
                    // Reported again with every live result; nothing to do here.
                }
                continue;
            }
            let Some(id) = msg.get("id").and_then(Value::as_u64) else {
                continue;
            };
            lock(&p.owners).remove(&id);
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
        p.fail_all(&why);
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
        lock(&p.owners).insert(id, (plugin.to_owned(), ctx));
        let mut msg = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        if !method.starts_with("host.") {
            msg["plugin"] = Value::String(plugin.to_owned());
            msg["ctx"] = Value::String(ctx.as_str().to_owned());
        }
        if let Err(e) = p.write(&msg, None) {
            lock(&p.pending).remove(&id);
            lock(&p.owners).remove(&id);
            p.fail_all(&format!("writing to the plugin runtime: {e}"));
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

    /// Check that the plugin's module graph stays inside its folder and the SDK (design §10):
    /// Deno's own `deno info` lists every module the entry loads.
    fn check_imports(&self, rt: &Runtime, entry: &PluginEntry) -> Result<(), String> {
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
            .arg(entry.dir.join(&entry.manifest.entry))
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|e| format!("deno info: {e}"))?;
        if !out.status.success() {
            return Err("its modules don't load (deno info failed)".into());
        }
        let info: Value =
            serde_json::from_slice(&out.stdout).map_err(|e| format!("deno info: {e}"))?;
        let allowed = [entry.dir.clone(), rt.sdk()];
        let mut specifiers = Vec::new();
        for m in info["modules"].as_array().into_iter().flatten() {
            if let Some(s) = m["specifier"].as_str() {
                specifiers.push(s.to_owned());
            }
            if m.get("error").is_some() {
                return Err("a module doesn't load".into());
            }
            for d in m["dependencies"].as_array().into_iter().flatten() {
                for k in ["code", "type"] {
                    if let Some(s) = d[k]["specifier"].as_str() {
                        specifiers.push(s.to_owned());
                    }
                }
            }
        }
        for s in specifiers {
            let ok = s
                .strip_prefix("file://")
                .map(percent_decode)
                .and_then(|p| std::fs::canonicalize(p).ok())
                .is_some_and(|p| allowed.iter().any(|a| p.starts_with(a)));
            if !ok {
                return Err(format!(
                    "it imports {s:?}; plugins import only their own files and switchyard:sdk"
                ));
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
        let rt = self.runtime.as_ref().expect("process() checked it");
        // Its folder as approved, still: a file changed since (by an update, or by anything
        // writing into the folder) isn't run until it is approved again (design §10).
        match super::trust::permission_hash(&entry.dir, &entry.manifest) {
            Ok(h) if h == entry.hash => {}
            Ok(_) | Err(_) => {
                let m = "its folder changed since it was approved".to_owned();
                self.say(&format!("plugin {plugin}: not loaded: {m}"));
                lock(&self.health)
                    .entry((plugin.to_owned(), ctx))
                    .or_default()
                    .refused = Some((entry.hash.clone(), m.clone()));
                return Err(CallError::Refused(m));
            }
        }
        let checked = lock(&self.health)
            .get(&(plugin.to_owned(), ctx))
            .and_then(|h| h.imports_ok.clone())
            == Some(entry.hash.clone());
        if !checked {
            if let Err(m) = self.check_imports(rt, &entry) {
                lock(&self.health)
                    .entry((plugin.to_owned(), ctx))
                    .or_default()
                    .refused = Some((entry.hash.clone(), m.clone()));
                self.say(&format!("plugin {plugin}: refused: {m}"));
                return Err(CallError::Refused(m));
            }
            lock(&self.health)
                .entry((plugin.to_owned(), ctx))
                .or_default()
                .imports_ok = Some(entry.hash.clone());
        }
        // A plugin folder added after the process started isn't in its --allow-read: start it
        // again with every folder.
        if !self.process_reads(&entry.dir) {
            self.restart_process();
            return self.ensure(plugin, ctx);
        }
        let url = format!("file://{}", entry.dir.join(&entry.manifest.entry).display());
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
            p.fail_all("restarting for a new plugin folder");
            let mut c = lock(&p.child);
            let _ = c.kill();
            let _ = c.wait();
        }
    }

    fn unload_ctx(&self, p: &Proc, plugin: &str, ctx: Ctx) {
        lock(&p.loaded).remove(&(plugin.to_owned(), ctx));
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
                if let Some(h) = lock(&self.health).get_mut(&(plugin.to_owned(), ctx)) {
                    h.backoff = None;
                }
                Ok(v)
            }
            Err(e @ CallError::Rpc { .. }) => Err(e),
            Err(e) => {
                self.unload_ctx(&p, plugin, ctx);
                self.failed(plugin, ctx, &e.to_string());
                Err(e)
            }
        }
    }

    /// Send a notification to a loaded context (nothing when it isn't loaded).
    pub fn notify(&self, plugin: &str, ctx: Ctx, method: &str, params: Value) {
        let Some(p) = lock(&self.proc).clone() else {
            return;
        };
        if lock(&p.loaded).contains(&(plugin.to_owned(), ctx)) {
            let _ = p.write(
                &json!({"jsonrpc": "2.0", "method": method, "params": params,
                        "plugin": plugin, "ctx": ctx.as_str()}),
                None,
            );
        }
    }

    pub(crate) fn platform(&self) -> &dyn crate::platform::Platform {
        self.platform.as_ref()
    }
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
