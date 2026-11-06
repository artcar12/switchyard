//! The engine's provider for a first-party agent its plugin reads (P6 swap, SY-44.7.2; plugin
//! design §14 P6).
//!
//! [`build`] decides per agent: the plugin reads when the registry lists it as a reader
//! (`plugins::active::load`: first-party, Deno found, the plugin not blocked) and the config
//! doesn't roll back (`plugins.<id>.reader: "rust"`). Then the slot is a [`Paired`]: the plugin's
//! rows, live reads, `status_since` and records are the slot's, so they are what the engine
//! serves and the store gets, and the Rust reader runs beside it in the same index job (on a
//! thread of its own, waited on at most `RUST_GRACE` once the plugin's pass is done, so a slow or
//! hung Rust reader never holds back the plugin's rows) and the same live tick, its
//! rows going only to the reversed shadow (`shadow_pair`). The calls that serve a row's
//! capabilities (`resume_cmd`, `prose_source`, `owner`, `prose`) are the Rust reader's, as before
//! P6, and the plugin's where the Rust reader has none or panics; `record` (an archive's file) is
//! the Rust reader's only, as plugins have none (`plugins::serve` archives through the plugin).
//! `plugins::serve` puts the plugin's answers over them while `capabilities_from_plugin` is on
//! (its default while the plugin reads), and they are the fallback when a plugin call fails. With
//! `reader: "plugin"` and `shadow: false` the plugin reads alone, with nothing to fall back to. Otherwise (the rollback, no Deno, a blocked plugin) the
//! Rust reader reads, as before P6.

use std::collections::{BTreeSet, HashMap};
#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError, RwLock, Weak};

use super::provider::PluginProvider;
use super::shadow_pair::{self, PairTee};
use super::shadow_run::RustCalls;
use super::trust::{rust_reads, shadow_on};
use crate::engine::caught;
use crate::model::{Config, LiveSession, ProviderId, Session};
use crate::platform::{Platform, ProcInfo};
use crate::providers::registry::{self, Manifest};
use crate::providers::{
    IndexJob, IndexResult, LiveSince, Owner, ProseEntry, ProseSource, ProviderError, ResumeCmd,
    Scan, SessionProvider,
};

/// The ids a paired slot's Rust reader holds (its last applied index; `None` until its first
/// full pass applies, which keeps every row): what the search index keeps while the plugin reads
/// (`rust_has`). Every live paired slot of an agent counts (an old one still serving while a
/// rebuilt one reads its first pass); weak, so a slot dropped (a rollback, a failed build, a
/// rebuild done) stops keeping anything.
type RustIds = Arc<RwLock<Option<BTreeSet<String>>>>;
type Published = HashMap<ProviderId, Vec<Weak<RwLock<Option<BTreeSet<String>>>>>>;
static RUST_IDS: RwLock<Option<Published>> = RwLock::new(None);

/// How long a paired index job waits for the Rust reader once the plugin's pass is done: a slow
/// or hung Rust shadow never holds back the plugin's rows longer. A late Rust pass is dropped
/// (counted as a Rust error, its next pass full), and none starts while it still runs.
#[cfg(not(test))]
const RUST_GRACE: std::time::Duration = std::time::Duration::from_secs(10);
#[cfg(test)]
const RUST_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// Whether the Rust reader beside agent `provider`'s plugin holds session `id` (AC #5 of
/// SY-44.7.2): the search index doesn't drop a row the plugin doesn't find while the Rust shadow
/// still does, so the swap erases nothing; `doctor` counts such rows as `only rust`. False when
/// no paired slot reads `provider` (the reader's rows are then the whole truth, as before P6);
/// true for every id while a paired slot's Rust reader hasn't applied a full pass yet.
pub fn rust_has(provider: ProviderId, id: &str) -> bool {
    let live: Vec<RustIds> = RUST_IDS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()
        .and_then(|m| m.get(&provider))
        .map(|v| v.iter().filter_map(Weak::upgrade).collect())
        .unwrap_or_default();
    live.iter().any(|s| {
        s.read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_none_or(|ids| ids.contains(id))
    })
}

