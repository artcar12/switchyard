//! The continuous shadow (plugin design §14 P3): a first-party plugin in `State::Shadow` runs in
//! the app next to the Rust provider for the same agent, and its rows are compared with the Rust
//! provider's, never shown or stored. The engine tees the Rust provider's raw index deltas and
//! live rows (with the processes the plugin's manifest matches) to a thread through a bounded
//! queue (a full queue drops the message, counted); the thread runs the plugin's `index` and
//! `live` on each, so at the engine's cadence.
//!
//! Only settled passes are compared, so a change one side saw a moment before the other isn't a
//! difference: an index pass where neither side's delta changed anything, and a live pass where
//! neither side's rows changed since the last. `status_since` is left out of live rows (each side
//! says when it first saw the status). The counts, and nothing else (no id, path or value), go to
//! `<app data dir>/shadow/<id>.json`, written at most every `WRITE_EVERY` and when the engine
//! goes; they add up across app runs until the plugin's code changes (its permission hash),
//! which starts them again. `switchyard doctor` prints them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, SyncSender, TrySendError, sync_channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::host::{Host, INIT_DEADLINE, PluginEntry};
use super::provider::{PluginProvider, matches};
use super::shadow::{ShadowReport, compare};
use crate::model::{Config, LiveSession, LiveStatus, ProviderId, Session};
use crate::platform::{Platform, ProcInfo};
use crate::providers::{IndexDelta, Scan, SessionProvider};

/// The folder under the app data dir the counts go in.
pub const SHADOW_DIR: &str = "shadow";

/// Messages the queue holds before the engine's tee drops one.
const QUEUE: usize = 32;

/// How often the counts are written at most.
const WRITE_EVERY: Duration = Duration::from_secs(30);

/// The counts file for plugin `id`.
pub fn counts_file(data_dir: &Path, id: ProviderId) -> PathBuf {
    data_dir
        .join(SHADOW_DIR)
        .join(format!("{}.json", id.as_str()))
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
}

impl KindCounts {
    fn add(&mut self, r: &ShadowReport, rows: usize) {
        self.settled += 1;
        self.differ += u64::from(!r.clean());
        self.only_rust += r.only_rust as u64;
        self.only_plugin += r.only_plugin as u64;
        self.duplicates += r.duplicates as u64;
        for (k, n) in &r.fields {
            *self.fields.entry(k.clone()).or_default() += *n as u64;
        }
        self.most_rows = self.most_rows.max(rows as u64);
    }

    pub fn clean(&self) -> bool {
        self.differ == 0
    }
}

/// What the shadow found so far, as counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Counts {
    /// The plugin's permission hash the counts are for.
    pub hash: String,
    /// When counting started and last wrote, epoch ms.
    pub since: i64,
    pub updated: i64,
    /// How long the shadow has run, over app runs, in ms.
    pub run_ms: u64,
    pub index: KindCounts,
    pub live: KindCounts,
    /// Plugin calls that failed (a pass not run).
    pub plugin_errors: u64,
    /// Messages the engine dropped because the queue was full.
    pub dropped: u64,
}

impl Counts {
    /// The counts in `file`, if it holds any.
    pub fn read(file: &Path) -> Option<Counts> {
        serde_json::from_slice(&std::fs::read(file).ok()?).ok()
    }

    fn write(&self, file: &Path) -> std::io::Result<()> {
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut tmp = file.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, serde_json::to_vec_pretty(self).unwrap_or_default())?;
        std::fs::rename(&tmp, file)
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
            )
        };
        format!(
            "{} over {hours:.1} h run since {}: index {}; live {}; plugin errors {}, dropped {}",
            if self.index.clean() && self.live.clean() {
                "clean"
            } else {
                "DIFFERS"
            },
            crate::classify::utc_time(self.since),
            kind(&self.index),
            kind(&self.live),
            self.plugin_errors,
            self.dropped
        )
    }
}

pub(crate) enum Msg {
    Index(IndexDelta),
    Live(Vec<LiveSession>, Vec<ProcInfo>),
}

/// The engine's end: hands the Rust provider's results to the shadow thread, never waiting.
pub struct ShadowTee {
    id: ProviderId,
    entry: Arc<PluginEntry>,
    tx: SyncSender<Msg>,
    dropped: Arc<AtomicU64>,
}

impl ShadowTee {
    /// The provider it shadows.
    pub fn id(&self) -> ProviderId {
        self.id
    }

    /// A raw index delta of the Rust provider (before the engine finishes its rows).
    pub fn index(&self, d: &IndexDelta) {
        self.send(Msg::Index(d.clone()));
    }

    /// The Rust provider's raw live rows, and the process table they were read from (the
    /// processes the plugin's manifest matches only; the plugin gets their ancestors from the
    /// platform).
    pub fn live(&self, rows: &[LiveSession], procs: &[ProcInfo]) {
        let m = &self.entry.manifest;
        let procs = procs.iter().filter(|p| matches(m, p)).cloned().collect();
        self.send(Msg::Live(rows.to_vec(), procs));
    }

