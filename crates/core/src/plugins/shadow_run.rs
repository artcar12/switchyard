//! The continuous shadow (plugin design §14 P3): a first-party plugin in `State::Shadow` (since
//! the P6 swap, only under the rollback, `plugins.<id>.reader: "rust"`) runs in the app next to
//! the Rust provider for the same agent, and its rows are compared with the Rust provider's,
//! never shown or stored. While the plugin reads (the default since P6), `shadow_pair` compares
//! the other way round, into the same counts file. The engine tees the Rust provider's raw index deltas and
//! live rows (with the processes the plugin's manifest matches) to a thread, never waiting: index
//! deltas are merged into the Rust side's rows as they come (none is ever dropped), live rows
//! replace the last ones not yet taken, and a config the engine takes is passed on (the plugin's
//! provider is built again with it). The thread runs the plugin's `index` once per Rust index
//! result and its `live` once per live read, the newest only when it lags.
//!
//! Only settled passes are compared, so a change one side saw a moment before the other isn't a
//! difference: an index pass where neither side's rows changed since the last pass, and a live
//! pass where neither side's rows changed since the last. A settled pass whose rows are the ones
//! last compared adds that comparison again without redoing it. `status_since` is left out of
//! live rows (each side says when it first saw the status). The counts, and nothing else (no id,
//! path or value), go to `<app data dir>/shadow/<id>.json`, written at most every `WRITE_EVERY`
//! and when the engine's tee goes (an engine restart; an app quit loses at most the last
//! `WRITE_EVERY`). They add up across app runs until the plugin's files change (its permission
//! hash), which starts them again; a file that can't be read is set aside as `<id>.json.unreadable`
//! and counting starts again. `switchyard doctor` prints them.
//!
//! P6 prep (SY-44.7.1) compares what the capability calls answer too, as counts: each indexed
//! row's resume command (Rust's `resume_cmd` against the plugin's resume arguments with its
//! program), as the index field `resume`; a sample of sessions' turns (at most `PROSE_SAMPLE` per
//! settled index pass, newest first, each session again only once its `last` moves: Rust's
//! `ProseSource::read_tail` against the plugin's `prose`, both within the summaries' limits); and
//! the manifests (`manifest_differences`: the field names that differ, never values).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::host::{Host, INIT_DEADLINE, PluginEntry};
use super::provider::{PluginProvider, matches};
use super::shadow::{ShadowReport, compare, compare_with};
use crate::engine::caught;
use crate::model::{Config, LiveSession, LiveStatus, ProviderId, ReaderSide, Session};
use crate::platform::{Platform, ProcInfo};
use crate::providers::registry;
use crate::providers::{
    IndexDelta, ProseSource, ProseTail, ResumeCmd, Scan, SessionProvider, TailLimits,
};

/// The folder under the app data dir the counts go in.
pub const SHADOW_DIR: &str = "shadow";

/// How often the counts are written at most.
pub(crate) const WRITE_EVERY: Duration = Duration::from_secs(30);

/// Sessions whose turns one settled index pass compares at most.
pub(crate) const PROSE_SAMPLE: usize = 5;

/// The turns compared: as a summary reads them.
pub(crate) const PROSE_LIMITS: TailLimits = crate::summaries::prompt::TURN_LIMITS;

/// What the Rust provider answers for an indexed row's capability calls (`ShadowTee::index`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RustCalls {
    pub resume: Option<ResumeCmd>,
    pub prose: Option<ProseSource>,
}

/// The counts file for plugin `id`.
pub fn counts_file(data_dir: &Path, id: ProviderId) -> PathBuf {
    data_dir
        .join(SHADOW_DIR)
        .join(format!("{}.json", id.as_str()))
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// One kind of pass's counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KindCounts {
    /// Passes run (both sides read).
    pub passes: u64,
    /// Passes compared: neither side changed.
    pub settled: u64,
    /// Settled passes with any difference.
    pub differ: u64,
    /// Over settled passes: rows only one side had, rows reported twice on one side.
    pub only_rust: u64,
    pub only_plugin: u64,
    pub duplicates: u64,
    /// Over settled passes, per field: rows on both sides that differ in it.
    pub fields: BTreeMap<String, u64>,
    /// The most rows the Rust side had in a settled pass.
    pub most_rows: u64,
    /// Live only: ticks that left sessions out because the two sides' index rows of them
    /// weren't the same (each side lays its live rows over its own index, SY-44.9).
    #[serde(skip_serializing_if = "is_zero")]
    pub out_of_step: u64,
    /// Per field, the first differing values seen (`shadow::SAMPLES` at most, each once),
    /// reduced to their shape (`shadow::reduced`): which way the field differs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub samples: BTreeMap<String, Vec<super::shadow::Sample>>,
}