/// Add `ids` to the sets `rust_has` reads for `provider`.
fn publish(provider: ProviderId, ids: &RustIds) {
    let mut m = RUST_IDS.write().unwrap_or_else(PoisonError::into_inner);
    let v = m
        .get_or_insert_with(HashMap::new)
        .entry(provider)
        .or_default();
    v.retain(|w| w.strong_count() > 0);
    v.push(Arc::downgrade(ids));
}

/// Whether the plugin reads agent `m` under `cfg` (see the module docs).
pub fn plugin_reads(m: &Manifest, cfg: &Config) -> bool {
    !m.is_plugin() && registry::plugin_reads(m.id) && !rust_reads(cfg, m.id)
}

/// The engine's provider for `m` under `cfg` (`engine::build_providers`).
pub fn build(m: &Manifest, cfg: &Config) -> Box<dyn SessionProvider> {
    if !plugin_reads(m, cfg) {
        return m.build(cfg);
    }
    let Some((host, entry)) = super::active::serving(m.id) else {
        return m.build(cfg);
    };
    let plugin = PluginProvider::new(m.id, host, entry, cfg);
    if !shadow_on(cfg, m.id) {
        return Box::new(plugin);
    }
    Box::new(Paired::new(plugin, m.build(cfg)))
}

/// A first-party agent read by its plugin, with its Rust reader beside it (see the module docs).
pub struct Paired {
    plugin: PluginProvider,
    rust: Box<dyn SessionProvider>,
    /// The tee to hand both sides to; `None`: the one attached for the agent, if any.
    tee: Option<Arc<PairTee>>,
    /// The Rust reader's ids, for `rust_has`.
    rust_ids: RustIds,
    /// A Rust index job is running (maybe late, after its pass was dropped).
    rust_busy: Arc<std::sync::atomic::AtomicBool>,
    /// No pass applied yet: the attached tee still holds an older slot's rows.
    fresh: bool,
    /// The plugin's last pass failed: its next one is full, so the shadow, which compares only
    /// once both sides' rows are whole, settles again.
    plugin_full_due: bool,
    /// The Rust reader's last pass failed: its next one is full, so its rows are whole again
    /// (the engine sees the plugin's pass succeed, so it asks for no full scan) and the shadow
    /// settles again.
    rust_full_due: bool,
}

/// A `Paired` index job's result: the plugin's, and the Rust reader's or its panic.
struct PairResult {
    plugin: IndexResult,
    rust: Result<IndexResult, String>,
}

impl Paired {
    pub fn new(plugin: PluginProvider, rust: Box<dyn SessionProvider>) -> Paired {
        let rust_ids = RustIds::default();
        publish(plugin.provider(), &rust_ids);
        Paired {
            plugin,
            rust,
            tee: None,
            rust_ids,
            rust_busy: Arc::default(),
            fresh: true,
            plugin_full_due: false,
            rust_full_due: false,
        }
    }

    /// `new`, handing both sides to `tee` rather than to the agent's attached one (tests).
    #[doc(hidden)]
    pub fn with_tee(
        plugin: PluginProvider,
        rust: Box<dyn SessionProvider>,
        tee: Arc<PairTee>,
    ) -> Paired {
        Paired {
            tee: Some(tee),
            ..Paired::new(plugin, rust)
        }
    }

    fn tee(&self) -> Option<Arc<PairTee>> {
        self.tee
            .clone()
            .or_else(|| shadow_pair::tee(self.plugin.provider()))
    }
}

fn panic_text(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panicked".to_owned())
}

/// The paths of `changed` under one of `roots` (`None` stays `None`: not known).
fn under(changed: Option<&Vec<PathBuf>>, roots: Option<&[PathBuf]>) -> Option<Vec<PathBuf>> {
    let changed = changed?;
    let Some(roots) = roots else {
        return Some(changed.clone());
    };
    Some(
        changed
            .iter()
            .filter(|c| roots.iter().any(|r| c.starts_with(r) || r.starts_with(c)))
            .cloned()
            .collect(),
    )
}

impl SessionProvider for Paired {
    fn provider(&self) -> ProviderId {
        self.plugin.provider()
    }

    fn reads_through_plugin(&self) -> bool {
        true
    }

    fn live_since(&self) -> LiveSince {
        self.plugin.live_since()
    }

    fn adopt_live_since(&mut self, since: LiveSince) {
        self.plugin.adopt_live_since(since);
    }