    fn send(&self, m: Msg) {
        match self.tx.try_send(m) {
            Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            Err(TrySendError::Full(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

/// A tee whose messages the test reads, for the engine's tests.
#[cfg(test)]
pub(crate) fn test_tee(entry: Arc<PluginEntry>) -> (ShadowTee, std::sync::mpsc::Receiver<Msg>) {
    let (tx, rx) = sync_channel(QUEUE);
    let tee = ShadowTee {
        id: entry.manifest.id,
        entry,
        tx,
        dropped: Arc::new(AtomicU64::new(0)),
    };
    (tee, rx)
}

#[cfg(test)]
impl Msg {
    /// ("index", rows, removed) or ("live", rows, processes).
    pub(crate) fn describe(&self) -> (&'static str, usize, usize) {
        match self {
            Msg::Index(d) => ("index", d.sessions.len(), d.removed.len()),
            Msg::Live(rows, procs) => ("live", rows.len(), procs.len()),
        }
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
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
    let (tx, rx) = sync_channel(QUEUE);
    let dropped = Arc::new(AtomicU64::new(0));
    let mut plugin = PluginProvider::new(id, Arc::clone(&host), Arc::clone(&entry), cfg);
    // On its own thread: wait out the plugin's load rather than count it as a failure.
    plugin.load_wait = INIT_DEADLINE * 2;
    let mut counts = Counts::read(&file)
        .filter(|c| c.hash == entry.hash)
        .unwrap_or_else(|| Counts {
            hash: entry.hash.clone(),
            since: now_ms(),
            ..Counts::default()
        });
    let shared = Arc::clone(&dropped);
    std::thread::Builder::new()
        .name(format!("switchyard-shadow-{}", id.as_str()))
        .spawn(move || {
            let mut run = Run {
                plugin,
                platform,
                rust_index: BTreeMap::new(),
                plugin_index: BTreeMap::new(),
                primed: (false, false),
                last_live: None,
            };
            let mut since_write = Instant::now();
            let mut started = Instant::now();
            let mut dirty = false;
            loop {
                let got = rx.recv_timeout(WRITE_EVERY);
                let gone = matches!(got, Err(RecvTimeoutError::Disconnected));
                if let Ok(m) = got {
                    run.handle(m, &mut counts);
                    dirty = true;
                }
                if gone || (dirty && since_write.elapsed() >= WRITE_EVERY) {
                    counts.run_ms += started.elapsed().as_millis() as u64;
                    started = Instant::now();
                    counts.dropped += shared.swap(0, Ordering::Relaxed);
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
    Ok(ShadowTee {
        id,
        entry,
        tx,
        dropped,
    })
}

/// The shadow thread's state.
struct Run {
    plugin: PluginProvider,
    platform: Arc<dyn Platform>,
    rust_index: BTreeMap<String, Session>,
    plugin_index: BTreeMap<String, Session>,
    /// Whether each side's index had its full scan.
    primed: (bool, bool),
    /// The last live pass, normalized: (Rust rows, plugin rows).
    last_live: Option<(LiveRows, LiveRows)>,
}

type LiveRows = Vec<(Session, LiveStatus)>;

fn apply(index: &mut BTreeMap<String, Session>, d: IndexDelta) {
    if d.full {
        index.clear();
    }
    for id in d.removed {
        index.remove(&id);
    }
    for s in d.sessions {
        index.insert(s.id.clone(), s);
    }
}

fn quiet(d: &IndexDelta) -> bool {
    !d.full && d.sessions.is_empty() && d.removed.is_empty()
}

/// Live rows sorted by id, `status_since` left out.
fn normalized(rows: Vec<LiveSession>) -> LiveRows {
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

impl Run {
    fn handle(&mut self, m: Msg, counts: &mut Counts) {
        match m {
            Msg::Index(rust) => {
                let rust_quiet = quiet(&rust);
                self.primed.0 |= rust.full;
                apply(&mut self.rust_index, rust);
                let plugin = match self.plugin.index(Scan::Changed) {
                    Ok(d) => d,
                    Err(_) => {
                        counts.plugin_errors += 1;
                        return;
                    }
                };
                counts.index.passes += 1;
                let plugin_quiet = quiet(&plugin);
                self.primed.1 |= plugin.full;
                apply(&mut self.plugin_index, plugin);
                if self.primed.0 && self.primed.1 && rust_quiet && plugin_quiet {
                    let r: Vec<Session> = self.rust_index.values().cloned().collect();
                    let p: Vec<Session> = self.plugin_index.values().cloned().collect();
                    counts.index.add(&compare(&r, &p), r.len());
                }
            }
            Msg::Live(rust, procs) => {
                let plugin = match self.plugin.live(&*self.platform, &procs) {
                    Ok(rows) => rows,
                    Err(_) => {
                        counts.plugin_errors += 1;
                        self.last_live = None;
                        return;
                    }
                };
                counts.live.passes += 1;
                let now = (normalized(rust), normalized(plugin));
                let settled = self.last_live.as_ref() == Some(&now);
                if settled {
                    let (r, p) = &now;
                    let sessions = |rows: &LiveRows| -> Vec<Session> {
                        rows.iter().map(|(s, _)| s.clone()).collect()
                    };
                    let mut report = compare(&sessions(r), &sessions(p));
                    let status: BTreeMap<&str, LiveStatus> =
                        p.iter().map(|(s, st)| (s.id.as_str(), *st)).collect();
                    let off = r
                        .iter()
                        .filter(|(s, st)| status.get(s.id.as_str()).is_some_and(|p| p != st))
                        .count();
                    if off > 0 {
                        report.fields.insert("status".into(), off);
                        // A row that differs only in its status counts as differing too.
                        report.differ = report.differ.max(off);
                    }
                    counts.live.add(&report, r.len());
                }
                self.last_live = Some(now);
            }
        }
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
                tee.index(&rust.index(scan).unwrap());
                tee.live(&rust.live(&*fixture, &procs).unwrap(), &procs);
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
