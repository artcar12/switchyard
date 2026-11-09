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
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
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
    IndexDelta, IndexJob, IndexResult, LiveSince, Owner, ProseEntry, ProseSource, ProviderError,
    ResumeCmd, Scan, SessionProvider,
};

/// The ids a paired slot's Rust reader holds (its last applied index; `None` until its first
/// full pass applies, which keeps every row): what the search index keeps while the plugin reads
/// (`rust_has`). Every live paired slot of an agent counts (an old one still serving while a
/// rebuilt one reads its first pass); weak, so a slot dropped (a rollback, a failed build, a
/// rebuild done) stops keeping anything.
type RustIds = Arc<RwLock<Option<BTreeSet<String>>>>;
type Published = HashMap<ProviderId, Vec<Weak<RwLock<Option<BTreeSet<String>>>>>>;
#[cfg(not(test))]
static RUST_IDS: RwLock<Option<Published>> = RwLock::new(None);

/// `f` on the published sets: process-wide, or per thread in this crate's unit tests (which run
/// in parallel; a paired slot and the search sync it guards are driven on the test's thread).
fn published<R>(f: impl FnOnce(&mut Published) -> R) -> R {
    #[cfg(not(test))]
    {
        f(RUST_IDS
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .get_or_insert_with(HashMap::new))
    }
    #[cfg(test)]
    {
        thread_local!(static RUST_IDS: std::cell::RefCell<Published> = Default::default());
        RUST_IDS.with(|m| f(&mut m.borrow_mut()))
    }
}

/// How long a paired index job waits for the Rust reader once the plugin's pass is done: a slow
/// or hung Rust shadow never holds back the plugin's rows longer. A late Rust pass is kept and
/// applied at the first pass after it ends (its scan state is in it), and no other Rust pass
/// starts before then.
#[cfg(not(test))]
const RUST_GRACE: std::time::Duration = std::time::Duration::from_secs(10);
#[cfg(test)]
const RUST_GRACE: std::time::Duration = std::time::Duration::from_millis(500);

/// Whether the Rust reader beside agent `provider`'s plugin holds session `id` (AC #5 of
/// SY-44.7.2): the search index doesn't drop a row the plugin doesn't find while the Rust shadow
/// still does, so the swap erases nothing; `doctor` counts such rows as `only rust`. False when
/// no paired slot reads `provider` (the reader's rows are then the whole truth, as before P6);
/// true for every id while a paired slot's Rust reader hasn't applied a full pass yet (however
/// long it fails or runs late: as before the swap, an agent not read whole prunes nothing).
/// True too while the agent's paired slots are all gone with none installed since (an engine
/// restart): the search thread may still sync a snapshot from before it. The engine installing
/// providers (`settle`) ends that for an agent it gave no paired slot.
pub fn rust_has(provider: ProviderId, id: &str) -> bool {
    let Some(live): Option<Vec<RustIds>> = published(|m| {
        m.get(&provider)
            .map(|v| v.iter().filter_map(Weak::upgrade).collect())
    }) else {
        return false;
    };
    if live.is_empty() {
        return true;
    }
    live.iter().any(|s| {
        s.read()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .is_none_or(|ids| ids.contains(id))
    })
}

/// Add `ids` to the sets `rust_has` reads for `provider`.
fn publish(provider: ProviderId, ids: &RustIds) {
    published(|m| {
        let v = m.entry(provider).or_default();
        v.retain(|w| w.strong_count() > 0);
        v.push(Arc::downgrade(ids));
    });
}

/// The engine has installed its providers (at its start, or a rebuild's end, once the replaced
/// ones are dropped): an agent with no paired slot left is read without a Rust shadow, so its
/// reader's rows are the whole truth for `rust_has` again. Not at build time: a rebuild builds
/// on another thread while the old paired slot still serves.
pub fn settle() {
    published(|m| m.retain(|_, v| v.iter().any(|w| w.strong_count() > 0)));
}