    fn live(
        &mut self,
        platform: &dyn Platform,
        procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        let rows = self.plugin.live(platform, procs);
        // The Rust reader's live state serves the capability calls too, so it reads every tick.
        let rust = &mut self.rust;
        let theirs = caught(|| rust.live(platform, procs))
            .unwrap_or_else(|p| Err(ProviderError::Panicked(panic_text(&*p))));
        if let Some(t) = self.tee() {
            match &rows {
                Ok(p) => t.live(theirs.as_deref().ok(), p),
                Err(_) => t.plugin_failed(),
            }
        }
        rows
    }

    fn live_needs_procs(&self) -> bool {
        self.plugin.live_needs_procs() || self.rust.live_needs_procs()
    }

    fn watch_roots(&self) -> Option<Vec<PathBuf>> {
        let mut roots = self.plugin.watch_roots()?;
        for r in self.rust.watch_roots()? {
            if !roots.contains(&r) {
                roots.push(r);
            }
        }
        Some(roots)
    }

    fn index_changed(&mut self, changed: Option<Vec<PathBuf>>) {
        let (p, r) = (self.plugin.watch_roots(), self.rust.watch_roots());
        self.plugin
            .index_changed(under(changed.as_ref(), p.as_deref()));
        self.rust
            .index_changed(under(changed.as_ref(), r.as_deref()));
    }

    fn index_job(&mut self, scan: Scan) -> IndexJob {
        let plugin = self
            .plugin
            .index_job(if std::mem::take(&mut self.plugin_full_due) {
                Scan::Full
            } else {
                scan
            });
        use std::sync::atomic::Ordering;
        // A Rust job still running (late) starts no other; its pass is then a failed one.
        let busy = Arc::clone(&self.rust_busy);
        let rust = (!busy.swap(true, Ordering::SeqCst)).then(|| {
            self.rust
                .index_job(if std::mem::take(&mut self.rust_full_due) {
                    Scan::Full
                } else {
                    scan
                })
        });
        Box::new(move || {
            let (tx, rx) = std::sync::mpsc::channel();
            let theirs = rust.map(|job| {
                let busy = Arc::clone(&busy);
                std::thread::Builder::new()
                    .name("switchyard-index-rust-shadow".into())
                    .spawn(move || {
                        let r = caught(job).map_err(|p| panic_text(&*p));
                        busy.store(false, Ordering::SeqCst);
                        let _ = tx.send(r);
                    })
            });
            let plugin = plugin();
            let rust = match theirs {
                None => Err("the Rust reader's last index is still running".to_owned()),
                Some(Err(e)) => {
                    busy.store(false, Ordering::SeqCst);
                    Err(format!("no thread for the Rust reader's index: {e}"))
                }
                Some(Ok(_)) => rx.recv_timeout(RUST_GRACE).unwrap_or_else(|_| {
                    Err("the Rust reader's index was late; its pass is dropped".to_owned())
                }),
            };
            Box::new(PairResult { plugin, rust }) as IndexResult
        })
    }

    fn apply_index(
        &mut self,
        result: IndexResult,
    ) -> Result<crate::providers::IndexDelta, ProviderError> {
        let r = result
            .downcast::<PairResult>()
            .map_err(|_| ProviderError::Format("index result from another provider".into()))?;
        let plugin = self.plugin.apply_index(r.plugin);
        let rust = match r.rust {
            Ok(x) => {
                let theirs = &mut self.rust;
                caught(|| theirs.apply_index(x))
                    .unwrap_or_else(|p| Err(ProviderError::Panicked(panic_text(&*p))))
            }
            Err(p) => Err(ProviderError::Panicked(p)),
        };
        // A failed Rust pass keeps the ids it had (as the engine keeps a failed reader's rows).
        self.rust_full_due |= rust.is_err();
        self.plugin_full_due |= plugin.is_err();
        if let Ok(d) = &rust {
            let mut ids = self
                .rust_ids
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if d.full {
                *ids = Some(BTreeSet::new());
            }
            // Before the first full pass every row is kept (`None`).
            if let Some(ids) = ids.as_mut() {
                for r in &d.removed {
                    ids.remove(r);
                }
                ids.extend(d.sessions.iter().map(|s| s.id.clone()));
            }
        }
        if let Some(t) = self.tee() {
            if std::mem::take(&mut self.fresh) {
                t.restart();
            }
            let (rp, pp) = (&self.rust, &self.plugin);
            let rust_side = rust.as_ref().ok().map(|d| {
                let calls = d
                    .sessions
                    .iter()
                    .map(|s| RustCalls {
                        resume: caught(|| rp.resume_cmd(s)).ok().flatten(),
                        prose: caught(|| rp.prose_source(s)).ok().flatten(),
                    })
                    .collect();
                (d, calls)
            });
            let plugin_side = plugin.as_ref().ok().map(|d| {
                let resume = d.sessions.iter().map(|s| pp.resume_cmd(s)).collect();
                (d, resume)
            });
            t.index(rust_side, plugin_side);
        }
        plugin
    }