impl KindCounts {
    pub(crate) fn add(&mut self, r: &ShadowReport, rows: usize) {
        self.settled += 1;
        self.differ += u64::from(!r.clean());
        self.only_rust += r.only_rust as u64;
        self.only_plugin += r.only_plugin as u64;
        self.duplicates += r.duplicates as u64;
        for (k, n) in &r.fields {
            *self.fields.entry(k.clone()).or_default() += *n as u64;
        }
        for (k, new) in &r.samples {
            let kept = self.samples.entry(k.clone()).or_default();
            for x in new {
                if kept.len() < super::shadow::SAMPLES && !kept.contains(x) {
                    kept.push(x.clone());
                }
            }
        }
        self.most_rows = self.most_rows.max(rows as u64);
    }

    pub fn clean(&self) -> bool {
        self.differ == 0
    }
}

/// The turns compared (P6 prep).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProseCounts {
    /// Sessions whose turns both sides read.
    pub checked: u64,
    /// Of those, the ones whose turns differ (any turn's role, text or time, or the count).
    pub differ: u64,
    /// Reads that failed on the plugin's side, and on the Rust side.
    pub plugin_errors: u64,
    pub rust_errors: u64,
}

/// What the shadow found so far, as counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    /// The plugin's permission hash the counts are for.
    pub hash: String,
    /// The side that was the reader while they were counted (P6 swap, SY-44.7.2): the plugin,
    /// with the Rust reader as its shadow, or the Rust reader, with the plugin as its shadow.
    /// Missing in counts from before the swap, when the Rust reader always was.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader: Option<ReaderSide>,
    /// When counting started and last wrote, epoch ms.
    pub since: i64,
    pub updated: i64,
    /// How long the shadow has run, over app runs, in ms.
    pub run_ms: u64,
    pub index: KindCounts,
    pub live: KindCounts,
    /// Sessions' turns compared (P6 prep).
    pub prose: ProseCounts,
    /// The manifest fields that differ between the Rust provider's and the plugin's, as the
    /// running plugin has them (`manifest_differences`).
    pub manifest: Vec<String>,
    /// Plugin calls that failed (a pass not run).
    pub plugin_errors: u64,
    /// Rust reader calls that failed, while it is the plugin's shadow (a pass not compared).
    pub rust_errors: u64,
    /// Passes the shadow thread panicked in (a host bug; the plugin's side started over).
    pub panics: u64,
}

impl Counts {
    /// The side that was the reader while these were counted.
    pub fn reader(&self) -> ReaderSide {
        self.reader.unwrap_or(ReaderSide::Rust)
    }

    /// The counts in `file`, if it holds any.
    pub fn read(file: &Path) -> Option<Counts> {
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }

    pub(crate) fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // Its own temporary name: two app runs may write the same counts at once.
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let mut tmp = file.as_os_str().to_owned();
        tmp.push(format!(
            ".{}-{}.tmp",
            std::process::id(),
            WRITES.fetch_add(1, Ordering::Relaxed)
        ));
        let tmp = PathBuf::from(tmp);
        let wrote = std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())
            .and_then(|()| std::fs::rename(&tmp, file));
        if wrote.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        wrote
    }

    /// One line for `doctor`.
    pub fn summary(&self) -> String {
        let hours = self.run_ms as f64 / 3_600_000.0;
        let kind = |k: &KindCounts| {
            let fields: Vec<String> = k.fields.iter().map(|(f, n)| format!("{f} {n}")).collect();
            format!(
                "{} settled of {} passes, {} differ (only rust {}, only plugin {}, duplicates {}{}), most rows {}",
                k.settled,
                k.passes,
                k.differ,
                k.only_rust,
                k.only_plugin,
                k.duplicates,
                if fields.is_empty() {
                    String::new()
                } else {
                    format!("; fields: {}", fields.join(", "))
                },
                k.most_rows
            ) + &if k.out_of_step > 0 {
                format!(", {} ticks left sessions out of step", k.out_of_step)
            } else {
                String::new()
            }
        };
        let p = &self.prose;
        format!(
            "{} over {hours:.1} h run since {} (updated {}), {}: index {}; live {}; prose {} checked, {} differ (errors: plugin {}, rust {}); manifest {}; plugin errors {}, rust errors {}, panics {}",
            self.headline(),
            crate::classify::utc_time(self.since),
            crate::classify::utc_time(self.updated),
            match self.reader() {
                ReaderSide::Plugin => "the Rust reader shadowing the plugin",
                ReaderSide::Rust => "the plugin shadowing the Rust reader",
            },
            kind(&self.index),
            kind(&self.live),
            p.checked,
            p.differ,
            p.plugin_errors,
            p.rust_errors,
            if self.manifest.is_empty() {
                "same".to_owned()
            } else {
                format!("differs in {}", self.manifest.join(", "))
            },
            self.plugin_errors,
            self.rust_errors,
            self.panics
        )
    }

    /// `DIFFERS`, `PANICKED` (a host bug, whatever the counts say), `FAILING` (nothing settled
    /// while a side's calls fail, so the shadow compares nothing), `no settled passes yet`
    /// (nothing compared, so nothing to call clean), or `clean`.
    pub fn headline(&self) -> &'static str {
        if !(self.index.clean() && self.live.clean())
            || self.prose.differ > 0
            || !self.manifest.is_empty()
        {
            "DIFFERS"
        } else if self.panics > 0 {
            "PANICKED"
        } else if self.index.settled == 0 && self.live.settled == 0 {
            if self.plugin_errors + self.rust_errors > 0 {
                "FAILING"
            } else {
                "no settled passes yet"
            }
        } else {
            "clean"
        }
    }
}