/// Whether the plugin reads agent `m` under `cfg` (see the module docs).
pub fn plugin_reads(m: &Manifest, cfg: &Config) -> bool {
    !m.is_plugin() && registry::plugin_reads(m.id) && !rust_reads(cfg, m.id)
}

/// The engine's provider for `m` under `cfg` (`engine::build_providers`).
pub fn build(m: &Manifest, cfg: &Config) -> Box<dyn SessionProvider> {
    let serving = plugin_reads(m, cfg)
        .then(|| super::active::serving(m.id))
        .flatten();
    let Some((host, entry)) = serving else {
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
    /// A Rust index pass that was late: applied at the first pass after it ends; and since when.
    late: Option<Receiver<Result<IndexResult, String>>>,
    /// The scan the last Rust job started with: a `Scan::Live` pass the reader calls full (a
    /// first pass) reads only the live sessions, so it doesn't make the Rust ids whole.
    rust_scan: Scan,
    /// Which side's rows the slot serves (`pick`).
    serving: Serving,
    /// No pass applied yet: the attached tee still holds an older slot's rows.
    fresh: bool,
    /// The plugin's last pass failed: its next one is full, so the shadow, which compares only
    /// once both sides' rows are whole, settles again.
    plugin_full_due: bool,
    /// The Rust reader's last pass failed: its next one is full, so its rows are whole again
    /// (the engine sees the plugin's pass succeed, so it asks for no full scan) and the shadow
    /// settles again.
    rust_full_due: bool,
    /// The plugin's errors while the Rust reader's rows stand in for its own (`pick`), by call:
    /// the slot's fault though the call succeeded (`covered_fault`).
    index_fault: Option<String>,
    live_fault: Option<String>,
}

/// A `Paired` index job's result: the plugin's, and the Rust reader's or its panic.
struct PairResult {
    /// The plugin's result, or the message of its panic.
    plugin: Result<IndexResult, String>,
    rust: RustPass,
}

/// The Rust side of a paired index job.
enum RustPass {
    /// Its result, or the message of its panic.
    Done(Result<IndexResult, String>),
    /// Still running at the grace's end: its result comes on this.
    Late(Receiver<Result<IndexResult, String>>),
    /// Not started: an earlier late one hadn't been applied.
    Waiting,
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
            late: None,
            rust_scan: Scan::Full,
            serving: Serving::default(),
            fresh: true,
            plugin_full_due: false,
            rust_full_due: false,
            index_fault: None,
            live_fault: None,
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

/// Which side's rows a paired slot serves.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct Serving {
    /// The plugin has applied a pass: its rows are served from then on (a failed pass keeps them,
    /// as for any reader).
    plugin_read: bool,
    /// The plugin hasn't, and the Rust reader's rows are served meanwhile.
    rust: bool,
}

/// The delta a paired slot returns: the plugin's, except that until the plugin's first
/// successful pass, while its passes fail, the Rust reader's (from its first full one), so an
/// agent whose plugin can't read at all shows the Rust reader's rows rather than none. The
/// plugin's first successful pass is full (a failed pass makes the next one full), so it
/// replaces them.
fn pick(
    s: &mut Serving,
    plugin: Result<IndexDelta, ProviderError>,
    rust: Option<Result<IndexDelta, ProviderError>>,
) -> Result<IndexDelta, ProviderError> {
    if plugin.is_ok() {
        *s = Serving {
            plugin_read: true,
            rust: false,
        };
        return plugin;
    }
    if !s.plugin_read
        && let Some(Ok(d)) = rust
        && (d.full || s.rust)
    {
        s.rust = true;
        return Ok(d);
    }
    plugin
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

    fn plugin_read(&self) -> bool {
        self.serving.plugin_read
    }

    /// A rebuilt slot whose engine rows are the plugin's keeps them through a failing plugin
    /// (as any reader's are kept) rather than falling back to the Rust reader's (`pick`).
    fn adopt_plugin_read(&mut self, read: bool) {
        self.serving.plugin_read |= read;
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
        // As for the index (`pick`): until the plugin has read once, a failing plugin leaves
        // the Rust reader's live rows served.
        // The plugin's error stays the slot's fault (`covered_fault`) while they stand in.
        self.live_fault = None;
        match rows {
            Err(e) if !self.serving.plugin_read => match theirs {
                Ok(t) => {
                    self.live_fault = Some(e.to_string());
                    Ok(t)
                }
                Err(_) => Err(e),
            },
            rows => rows,
        }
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
        // The flag is cleared only once the job is made: a panic making it keeps the next full.
        let plugin = self.plugin.index_job(if self.plugin_full_due {
            Scan::Full
        } else {
            scan
        });
        self.plugin_full_due = false;
        // A late Rust pass not applied yet holds the Rust reader's scan state: none starts, and a
        // full scan asked for meanwhile is the Rust reader's next one.
        self.rust_full_due |= self.late.is_some() && scan == Scan::Full;
        let rust = self.late.is_none().then(|| {
            self.rust_scan = if std::mem::take(&mut self.rust_full_due) {
                Scan::Full
            } else {
                scan
            };
            let rust = &mut self.rust;
            let scan = self.rust_scan;
            // A panic building the job is a failed Rust pass, not the slot's: the plugin reads on.
            caught(|| rust.index_job(scan)).map_err(|p| panic_text(&*p))
        });
        Box::new(move || {
            let theirs = rust.map(|job| {
                let job = job?;
                let (tx, rx) = mpsc::channel();
                let spawned = std::thread::Builder::new()
                    .name("switchyard-index-rust-shadow".into())
                    .spawn(move || {
                        let _ = tx.send(caught(job).map_err(|p| panic_text(&*p)));
                    });
                Ok((spawned, rx))
            });
            let plugin = caught(plugin).map_err(|p| panic_text(&*p));
            let rust = match theirs {
                None => RustPass::Waiting,
                Some(Err(p)) => RustPass::Done(Err(p)),
                Some(Ok((Err(e), _))) => {
                    RustPass::Done(Err(format!("no thread for the Rust reader's index: {e}")))
                }
                Some(Ok((Ok(_), rx))) => match rx.recv_timeout(RUST_GRACE) {
                    Ok(r) => RustPass::Done(r),
                    Err(RecvTimeoutError::Timeout) => RustPass::Late(rx),
                    Err(RecvTimeoutError::Disconnected) => {
                        RustPass::Done(Err("the Rust reader's index was lost".to_owned()))
                    }
                },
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
        // A panic applying the plugin's pass still applies the Rust reader's (its scan state is
        // in it).
        let PairResult {
            plugin: mine_result,
            rust: rust_pass,
        } = *r;
        let mine = &mut self.plugin;
        let plugin = match mine_result {
            Ok(x) => caught(|| mine.apply_index(x))
                .unwrap_or_else(|p| Err(ProviderError::Panicked(panic_text(&*p)))),
            Err(p) => Err(ProviderError::Panicked(p)),
        };
        // The Rust pass to apply now, if one ended: this job's, or a late one's.
        let ended = match rust_pass {
            RustPass::Done(x) => Some(x),
            RustPass::Late(rx) => {
                self.late = Some(rx);
                None
            }
            RustPass::Waiting => match self.late.take().map(|rx| (rx.try_recv(), rx)) {
                Some((Ok(x), _)) => Some(x),
                Some((Err(TryRecvError::Empty), rx)) => {
                    self.late = Some(rx);
                    None
                }
                Some((Err(TryRecvError::Disconnected), _)) | None => {
                    Some(Err("the Rust reader's late index was lost".to_owned()))
                }
            },
        };
        let rust = ended.map(|x| match x {
            Ok(x) => {
                let theirs = &mut self.rust;
                caught(|| theirs.apply_index(x))
                    .unwrap_or_else(|p| Err(ProviderError::Panicked(panic_text(&*p))))
            }
            Err(p) => Err(ProviderError::Panicked(p)),
        });
        self.plugin_full_due |= plugin.is_err();
        if let Some(rust) = &rust {
            // A failed Rust pass keeps the ids it had (as the engine keeps a failed reader's
            // rows), and its next pass is full.
            self.rust_full_due |= rust.is_err();
            let mut ids = self
                .rust_ids
                .write()
                .unwrap_or_else(PoisonError::into_inner);
            if let Ok(d) = rust {
                if d.full && self.rust_scan == Scan::Live {
                    // A reader's first pass says it's full, but a live one reads only the live
                    // sessions: the next pass is full, and makes the ids whole.
                    self.rust_full_due = true;
                } else if d.full {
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
        }
        if let Some(t) = self.tee() {
            if std::mem::take(&mut self.fresh) {
                t.restart();
            }
            let (rp, pp) = (&self.rust, &self.plugin);
            let plugin_side = plugin.as_ref().ok().map(|d| {
                let resume = d.sessions.iter().map(|s| pp.index_resume_cmd(s)).collect();
                (d, resume)
            });
            if let Some(rust_now) = &rust {
                let rust_side = rust_now.as_ref().ok().map(|d| {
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
                t.index(rust_side, plugin_side);
            } else {
                t.index_pending(plugin_side);
            }
        }
        let plugin_error = plugin.as_ref().err().map(ToString::to_string);
        // A live Rust pass that says it's full (a reader's first) holds only the live sessions:
        // never served as the agent's whole index.
        let rust = if self.rust_scan == Scan::Live {
            rust.map(|r| {
                r.map(|mut d| {
                    d.full = false;
                    d
                })
            })
        } else {
            rust
        };
        let out = pick(&mut self.serving, plugin, rust);
        // The plugin's error stays the slot's fault (`covered_fault`) while the Rust rows stand in.
        self.index_fault = plugin_error.filter(|_| out.is_ok());
        out
    }

    fn index_faults(&self) -> Vec<String> {
        self.plugin.index_faults()
    }

    fn covered_fault(&self) -> Option<String> {
        let calls = [("index", &self.index_fault), ("live", &self.live_fault)];
        let failed: Vec<String> = calls
            .iter()
            .filter_map(|(call, e)| e.as_ref().map(|e| format!("{call}: {e}")))
            .collect();
        (!failed.is_empty()).then(|| {
            format!(
                "the plugin failed, so the built-in Rust reader's rows are served until it reads: {}",
                failed.join("; ")
            )
        })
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
    use crate::plugins::testkit::{Tmp, control, deno, plugins_dir};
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
            assert_eq!(slot.covered_fault(), None);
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
        // A Rust reader that never reads keeps every row, however often it fails: as before the
        // swap, an agent not read whole prunes nothing.
        for _ in 2..5 {
            assert!(slot.index(Scan::Changed).is_ok());
            tee.wait_taken();
        }
        assert!(rust_has(crate::providers::agy::ID, "not-a-session"));
        assert_eq!(slot.live(&*c.fixture, &c.procs).unwrap().len(), 1);
        tee.wait_taken();
        drop(slot);
        drop(tee);
        let got = counts(&c.file, |c| c.rust_errors >= 6);
        assert_eq!(got.rust_errors, 6, "{got:?}");
        assert_eq!((got.plugin_errors, got.index.settled), (0, 0), "{got:?}");
        c.host.shutdown();
    }

    /// A Rust side whose index runs until the test opens its gate (then fails), counting its
    /// jobs.
    struct Slow(
        Arc<std::sync::atomic::AtomicUsize>,
        Arc<std::sync::Mutex<Option<mpsc::Receiver<()>>>>,
    );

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
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let gate = self.1.lock().unwrap().take();
            Box::new(move || {
                if let Some(g) = gate {
                    let _ = g.recv();
                }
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
        let jobs = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (open, gate) = mpsc::channel();
        let slow = Slow(
            Arc::clone(&jobs),
            Arc::new(std::sync::Mutex::new(Some(gate))),
        );
        let mut slot = Paired::with_tee(plugin(&c), Box::new(slow), Arc::clone(&tee));
        // The Rust job runs until the gate opens: the plugin's rows come anyway, after the grace.
        assert_eq!(slot.index(Scan::Full).unwrap().sessions.len(), 1);
        assert!(slot.late.is_some());
        // The next pass starts no second Rust job and isn't a failure; a full scan asked for
        // meanwhile is the Rust reader's next one.
        assert!(slot.index(Scan::Full).is_ok());
        assert!(slot.late.is_some() && slot.rust_full_due);
        // Until it's done every row is kept.
        assert!(rust_has(crate::providers::agy::ID, "not-a-session"));
        open.send(()).unwrap();
        // The late pass is applied (here a failure) at a pass after it ends.
        let deadline = Instant::now() + Duration::from_secs(30);
        while slot.late.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            assert!(slot.index(Scan::Changed).is_ok());
        }
        assert!(slot.late.is_none());
        tee.wait_taken();
        assert_eq!(jobs.load(std::sync::atomic::Ordering::SeqCst), 1);
        drop(slot);
        drop(tee);
        let got = counts(&c.file, |c| c.rust_errors >= 1);
        assert_eq!((got.rust_errors, got.plugin_errors), (1, 0), "{got:?}");
        c.host.shutdown();
    }

    /// A Rust side that finds nothing, whose first pass says it's full (as the readers' do),
    /// keeping the scans it was asked for.
    #[derive(Default)]
    struct First(Arc<std::sync::Mutex<Vec<Scan>>>);

    impl SessionProvider for First {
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
        fn index_job(&mut self, scan: Scan) -> IndexJob {
            let mut scans = self.0.lock().unwrap();
            scans.push(scan);
            let full = scans.len() == 1 || scan == Scan::Full;
            Box::new(move || Box::new(full) as IndexResult)
        }
        fn apply_index(&mut self, r: IndexResult) -> Result<IndexDelta, ProviderError> {
            Ok(IndexDelta {
                full: *r.downcast::<bool>().unwrap(),
                sessions: Vec::new(),
                removed: Vec::new(),
            })
        }
        fn prose(&self, _: &str) -> Result<Vec<ProseEntry>, ProviderError> {
            Ok(Vec::new())
        }
        fn owner(&self, _: &Session, _: &[ProcInfo]) -> Option<Owner> {
            None
        }
    }

    #[test]
    fn a_live_scan_is_not_the_rust_reader_s_first_full_pass() {
        if deno().is_none() {
            return;
        }
        let c = case("paired-live-first");
        let first = First::default();
        let scans = Arc::clone(&first.0);
        let mut slot = Paired::new(plugin(&c), Box::new(first));
        // The engine's first pass is a live one: a reader's first pass says it's full, but a
        // live one reads only the live sessions, so every row is still kept.
        assert!(slot.index(Scan::Live).is_ok());
        assert!(rust_has(crate::providers::agy::ID, "not-a-session"));
        // The Rust reader's next pass is full, whatever the engine asks for, and makes its ids
        // whole.
        assert!(slot.index(Scan::Changed).is_ok());
        assert_eq!(*scans.lock().unwrap(), [Scan::Live, Scan::Full]);
        assert!(!rust_has(crate::providers::agy::ID, "not-a-session"));
        drop(slot);
        c.host.shutdown();
    }

    #[test]
    fn until_the_plugin_reads_once_a_failing_plugin_leaves_the_rust_rows_served() {
        let fail = || Err(ProviderError::Format("no".into()));
        let delta = |full, n: usize| IndexDelta {
            full,
            sessions: Vec::new(),
            removed: vec!["x".to_owned(); n],
        };
        let mut s = Serving::default();
        // The plugin fails from the start: the Rust reader's rows, from its first full pass.
        assert!(pick(&mut s, fail(), Some(Ok(delta(false, 1)))).is_err());
        assert!(pick(&mut s, fail(), None).is_err());
        assert_eq!(
            pick(&mut s, fail(), Some(Ok(delta(true, 0)))).ok(),
            Some(delta(true, 0))
        );
        assert_eq!(
            pick(&mut s, fail(), Some(Ok(delta(false, 2)))).ok(),
            Some(delta(false, 2))
        );
        // The plugin reads: its rows from then on, a later failure included.
        assert_eq!(
            pick(&mut s, Ok(delta(true, 3)), Some(Ok(delta(false, 0)))).ok(),
            Some(delta(true, 3))
        );
        assert!(pick(&mut s, fail(), Some(Ok(delta(true, 0)))).is_err());
    }

    #[test]
    fn a_plugin_that_never_read_leaves_the_rust_rows_served() {
        if deno().is_none() {
            return;
        }
        let c = case("paired-no-plugin");
        // A host with no runtime: every plugin call fails.
        let entry = c.host.entry("agy").unwrap();
        let none = Host::new(
            Err("no runtime".into()),
            Arc::clone(&c.fixture) as Arc<dyn Platform>,
            Arc::new(|_: &str| {}),
        );
        none.register(PluginEntry {
            manifest: entry.manifest.clone(),
            dir: entry.dir.clone(),
            hash: entry.hash.clone(),
            settings: entry.settings.clone(),
        });
        let failing = || {
            PluginProvider::new(
                entry.manifest.id,
                Arc::clone(&none),
                none.entry("agy").unwrap(),
                &c.cfg,
            )
        };
        let mut slot = Paired::new(failing(), Box::new(Agy::new(&c.cfg)));
        // Index and live rows are the Rust reader's, and the plugin's failure stays the slot's
        // fault.
        assert_eq!(slot.index(Scan::Full).unwrap().sessions.len(), 1);
        let fault = slot.covered_fault().expect("the plugin's index failure");
        assert!(
            fault.contains("index: ") && !fault.contains("live: "),
            "{fault}"
        );
        assert_eq!(slot.live(&*c.fixture, &c.procs).unwrap().len(), 1);
        let fault = slot.covered_fault().expect("the plugin's failures");
        assert!(
            fault.contains("index: ") && fault.contains("live: "),
            "{fault}"
        );
        assert!(!slot.plugin_read());
        // A slot rebuilt over the plugin's rows keeps them through a failing plugin, as any
        // reader's are kept: no Rust rows replace them.
        let mut rebuilt = Paired::new(failing(), Box::new(Agy::new(&c.cfg)));
        rebuilt.adopt_plugin_read(true);
        assert!(rebuilt.index(Scan::Full).is_err());
        assert!(rebuilt.live(&*c.fixture, &c.procs).is_err());
        assert_eq!(rebuilt.covered_fault(), None);
        // The engine's first pass is live: the Rust reader's, though it says it's full, holds
        // only the live sessions and isn't served as the whole index; its next pass is full and
        // is.
        let mut primed = Paired::new(failing(), Box::new(Agy::new(&c.cfg)));
        assert!(primed.index(Scan::Live).is_err());
        assert_eq!(primed.index(Scan::Changed).unwrap().sessions.len(), 1);
    }

    #[test]
    fn a_gone_paired_slot_keeps_every_row_until_a_build_that_isn_t_paired() {
        let agy = crate::providers::agy::ID;
        // Never paired: the reader's rows are the whole truth.
        assert!(!rust_has(agy, "a"));
        let ids = RustIds::default();
        publish(agy, &ids);
        *ids.write().unwrap() = Some(BTreeSet::from(["a".to_owned()]));
        assert!(rust_has(agy, "a") && !rust_has(agy, "b"));
        // The slot gone (an engine restart): a snapshot from before it may still be synced.
        drop(ids);
        assert!(rust_has(agy, "b"));
        // Providers installed with no paired slot for it end that.
        settle();
        assert!(!rust_has(agy, "b"));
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

    /// The Rust side for `sy_test`: another provider of the same plugin reading the same files,
    /// with a stateless resume as the Rust readers' (`kind` and the row alone), whose index jobs
    /// wait while the test holds `gate` (a late Rust pass).
    struct Mirror {
        inner: PluginProvider,
        gate: Arc<std::sync::Mutex<Option<mpsc::Receiver<()>>>>,
    }

    impl SessionProvider for Mirror {
        fn provider(&self) -> ProviderId {
            self.inner.provider()
        }
        fn live(
            &mut self,
            platform: &dyn Platform,
            procs: &[ProcInfo],
        ) -> Result<Vec<LiveSession>, ProviderError> {
            self.inner.live(platform, procs)
        }
        fn index_job(&mut self, scan: Scan) -> IndexJob {
            let gate = self.gate.lock().unwrap().take();
            let job = self.inner.index_job(scan);
            Box::new(move || {
                if let Some(g) = gate {
                    let _ = g.recv();
                }
                job()
            })
        }
        fn apply_index(&mut self, r: IndexResult) -> Result<IndexDelta, ProviderError> {
            self.inner.apply_index(r)
        }
        fn prose(&self, _: &str) -> Result<Vec<ProseEntry>, ProviderError> {
            Ok(Vec::new())
        }
        fn owner(&self, _: &Session, _: &[ProcInfo]) -> Option<Owner> {
            None
        }
        fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
            (s.kind == crate::model::SessionKind::Cli).then_some(())?;
            crate::providers::resume_in_cwd(
                s,
                vec!["sy-test-agent".into(), "--resume".into(), s.id.clone()],
            )
        }
    }

    struct SyCase {
        data: Tmp,
        host: Arc<Host>,
        tee: Arc<PairTee>,
        file: PathBuf,
        gate: Arc<std::sync::Mutex<Option<mpsc::Receiver<()>>>>,
        slot: Paired,
    }

    /// `sy_test` paired with its `Mirror`, over session `a` (a CLI session) and no live rows.
    fn sy_case(tag: &str) -> SyCase {
        let data = Tmp::new(tag);
        data.write(
            "sessions/a.json",
            &serde_json::json!({"id": "a", "kind": "cli", "cwd": "/work/a", "title": "one"})
                .to_string(),
        );
        data.write("live.json", "[]");
        let (host, _) = crate::plugins::testkit::host(data.path());
        let mut cfg = Config::defaults(&Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        cfg.projects_root = data.path().join("projects");
        let e = crate::plugins::testkit::entry("sy_test", data.path());
        let id = e.manifest.id;
        cfg.plugin_mut(id).settings = e.settings.clone();
        host.register(e);
        let provider = || {
            let mut p =
                PluginProvider::new(id, Arc::clone(&host), host.entry("sy_test").unwrap(), &cfg);
            p.load_wait = crate::plugins::host::INIT_DEADLINE * 2;
            p
        };
        let file = counts_file(&data.path().join("counts"), id);
        let entry = host.entry("sy_test").unwrap();
        let tee = Arc::new(shadow_pair::start(Arc::clone(&host), entry, file.clone()).unwrap());
        let gate = Arc::new(std::sync::Mutex::new(None));
        let mirror = Mirror {
            inner: provider(),
            gate: Arc::clone(&gate),
        };
        let slot = Paired::with_tee(provider(), Box::new(mirror), Arc::clone(&tee));
        SyCase {
            data,
            host,
            tee,
            file,
            gate,
            slot,
        }
    }

    impl SyCase {
        /// An index pass of the slot, `only` the rows the plugin reports (`None`: a full pass).
        fn index(&mut self, only: Option<&[&str]>) {
            match only {
                Some(ids) => control(self.data.path(), serde_json::json!({ "only": ids })),
                None => control(self.data.path(), serde_json::json!({})),
            }
            let scan = if only.is_some() {
                Scan::Changed
            } else {
                Scan::Full
            };
            self.slot.index(scan).unwrap();
            self.tee.wait_taken();
        }

        fn live(&mut self) {
            self.slot.live(&crate::platform::native(), &[]).unwrap();
            self.tee.wait_taken();
        }

        /// The counts once the tee is gone.
        fn finish(self) -> Counts {
            let SyCase {
                data,
                host,
                tee,
                file,
                slot,
                ..
            } = self;
            drop(slot);
            drop(tee);
            let got = counts(&file, |c| c.updated > 0);
            host.shutdown();
            drop(data);
            got
        }
    }

    /// SY-44.9: the Claude shadow found `resume` differing on settled index passes. A row
    /// indexed as a CLI session and then as a desktop one (its record appeared) kept the CLI
    /// resume on the plugin's side, as did a desktop row a CLI process once ran; the Rust
    /// reader's resume is the row's alone. Both sides now answer for the row as indexed.
    #[test]
    fn the_shadow_compares_the_resume_of_each_side_s_row_as_indexed() {
        if deno().is_none() {
            return;
        }
        let mut c = sy_case("paired-resume");
        c.index(None);
        c.index(Some(&[]));
        // The row becomes a desktop one.
        c.data.write(
            "sessions/a.json",
            r#"{"id": "a", "kind": "code", "cwd": "/work/a", "title": "one"}"#,
        );
        c.index(Some(&["a"]));
        c.index(Some(&[]));
        // A CLI process on it, then the row again (it grew).
        c.data.write(
            "live.json",
            r#"[{"id": "a", "status": "busy", "overlay": false, "kind": "cli"}]"#,
        );
        c.live();
        c.index(Some(&["a"]));
        c.index(Some(&[]));
        let got = c.finish();
        assert_eq!(got.index.passes, 6, "{got:?}");
        assert_eq!(got.index.settled, 3, "{got:?}");
        assert!(got.index.clean(), "{got:?}");
    }

    /// SY-44.9: each side lays its live rows over its own index, so while the Rust reader's
    /// pass is late its live rows are an older index's. A session whose index rows differ is
    /// left out of the tick (it differs by when each side's index read), the others are still
    /// compared; once both indexes hold the same rows, it is compared again.
    #[test]
    fn live_rows_over_indexes_read_at_different_times_are_not_compared() {
        if deno().is_none() {
            return;
        }
        let mut c = sy_case("paired-live-skew");
        c.data.write(
            "sessions/b.json",
            r#"{"id": "b", "kind": "cli", "cwd": "/work/b", "title": "b"}"#,
        );
        c.data.write(
            "live.json",
            r#"[{"id": "a", "status": "busy"}, {"id": "b", "status": "idle"}]"#,
        );
        c.index(None);
        c.index(Some(&[]));
        // Two equal ticks over the same index rows: compared.
        c.live();
        c.live();
        // The row changes; the Rust pass that reads it is late.
        c.data.write(
            "sessions/a.json",
            r#"{"id": "a", "kind": "cli", "cwd": "/work/a", "title": "two"}"#,
        );
        let (open, gate) = mpsc::channel();
        *c.gate.lock().unwrap() = Some(gate);
        c.index(Some(&["a"]));
        assert!(c.slot.late.is_some());
        // The plugin's live row of `a` has the new title, the Rust reader's the old: `a` is left
        // out, `b` is still compared.
        c.live();
        c.live();
        c.live();
        open.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(30);
        while c.slot.late.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
            c.index(Some(&[]));
        }
        assert!(c.slot.late.is_none());
        c.index(Some(&[]));
        c.live();
        c.live();
        let got = c.finish();
        assert_eq!(got.live.passes, 7, "{got:?}");
        // One of the first two ticks, two of the three with `a` left out (the first has fewer
        // rows than the tick before), one of the last two.
        assert_eq!(got.live.settled, 4, "{got:?}");
        assert_eq!(got.live.out_of_step, 3, "{got:?}");
        assert_eq!(got.live.most_rows, 2, "{got:?}");
        assert!(got.live.clean(), "{got:?}");
        assert_eq!((got.plugin_errors, got.rust_errors), (0, 0), "{got:?}");
    }
}