    fn index_faults(&self) -> Vec<String> {
        self.plugin.index_faults()
    }

    /// The Rust reader's, else (it has none) the plugin's: a capability (see the module docs).
    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        match caught(|| self.rust.prose(id)) {
            Ok(Ok(p)) if !p.is_empty() => Ok(p),
            _ => self.plugin.prose(id),
        }
    }

    fn prose_source(&self, of: &Session) -> Option<ProseSource> {
        caught(|| self.rust.prose_source(of))
            .ok()
            .flatten()
            .or_else(|| self.plugin.prose_source(of))
    }

    fn owner(&self, of: &Session, procs: &[ProcInfo]) -> Option<Owner> {
        self.owners(&[of], procs).pop().flatten()
    }

    fn owners(&self, of: &[&Session], procs: &[ProcInfo]) -> Vec<Option<Owner>> {
        // A Rust reader that panics leaves every row to the plugin.
        let mut out = caught(|| self.rust.owners(of, procs)).unwrap_or_default();
        let missing: Vec<usize> = (0..of.len())
            .filter(|&i| out.get(i).is_none_or(Option::is_none))
            .collect();
        if missing.is_empty() {
            return out;
        }
        out.resize(of.len(), None);
        let asked: Vec<&Session> = missing.iter().map(|&i| of[i]).collect();
        for (i, o) in missing.into_iter().zip(self.plugin.owners(&asked, procs)) {
            out[i] = o;
        }
        out
    }

    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        caught(|| self.rust.resume_cmd(s))
            .ok()
            .flatten()
            .or_else(|| self.plugin.resume_cmd(s))
    }

    fn record(&self, of: &Session) -> Option<PathBuf> {
        caught(|| self.rust.record(of)).ok().flatten()
    }

    fn live_keeps_record(&self, live: &Session) -> bool {
        self.plugin.live_keeps_record(live)
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;
    use crate::model::Paths;
    use crate::plugins::conformance::{Fixture, case_settings, read_json, stage, table_of};
    use crate::plugins::host::{Host, PluginEntry};
    use crate::plugins::manifest::PluginManifest;
    use crate::plugins::shadow_run::{Counts, counts_file};
    use crate::plugins::testkit::{Tmp, deno, plugins_dir};
    use crate::providers::agy::Agy;
    use crate::providers::{IndexDelta, ProseEntry};

    /// A Rust side that panics on every read, keeping the scans it was asked for.
    #[derive(Default)]
    struct Boom(Arc<std::sync::Mutex<Vec<Scan>>>);

    impl SessionProvider for Boom {
        fn provider(&self) -> ProviderId {
            crate::providers::agy::ID
        }
        fn live(
            &mut self,
            _: &dyn Platform,
            _: &[ProcInfo],
        ) -> Result<Vec<LiveSession>, ProviderError> {
            panic!("boom");
        }
        fn index_job(&mut self, scan: Scan) -> IndexJob {
            self.0.lock().unwrap().push(scan);
            Box::new(|| panic!("boom"))
        }
        fn apply_index(&mut self, _: IndexResult) -> Result<IndexDelta, ProviderError> {
            panic!("boom");
        }
        fn prose(&self, _: &str) -> Result<Vec<ProseEntry>, ProviderError> {
            Ok(Vec::new())
        }
        fn owner(&self, _: &Session, _: &[ProcInfo]) -> Option<Owner> {
            None
        }
    }

    struct Case {
        _t: Tmp,
        cfg: Config,
        host: Arc<Host>,
        fixture: Arc<Fixture>,
        procs: Vec<ProcInfo>,
        file: PathBuf,
    }

    /// The agy plugin over the `waiting-permission` fixture, with a host on its process table.
    fn case(tag: &str) -> Case {
        let t = Tmp::new(tag);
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
            crate::plugins::host::Runtime::find(t.path().join("rt")),
            Arc::clone(&fixture) as Arc<dyn Platform>,
            Arc::new(|_: &str| {}),
        );
        host.register(PluginEntry {
            manifest: m,
            dir,
            hash,
            settings,
        });
        let file = counts_file(&t.path().join("data"), crate::providers::agy::ID);
        Case {
            _t: t,
            cfg,
            host,
            fixture,
            procs,
            file,
        }
    }

    fn plugin(c: &Case) -> PluginProvider {
        let entry = c.host.entry("agy").unwrap();
        let mut p = PluginProvider::new(entry.manifest.id, Arc::clone(&c.host), entry, &c.cfg);
        p.load_wait = crate::plugins::host::INIT_DEADLINE * 2;
        p
    }

    fn counts(file: &Path, done: impl Fn(&Counts) -> bool) -> Counts {
        let deadline = Instant::now() + Duration::from_secs(60);
        loop {
            let c = Counts::read(file).unwrap_or_default();
            if done(&c) || Instant::now() > deadline {
                return c;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// The paired slot serves the plugin's rows and hands both sides to the reversed shadow,
    /// which compares them clean over the fixture (the Rust reader reads the same files).
    #[test]
    fn the_paired_slot_serves_the_plugin_and_shadows_it_with_the_rust_reader() {
        if deno().is_none() {
            return;
        }
        let c = case("paired");
        let entry = c.host.entry("agy").unwrap();
        let tee = Arc::new(shadow_pair::start(Arc::clone(&c.host), entry, c.file.clone()).unwrap());
        let mut slot = Paired::with_tee(plugin(&c), Box::new(Agy::new(&c.cfg)), Arc::clone(&tee));
        assert!(slot.reads_through_plugin());
        let mut alone = plugin(&c);
        for pass in 0..3 {
            let scan = if pass == 0 { Scan::Full } else { Scan::Changed };
            let d = slot.index(scan).unwrap();
            let own = alone.index(scan).unwrap();
            // The slot's delta is the plugin's.
            assert_eq!(d.sessions, own.sessions, "pass {pass}");
            assert_eq!((d.full, d.removed.len()), (own.full, own.removed.len()));
            tee.wait_taken();
            let rows = slot.live(&*c.fixture, &c.procs).unwrap();
            assert_eq!(rows.len(), 1);
            tee.wait_taken();
        }
        // A slot being built (a rebuild) keeps the serving slot's Rust ids until its first pass.
        let session = alone.index(Scan::Full).unwrap().sessions[0].id.clone();
        assert!(rust_has(crate::providers::agy::ID, &session));
        let mut next = Paired::with_tee(plugin(&c), Box::new(Agy::new(&c.cfg)), Arc::clone(&tee));
        assert!(rust_has(crate::providers::agy::ID, &session));
        drop(slot);
        // Until its first full Rust pass a slot keeps every row.
        assert!(rust_has(crate::providers::agy::ID, "not-a-session"));
        next.index(Scan::Full).unwrap();
        tee.wait_taken();
        let slot = next;
        assert!(rust_has(crate::providers::agy::ID, &session));
        // Capabilities: the Rust reader's answers first.
        let row = alone.index(Scan::Full).unwrap().sessions.remove(0);
        assert_eq!(slot.resume_cmd(&row), Agy::new(&c.cfg).resume_cmd(&row));
        assert!(
            slot.prose_source(&row)
                .is_some_and(|p| !p.path.as_os_str().is_empty())
        );
        drop(slot);
        drop(tee);
        let got = counts(&c.file, |c| c.live.passes == 3);
        assert_eq!(got.reader, Some(crate::model::ReaderSide::Plugin));
        // Three passes of the first slot, one of the rebuilt one (a full pass, not settled).
        assert_eq!((got.index.passes, got.live.passes), (4, 3), "{got:?}");
        assert_eq!((got.index.settled, got.live.settled), (2, 2), "{got:?}");
        assert!(got.index.clean() && got.live.clean(), "{got:?}");
        assert_eq!((got.plugin_errors, got.rust_errors, got.panics), (0, 0, 0));
        assert_eq!(got.headline(), "clean");
        c.host.shutdown();
    }

    /// A Rust reader that panics never stops the plugin's rows: it is counted as a Rust error.
    #[test]
    fn a_failing_rust_reader_leaves_the_plugin_serving() {
        if deno().is_none() {
            return;
        }
        let c = case("paired-boom");
        let entry = c.host.entry("agy").unwrap();
        let tee = Arc::new(shadow_pair::start(Arc::clone(&c.host), entry, c.file.clone()).unwrap());
        let boom = Boom::default();
        let scans = Arc::clone(&boom.0);
        let mut slot = Paired::with_tee(plugin(&c), Box::new(boom), Arc::clone(&tee));
        assert_eq!(slot.index(Scan::Full).unwrap().sessions.len(), 1);
        tee.wait_taken();
        // A failed Rust pass makes its next one full, whatever the engine asks for.
        assert!(slot.index(Scan::Changed).is_ok());
        tee.wait_taken();
        assert_eq!(*scans.lock().unwrap(), [Scan::Full, Scan::Full]);
        assert_eq!(slot.live(&*c.fixture, &c.procs).unwrap().len(), 1);
        tee.wait_taken();
        drop(slot);
        drop(tee);
        let got = counts(&c.file, |c| c.rust_errors >= 3);
        assert_eq!(got.rust_errors, 3, "{got:?}");
        assert_eq!((got.plugin_errors, got.index.settled), (0, 0), "{got:?}");
        c.host.shutdown();
    }

    /// A Rust side whose index takes 3 s.
    struct Slow;

    impl SessionProvider for Slow {
        fn provider(&self) -> ProviderId {
            crate::providers::agy::ID
        }
        fn live(
            &mut self,
            _: &dyn Platform,
            _: &[ProcInfo],
        ) -> Result<Vec<LiveSession>, ProviderError> {
            Ok(Vec::new())
        }
        fn index_job(&mut self, _: Scan) -> IndexJob {
            Box::new(|| {
                std::thread::sleep(Duration::from_secs(3));
                panic!("slow")
            })
        }
        fn apply_index(&mut self, _: IndexResult) -> Result<IndexDelta, ProviderError> {
            Err(ProviderError::Format("slow".into()))
        }
        fn prose(&self, _: &str) -> Result<Vec<ProseEntry>, ProviderError> {
            Ok(Vec::new())
        }
        fn owner(&self, _: &Session, _: &[ProcInfo]) -> Option<Owner> {
            None
        }
    }

    #[test]
    fn a_slow_rust_reader_never_holds_back_the_plugin_s_rows() {
        if deno().is_none() {
            return;
        }
        let c = case("paired-slow");
        let entry = c.host.entry("agy").unwrap();
        let tee = Arc::new(shadow_pair::start(Arc::clone(&c.host), entry, c.file.clone()).unwrap());
        let mut slot = Paired::with_tee(plugin(&c), Box::new(Slow), Arc::clone(&tee));
        let t0 = Instant::now();
        assert_eq!(slot.index(Scan::Full).unwrap().sessions.len(), 1);
        // Its pass waited out the grace only, and the next starts no second Rust job.
        assert!(slot.index(Scan::Changed).is_ok());
        assert!(
            t0.elapsed() < Duration::from_millis(2500),
            "{:?}",
            t0.elapsed()
        );
        drop(slot);
        drop(tee);
        let got = counts(&c.file, |c| c.rust_errors >= 2);
        assert_eq!(got.rust_errors, 2, "{got:?}");
        c.host.shutdown();
    }

    #[test]
    fn changes_go_to_the_side_whose_roots_they_are_under() {
        let roots = [PathBuf::from("/a"), PathBuf::from("/b/c")];
        let changed = vec![
            PathBuf::from("/a/x"),
            PathBuf::from("/b"),
            PathBuf::from("/d/y"),
        ];
        assert_eq!(
            under(Some(&changed), Some(&roots)),
            Some(vec![PathBuf::from("/a/x"), PathBuf::from("/b")])
        );
        assert_eq!(under(None, Some(&roots)), None);
        assert_eq!(under(Some(&changed), None), Some(changed.clone()));
    }
}