/// What the engine handed over and the thread hasn't taken yet.
#[derive(Default)]
struct Pending {
    /// The Rust side's index rows, every delta applied.
    index: BTreeMap<String, Session>,
    /// What the Rust provider answers for those rows' capability calls, by id.
    calls: BTreeMap<String, RustCalls>,
    /// A full delta came (the rows are whole).
    primed: bool,
    /// Index results since the thread last took them, and whether any changed a row.
    index_results: u64,
    index_changed: bool,
    /// The newest live read not taken: rows and the matched processes.
    live: Option<(Vec<LiveSession>, Vec<ProcInfo>)>,
    /// A config the engine builds the Rust provider again with, taken since.
    config: Option<Config>,
    /// The tee is gone.
    gone: bool,
}

#[derive(Default)]
struct Shared {
    pending: Mutex<Pending>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn put(&self, f: impl FnOnce(&mut Pending)) {
        f(&mut self.lock());
        self.wake.notify_one();
    }
}

/// The engine's end: hands the Rust provider's results to the shadow thread, never waiting on
/// the plugin (only on a short lock the thread holds while it takes them).
pub struct ShadowTee {
    id: ProviderId,
    entry: Arc<PluginEntry>,
    shared: Arc<Shared>,
}

impl ShadowTee {
    /// The provider it shadows.
    pub fn id(&self) -> ProviderId {
        self.id
    }

    /// A raw index delta of the Rust provider (before the engine finishes its rows), with what
    /// the provider answers for each of its rows' capability calls (`calls`, run here, on the
    /// engine's thread: the Rust provider is the engine's).
    pub fn index(&self, d: &IndexDelta, calls: &dyn Fn(&Session) -> RustCalls) {
        let answered: Vec<RustCalls> = d.sessions.iter().map(calls).collect();
        self.shared.put(|p| {
            if d.full {
                p.index.clear();
                p.calls.clear();
                p.primed = true;
            }
            for id in &d.removed {
                p.index.remove(id);
                p.calls.remove(id);
            }
            for (s, c) in d.sessions.iter().zip(answered) {
                p.index.insert(s.id.clone(), s.clone());
                p.calls.insert(s.id.clone(), c);
            }
            p.index_results += 1;
            p.index_changed |= !quiet(d);
        });
    }

    /// The Rust provider's raw live rows, and the process table they were read from (the
    /// processes the plugin's manifest matches only; the plugin gets their ancestors from the
    /// platform).
    pub fn live(&self, rows: &[LiveSession], procs: &[ProcInfo]) {
        let m = &self.entry.manifest;
        let procs: Vec<ProcInfo> = procs.iter().filter(|p| matches(m, p)).cloned().collect();
        let rows = rows.to_vec();
        self.shared.put(|p| p.live = Some((rows, procs)));
    }

    /// The config the engine builds the Rust provider again with: the plugin's provider is built
    /// with it too, and the Rust side isn't whole until the new provider's full scan.
    pub fn config(&self, cfg: &Config) {
        let cfg = cfg.clone();
        self.shared.put(|p| {
            p.config = Some(cfg);
            p.primed = false;
        });
    }
}

#[cfg(test)]
impl ShadowTee {
    /// Wait until the thread took what it was handed.
    fn wait_taken(&self) {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            {
                let p = self.shared.lock();
                if p.index_results == 0 && p.live.is_none() && p.config.is_none() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for ShadowTee {
    fn drop(&mut self) {
        self.shared.put(|p| p.gone = true);
    }
}

/// A tee and what it was handed, for the engine's tests: (index results, index rows, live reads
/// with their row and process counts, configs).
#[cfg(test)]
pub(crate) struct TestTee(Arc<Shared>);

#[cfg(test)]
impl TestTee {
    pub(crate) fn taken(&self) -> (u64, usize, Option<(usize, usize)>, bool) {
        let mut p = self.0.lock();
        let out = (
            p.index_results,
            p.index.len(),
            p.live.as_ref().map(|(r, procs)| (r.len(), procs.len())),
            p.config.is_some(),
        );
        p.index_results = 0;
        p.live = None;
        p.config = None;
        out
    }
}

#[cfg(test)]
pub(crate) fn test_tee(entry: Arc<PluginEntry>) -> (ShadowTee, TestTee) {
    let shared = Arc::new(Shared::default());
    let tee = ShadowTee {
        id: entry.manifest.id,
        entry,
        shared: Arc::clone(&shared),
    };
    (tee, TestTee(shared))
}

pub(crate) fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// Where the counts of the other arrangement are kept while `file` counts this one (P6 swap):
/// `<id>.<reader>-reader.json` beside it, for the side that read while they were counted.
pub fn aside_file(file: &Path, reader: ReaderSide) -> PathBuf {
    let side = match reader {
        ReaderSide::Plugin => "plugin",
        ReaderSide::Rust => "rust",
    };
    let stem = file
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    file.with_file_name(format!("{stem}.{side}-reader.json"))
}

/// The counts to go on from: the file's when they are for this plugin's hash and the same reader.
/// Counts of the other reader (the swap, or a rollback) are kept aside (`aside_file`), never
/// dropped, and taken up again when that side reads again with the same plugin; a file that
/// can't be read is set aside.
pub(crate) fn starting_counts(file: &Path, hash: &str, reader: ReaderSide) -> Counts {
    let read = |f: &Path| -> Option<Counts> {
        match std::fs::read(f) {
            Ok(bytes) => match serde_json::from_slice::<Counts>(&bytes) {
                Ok(c) => Some(c),
                Err(_) => {
                    let mut aside = f.as_os_str().to_owned();
                    aside.push(".unreadable");
                    let _ = std::fs::rename(f, PathBuf::from(aside));
                    None
                }
            },
            Err(_) => None,
        }
    };
    let mut had = read(file);
    if let Some(c) = had.as_ref().filter(|c| c.reader() != reader) {
        // Kept (renamed, so the comparison can't lose them half way); the other side's own
        // counts, if any, are taken up.
        if std::fs::rename(file, aside_file(file, c.reader())).is_ok() {
            let mine = aside_file(file, reader);
            had = read(&mine).filter(|c| c.reader() == reader);
            if had.is_some() && std::fs::rename(&mine, file).is_err() {
                had = None;
            }
        } else {
            had = None;
        }
    }
    had.filter(|c| c.hash == hash && c.reader() == reader)
        .unwrap_or_else(|| Counts {
            hash: hash.to_owned(),
            reader: Some(reader),
            since: now_ms(),
            ..Counts::default()
        })
}

/// Start shadowing provider `id` with the plugin `host` serves under the same id, counting into
/// `file`. The thread ends when the tee is dropped (the engine goes), writing the counts.
pub fn start(
    host: Arc<Host>,
    entry: Arc<PluginEntry>,
    cfg: &Config,
    platform: Arc<dyn Platform>,
    file: PathBuf,
) -> std::io::Result<ShadowTee> {
    let id = entry.manifest.id;
    let shared = Arc::new(Shared::default());
    let mut counts = starting_counts(&file, &entry.hash, ReaderSide::Rust);
    let mut run = Run {
        plugin: provider(&host, Arc::clone(&entry), cfg),
        cfg: cfg.clone(),
        stale: false,
        host,
        entry: Arc::clone(&entry),
        platform,
        rust_index: Vec::new(),
        rust_calls: BTreeMap::new(),
        plugin_index: BTreeMap::new(),
        prose_seen: BTreeMap::new(),
        manifest: manifest_differences(&entry.manifest),
        primed: (false, false),
        index_report: None,
        last_live: None,
        live_report: None,
    };
    let theirs = Arc::clone(&shared);
    std::thread::Builder::new()
        .name(format!("switchyard-shadow-{}", id.as_str()))
        .spawn(move || {
            let mut since_write = Instant::now();
            let mut started = Instant::now();
            let mut dirty = false;
            let mut was_on = true;
            loop {
                let (index, live, config, gone) = {
                    let mut p = theirs.lock();
                    while p.index_results == 0 && p.live.is_none() && p.config.is_none() && !p.gone
                    {
                        let (g, timeout) = theirs
                            .wake
                            .wait_timeout(p, WRITE_EVERY)
                            .unwrap_or_else(PoisonError::into_inner);
                        p = g;
                        if timeout.timed_out() {
                            break;
                        }
                    }
                    let index = (p.index_results > 0).then(|| {
                        let changed = std::mem::take(&mut p.index_changed);
                        p.index_results = 0;
                        // The rows are copied only when they changed.
                        let rows =
                            changed.then(|| (p.index.values().cloned().collect(), p.calls.clone()));
                        (p.primed, rows)
                    });
                    (index, p.live.take(), p.config.take(), p.gone)
                };
                // The plugin as the host has it now: turned off, nothing is counted; its files
                // changed, the counts start again for the new version.
                let now = run.host.entry(id.as_str());
                if let Some(e) = &now
                    && e.hash != counts.hash
                {
                    counts.run_ms += started.elapsed().as_millis() as u64;
                    started = Instant::now();
                    counts.updated = now_ms();
                    let _ = counts.write(&file);
                    counts = starting_counts(&file, &e.hash, ReaderSide::Rust);
                    run.stale = true;
                    dirty = true;
                }
                if let Some(cfg) = config {
                    run.cfg = cfg;
                    run.primed.0 = false;
                    run.stale = true;
                }
                // The Rust side's rows are kept whatever happens to the plugin's side (after the
                // config, so the new provider's full delta taken with it primes them).
                let indexed = index.is_some();
                let rust_changed = index
                    .map(|(primed, rows)| run.take_rust(primed, rows))
                    .unwrap_or(false);
                let had_live = live.is_some();
                if now.is_none() {
                    // Time with the plugin off isn't run time.
                    if was_on {
                        counts.run_ms += started.elapsed().as_millis() as u64;
                    }
                    started = Instant::now();
                }
                was_on = now.is_some();
                if now.is_some() {
                    // A panic here is a host bug: it's counted and the plugin's side starts over,
                    // rather than the counts stopping while they still read clean.
                    let pass = caught(|| {
                        if run.stale {
                            run.rebuild();
                        }
                        if indexed {
                            run.index(rust_changed, &mut counts);
                        }
                        if let Some((rows, procs)) = live {
                            run.live(rows, &procs, &mut counts);
                        }
                    });
                    if pass.is_err() {
                        counts.panics += 1;
                        run.stale = true;
                    }
                    dirty |= indexed || had_live || pass.is_err();
                }
                if gone || (dirty && since_write.elapsed() >= WRITE_EVERY) {
                    counts.run_ms += started.elapsed().as_millis() as u64;
                    started = Instant::now();
                    counts.updated = now_ms();
                    // A failed write keeps the counts for the next one.
                    let _ = counts.write(&file);
                    since_write = Instant::now();
                    dirty = false;
                }
                if gone {
                    return;
                }
            }
        })?;
    Ok(ShadowTee { id, entry, shared })
}

fn provider(host: &Arc<Host>, entry: Arc<PluginEntry>, cfg: &Config) -> PluginProvider {
    let mut p = PluginProvider::new(entry.manifest.id, Arc::clone(host), entry, cfg);
    // On its own thread: wait out the plugin's load rather than count it as a failure.
    p.load_wait = INIT_DEADLINE * 2;
    p
}

/// The shadow thread's state.
struct Run {
    plugin: PluginProvider,
    /// The config the plugin's provider is (or is to be) built with.
    cfg: Config,
    /// The plugin's provider is to be built again before its next pass.
    stale: bool,
    host: Arc<Host>,
    entry: Arc<PluginEntry>,
    platform: Arc<dyn Platform>,
    /// The Rust side's rows as last taken, and its answers for their capability calls.
    rust_index: Vec<Session>,
    rust_calls: BTreeMap<String, RustCalls>,
    plugin_index: BTreeMap<String, Session>,
    /// Sessions whose turns were compared, with their `last` then.
    prose_seen: BTreeMap<String, Option<i64>>,
    /// `manifest_differences` for the plugin's manifest the provider was built with.
    manifest: Vec<String>,
    /// Whether each side's index had its full scan.
    primed: (bool, bool),
    /// The last index comparison, while neither side changed since.
    index_report: Option<(ShadowReport, usize)>,
    /// The last live pass, normalized: (Rust rows, plugin rows).
    last_live: Option<(LiveRows, LiveRows)>,
    live_report: Option<(ShadowReport, usize)>,
}

pub(crate) type LiveRows = Vec<(Session, LiveStatus)>;

/// The Rust side's rows and its answers for their calls, as the thread takes them.
type RustRows = (Vec<Session>, BTreeMap<String, RustCalls>);

/// A resume command as a value to compare (`null`: none).
pub(crate) fn resume_json(r: Option<&ResumeCmd>) -> serde_json::Value {
    match r {
        None => serde_json::Value::Null,
        Some(r) => serde_json::json!({ "argv": r.argv, "cwd": r.cwd }),
    }
}

/// The fields of the plugin's manifest `m` that differ from the Rust provider's for the same id
/// (registry metadata, capabilities, program, default summary template and reply format, process
/// names, worktree dirs, `ext` labels): names only. Empty when no Rust provider has the id.
pub fn manifest_differences(m: &super::manifest::PluginManifest) -> Vec<String> {
    use std::collections::BTreeSet;
    let Some(r) = registry::manifest(m.id).filter(|r| !r.is_plugin()) else {
        return Vec::new();
    };
    let set = |v: Vec<String>| -> BTreeSet<String> { v.into_iter().collect() };
    let caps = |c: &[registry::Capability]| -> BTreeSet<String> {
        c.iter()
            .map(|c| serde_json::to_string(c).unwrap_or_default())
            .collect()
    };
    let mut procs: Vec<String> = m.processes.iter().map(|p| p.name.clone()).collect();
    procs.dedup();
    let checks: [(&str, bool); 10] = [
        ("name", r.name == m.name),
        ("tag", r.tag == m.tag),
        ("color", r.color.eq_ignore_ascii_case(&m.color)),
        (
            "capabilities",
            caps(r.capabilities) == caps(&m.capabilities),
        ),
        (
            "cli_program",
            r.cli_program == m.cli_program.as_deref().unwrap_or(""),
        ),
        (
            "summary_template",
            r.summary_template == m.summary_template(),
        ),
        ("summary_reply", r.summary_reply == m.summary_reply),
        (
            "processes",
            set(r.processes.iter().map(|p| (*p).to_owned()).collect()) == set(procs),
        ),
        (
            "worktree_dirs",
            set(r.worktree_dirs.iter().map(|d| (*d).to_owned()).collect())
                == set(m.worktree_dirs.clone()),
        ),
        (
            "ext_labels",
            r.ext_labels
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect::<BTreeMap<_, _>>()
                == m.ext_labels,
        ),
    ];
    checks
        .into_iter()
        .filter(|(_, same)| !same)
        .map(|(f, _)| f.to_owned())
        .collect()
}

pub(crate) fn quiet(d: &IndexDelta) -> bool {
    !d.full && d.sessions.is_empty() && d.removed.is_empty()
}

/// Live rows sorted by id, `status_since` left out.
pub(crate) fn normalized(rows: Vec<LiveSession>) -> LiveRows {
    let mut out: LiveRows = rows
        .into_iter()
        .map(|l| {
            (
                Session {
                    status_since: None,
                    ..l.session
                },
                l.status,
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.id.cmp(&b.0.id));
    out
}

pub(crate) fn live_report(r: &LiveRows, p: &LiveRows) -> ShadowReport {
    let sessions =
        |rows: &LiveRows| -> Vec<Session> { rows.iter().map(|(s, _)| s.clone()).collect() };
    let mut report = compare(&sessions(r), &sessions(p));
    let status: BTreeMap<&str, LiveStatus> = p.iter().map(|(s, st)| (s.id.as_str(), *st)).collect();
    let off: Vec<(LiveStatus, LiveStatus)> = r
        .iter()
        .filter_map(|(s, st)| {
            let p = status.get(s.id.as_str())?;
            (p != st).then_some((*st, *p))
        })
        .collect();
    let off_n = off.len();
    if off_n > 0 {
        let as_json = |st: LiveStatus| serde_json::to_value(st).unwrap_or_default();
        report.samples.insert(
            "status".into(),
            off.into_iter()
                .take(super::shadow::SAMPLES)
                .map(|(r, p)| super::shadow::Sample {
                    rust: as_json(r),
                    plugin: as_json(p),
                })
                .collect(),
        );
        let off = off_n;
        report.fields.insert("status".into(), off);
        // A row that differs only in its status counts as differing too.
        report.differ = report.differ.max(off);
    }
    report
}

impl Run {
    /// Build the plugin's provider again with `cfg` and the host's entry (with its settings) as
    /// they are now; its side starts over.
    fn rebuild(&mut self) {
        let entry = self
            .host
            .entry(self.entry.manifest.id.as_str())
            .unwrap_or_else(|| Arc::clone(&self.entry));
        self.entry = Arc::clone(&entry);
        self.stale = false;
        self.manifest = manifest_differences(&entry.manifest);
        self.plugin = provider(&self.host, entry, &self.cfg);
        self.plugin_index.clear();
        self.prose_seen.clear();
        self.primed.1 = false;
        self.index_report = None;
        self.last_live = None;
        self.live_report = None;
    }

    /// The Rust side of an index pass: `rows` when they changed since the last. Whether they did.
    fn take_rust(&mut self, primed: bool, rows: Option<RustRows>) -> bool {
        self.primed.0 = primed;
        match rows {
            Some((rows, calls)) => {
                self.rust_index = rows;
                self.rust_calls = calls;
                let ids = &self.rust_calls;
                self.prose_seen.retain(|id, _| ids.contains_key(id));
                self.index_report = None;
                true
            }
            None => false,
        }
    }

    /// One index pass of the plugin, compared when neither side changed.
    fn index(&mut self, rust_changed: bool, counts: &mut Counts) {
        let d = match self.plugin.index(Scan::Changed) {
            Ok(d) => d,
            Err(_) => {
                counts.plugin_errors += 1;
                self.index_report = None;
                return;
            }
        };
        counts.index.passes += 1;
        let plugin_changed = !quiet(&d);
        if d.full {
            self.plugin_index.clear();
            self.primed.1 = true;
        }
        for id in d.removed {
            self.plugin_index.remove(&id);
        }
        for s in d.sessions {
            self.plugin_index.insert(s.id.clone(), s);
        }
        if rust_changed || plugin_changed || !(self.primed.0 && self.primed.1) {
            self.index_report = None;
            return;
        }
        if self.index_report.is_none() {
            let p: Vec<Session> = self.plugin_index.values().cloned().collect();
            let calls = &self.rust_calls;
            let plugin = &self.plugin;
            let report = compare_with(
                &self.rust_index,
                &p,
                |s| Some(("resume", resume_json(calls.get(&s.id)?.resume.as_ref()))),
                |s| Some(("resume", resume_json(plugin.index_resume_cmd(s).as_ref()))),
            );
            self.index_report = Some((report, self.rust_index.len()));
        }
        if let Some((report, rows)) = &self.index_report {
            counts.index.add(report, *rows);
        }
        counts.manifest.clone_from(&self.manifest);
        self.sample_prose(counts);
    }

    /// Compare the turns of up to `PROSE_SAMPLE` sessions both sides index, newest first, that
    /// weren't compared since their `last` moved.
    fn sample_prose(&mut self, counts: &mut Counts) {
        let mut due: Vec<(&str, Option<i64>)> = self
            .rust_index
            .iter()
            .filter(|s| {
                self.plugin_index.contains_key(&s.id) && self.prose_seen.get(&s.id) != Some(&s.last)
            })
            .map(|s| (s.id.as_str(), s.last))
            .collect();
        due.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        let due: Vec<(String, Option<i64>)> = due
            .into_iter()
            .take(PROSE_SAMPLE)
            .map(|(id, last)| (id.to_owned(), last))
            .collect();
        for (id, last) in due {
            self.prose_seen.insert(id.clone(), last);
            let src = self.rust_calls.get(&id).and_then(|c| c.prose.clone());
            let rust = match src.as_ref().map(|s| s.read_tail(PROSE_LIMITS)) {
                None => ProseTail::default(),
                Some(Ok(t)) => t,
                Some(Err(_)) => {
                    counts.prose.rust_errors += 1;
                    continue;
                }
            };
            let plugin = match self.plugin.prose_for_shadow(&id) {
                Ok(all) => ProseTail::of(all, PROSE_LIMITS),
                Err(_) => {
                    counts.prose.plugin_errors += 1;
                    continue;
                }
            };
            counts.prose.checked += 1;
            // Turns only: the Rust reader counts a line too long to read in `total` (and skips it),
            // which a plugin's every-turn answer can't show. A mismatch is read again once on
            // both sides: a turn written between the two reads isn't a difference.
            let again = || {
                let r = src.as_ref().map(|s| s.read_tail(PROSE_LIMITS));
                let p = self.plugin.prose_for_shadow(&id);
                match (r, p) {
                    (None, Ok(p)) => Some(ProseTail::of(p, PROSE_LIMITS).entries.is_empty()),
                    (Some(Ok(r)), Ok(p)) => {
                        Some(r.entries == ProseTail::of(p, PROSE_LIMITS).entries)
                    }
                    _ => None,
                }
            };
            let differ = rust.entries != plugin.entries && again() != Some(true);
            counts.prose.differ += u64::from(differ);
        }
    }

    fn live(&mut self, rust: Vec<LiveSession>, procs: &[ProcInfo], counts: &mut Counts) {
        let plugin = match self.plugin.live(&*self.platform, procs) {
            Ok(rows) => rows,
            Err(_) => {
                counts.plugin_errors += 1;
                self.last_live = None;
                self.live_report = None;
                return;
            }
        };
        counts.live.passes += 1;
        if self.primed != (true, true) {
            // A live row the plugin hasn't indexed yet is filled from its own read, so live
            // passes are compared only once both sides' indexes are whole.
            self.last_live = None;
            self.live_report = None;
            return;
        }
        let now = (normalized(rust), normalized(plugin));
        if self.last_live.as_ref() != Some(&now) {
            self.last_live = Some(now);
            self.live_report = None;
            return;
        }
        let (r, p) = &now;
        let (report, rows) = self
            .live_report
            .get_or_insert_with(|| (live_report(r, p), r.len()));
        counts.live.add(report, *rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Paths;
    use crate::plugins::conformance::{Fixture, case_settings, read_json, stage, table_of};
    use crate::plugins::manifest::PluginManifest;
    use crate::plugins::testkit::{Tmp, deno, plugins_dir};
    use crate::providers::agy::Agy;

    /// The agy plugin shadowing the Rust reader over a fixture: settled passes compared, clean,
    /// and the counts kept across a restart.
    #[test]
    fn the_agy_shadow_counts_clean_settled_passes() {
        if deno().is_none() {
            return;
        }
        let t = Tmp::new("shadow-run");
        let staged = t.path().join("case");
        std::fs::create_dir_all(&staged).unwrap();
        let staged = std::fs::canonicalize(&staged).unwrap();
        stage(
            &plugins_dir().join("test/fixtures/agy/waiting-permission"),
            &staged,
            &staged,
        )
        .unwrap();
        let dir = std::fs::canonicalize(plugins_dir().join("first-party/agy")).unwrap();
        let m = PluginManifest::read(&dir, true).unwrap();
        let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
        let mut cfg = Config::defaults(&Paths {
            home: staged.clone(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        cfg.projects_root = staged.join("projects");
        cfg.agy_dir = staged.join("data");
        let settings = case_settings(&m, &staged).unwrap();
        cfg.plugin_mut(m.id).settings = settings.clone();
        let expected = read_json(&staged.join("expected.json")).unwrap();
        let table = table_of(&expected["runs"][0]["procs"]).unwrap();
        let procs = table.procs.clone();
        let fixture = Arc::new(Fixture::default());
        fixture.set(table);
        let host = Host::new(
            super::super::host::Runtime::find(t.path().join("rt")),
            Arc::clone(&fixture) as Arc<dyn Platform>,
            Arc::new(|_: &str| {}),
        );
        host.register(PluginEntry {
            manifest: m.clone(),
            dir,
            hash,
            settings,
        });
        let file = counts_file(&t.path().join("data"), m.id);
        let mut rust = Agy::new(&cfg);
        for round in 0..2 {
            let entry = host.entry(m.id.as_str()).unwrap();
            let tee = start(
                Arc::clone(&host),
                entry,
                &cfg,
                Arc::clone(&fixture) as Arc<dyn Platform>,
                file.clone(),
            )
            .unwrap();
            for pass in 0..3 {
                let scan = if round == 0 && pass == 0 {
                    Scan::Full
                } else {
                    Scan::Changed
                };
                // One pass each: the thread takes a result before the next comes.
                let d = rust.index(scan).unwrap();
                tee.index(&d, &|s| RustCalls {
                    resume: rust.resume_cmd(s),
                    prose: rust.prose_source(s),
                });
                tee.wait_taken();
                tee.live(&rust.live(&*fixture, &procs).unwrap(), &procs);
                tee.wait_taken();
            }
            drop(tee);
            let deadline = Instant::now() + Duration::from_secs(60);
            let c = loop {
                let c = Counts::read(&file).unwrap_or_default();
                if c.live.passes == 3 * (round + 1) || Instant::now() > deadline {
                    break c;
                }
                std::thread::sleep(Duration::from_millis(50));
            };
            assert_eq!(c.plugin_errors, 0, "{c:?}");
            assert_eq!(
                (c.index.passes, c.live.passes),
                (3 * (round + 1), 3 * (round + 1))
            );
            // The first pass of each run isn't settled (a full scan, no last live pass).
            assert_eq!(c.index.settled, 2 * (round + 1), "{c:?}");
            assert_eq!(c.live.settled, 2 * (round + 1), "{c:?}");
            assert!(c.index.clean() && c.live.clean(), "{c:?}");
            assert_eq!((c.index.most_rows, c.live.most_rows), (1, 1));
            let text = std::fs::read_to_string(&file).unwrap();
            assert!(!text.contains("556bfe30") && !text.contains(&*staged.to_string_lossy()));
            // A restart's rust provider is new: its first scan is full again.
            rust = Agy::new(&cfg);
        }
        host.shutdown();
    }

    /// The swap (and a rollback) keeps the other arrangement's counts aside, never drops them,
    /// and takes them up again when that side reads again with the same plugin.
    #[test]
    fn counts_of_the_other_reader_are_kept_aside() {
        let t = Tmp::new("counts-aside");
        let file = counts_file(t.path(), crate::providers::agy::ID);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        // Counts from before the swap: no `reader` key.
        let before =
            r#"{"hash": "h", "since": 1, "run_ms": 5, "index": {"passes": 9, "settled": 7}}"#;
        std::fs::write(&file, before).unwrap();
        let old = Counts::read(&file).unwrap();
        assert_eq!(old.reader(), ReaderSide::Rust);
        let swapped = starting_counts(&file, "h", ReaderSide::Plugin);
        assert_eq!(
            (swapped.index.passes, swapped.reader),
            (0, Some(ReaderSide::Plugin))
        );
        let aside = aside_file(&file, ReaderSide::Rust);
        assert!(
            aside.ends_with("agy.rust-reader.json"),
            "{}",
            aside.display()
        );
        assert_eq!(std::fs::read_to_string(&aside).unwrap(), before);
        assert!(!file.exists(), "nothing written until the thread writes");
        // The new counts written, then the rollback: they go aside and the old ones come back.
        let mut now = swapped;
        now.index.passes = 3;
        now.write(&file).unwrap();
        let back = starting_counts(&file, "h", ReaderSide::Rust);
        assert_eq!((back.index.passes, back.run_ms), (9, 5));
        assert!(!aside.exists());
        assert_eq!(
            Counts::read(&aside_file(&file, ReaderSide::Plugin))
                .unwrap()
                .index
                .passes,
            3
        );
        // Same reader, same hash: the file's counts go on.
        assert_eq!(
            starting_counts(&file, "h", ReaderSide::Rust).index.passes,
            9
        );
    }

    #[test]
    fn counts_say_nothing_but_counts() {
        let mut c = Counts {
            hash: "h".into(),
            since: 1_791_401_093_000,
            run_ms: 7_200_000,
            ..Counts::default()
        };
        let mut r = ShadowReport {
            both: 3,
            ..ShadowReport::default()
        };
        assert!(c.summary().starts_with("no settled passes yet"));
        let failing = Counts {
            rust_errors: 2,
            ..c.clone()
        };
        assert!(failing.summary().starts_with("FAILING"));
        c.index.add(&r, 3);
        assert!(
            c.summary().starts_with("clean over 2.0 h"),
            "{}",
            c.summary()
        );
        r.differ = 1;
        r.fields.insert("title".into(), 1);
        c.live.add(&r, 1);
        assert!(c.summary().starts_with("DIFFERS"));
        assert!(c.summary().contains("fields: title 1"), "{}", c.summary());
        assert_eq!((c.index.most_rows, c.live.settled), (3, 1));
    }
}
