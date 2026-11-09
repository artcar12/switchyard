//! The reversed shadow (P6 swap, SY-44.7.2): while a first-party plugin reads its agent
//! (`trust::State::Reader`), the engine's slot for the agent is a `paired::Paired`, which runs the
//! plugin as the reader and the Rust reader beside it, in the same index job and live tick. The
//! slot hands both sides' raw results here ([`PairTee`]), never waiting, and this module's thread
//! compares them as `shadow_run` does under the rollback (the same settled passes, fields, resume
//! commands, prose sample and manifest differences), into the same counts file, marked with the
//! side that read (`Counts::reader`): counts from the other arrangement start again.
//!
//! A tee is found by agent (`tee`), so a slot built again (a config change) keeps feeding the
//! same counts. The thread ends when its tee is replaced (`attach`) or dropped, writing the counts.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use super::host::{Host, PluginEntry};
use super::provider::shadow_prose;
use super::shadow::{ShadowReport, compare, compare_with};
use super::shadow_run::{
    Counts, LiveRows, PROSE_LIMITS, PROSE_SAMPLE, RustCalls, WRITE_EVERY, live_report,
    manifest_differences, normalized, now_ms, quiet, resume_json, starting_counts,
};
use crate::engine::caught;
use crate::model::{LiveSession, ProviderId, ReaderSide, Session};
use crate::providers::{IndexDelta, ProseTail, ResumeCmd};

/// What the slot handed over and the thread hasn't taken yet.
#[derive(Default)]
struct Pending {
    /// Each side's index rows, every delta applied, with the answers of their calls.
    rust: BTreeMap<String, Session>,
    rust_calls: BTreeMap<String, RustCalls>,
    plugin: BTreeMap<String, Session>,
    plugin_resume: BTreeMap<String, Option<ResumeCmd>>,
    /// Whether each side's index had a full delta since its last failure.
    primed: (bool, bool),
    /// Index passes since the thread last took them, and whether any changed a row or failed.
    index_results: u64,
    index_changed: bool,
    /// The newest live tick not taken: (Rust rows, plugin rows, `index_gen` when it was read).
    live: Option<LiveTick>,
    /// Index passes handed over so far (and restarts): a live tick read over the index rows of
    /// the generation it carries.
    index_gen: u64,
    /// Failed calls since taken: (plugin, Rust).
    errors: (u64, u64),
    gone: bool,
}

type LiveTick = (Vec<LiveSession>, Vec<LiveSession>, u64);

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

/// The slot's end of a reversed shadow.
pub struct PairTee {
    id: ProviderId,
    shared: Arc<Shared>,
}

/// One side's index result as the slot hands it over: the delta and, per row of it, what the
/// side answers for its calls. `None`: that side's index failed.
pub type Side<'a, T> = Option<(&'a IndexDelta, Vec<T>)>;

fn merge<T>(
    rows: &mut BTreeMap<String, Session>,
    calls: &mut BTreeMap<String, T>,
    d: &IndexDelta,
    answered: Vec<T>,
) {
    if d.full {
        rows.clear();
        calls.clear();
    }
    for id in &d.removed {
        rows.remove(id);
        calls.remove(id);
    }
    for (s, c) in d.sessions.iter().zip(answered) {
        rows.insert(s.id.clone(), s.clone());
        calls.insert(s.id.clone(), c);
    }
}

impl PairTee {
    /// The agent it compares.
    pub fn id(&self) -> ProviderId {
        self.id
    }

    /// A new slot hands over from here (a slot built again while this tee stays attached): the
    /// rows held so far are the old slot's, so nothing settles until each side's next full delta
    /// (a new slot's first) starts its rows again.
    pub fn restart(&self) {
        self.shared.put(|p| {
            p.primed = (false, false);
            p.index_changed = true;
            p.index_gen += 1;
        });
    }

    /// One index pass of the slot whose Rust pass is still running (late): the plugin's delta
    /// only. The pass isn't settled (the Rust rows are from an earlier pass) and isn't a failure.
    pub fn index_pending(&self, plugin: Side<'_, Option<ResumeCmd>>) {
        self.shared.put(|p| {
            match plugin {
                Some((d, resume)) => {
                    p.primed.1 |= d.full;
                    merge(&mut p.plugin, &mut p.plugin_resume, d, resume);
                }
                None => {
                    p.primed.1 = false;
                    p.errors.0 += 1;
                }
            }
            p.index_changed = true;
            p.index_results += 1;
            p.index_gen += 1;
        });
    }

    /// One index pass of the slot: the Rust reader's delta with its answers for resume and
    /// prose, and the plugin's with its resume commands. A side that failed starts its rows
    /// again at its next full delta, and the pass isn't settled.
    pub fn index(&self, rust: Side<'_, RustCalls>, plugin: Side<'_, Option<ResumeCmd>>) {
        self.shared.put(|p| {
            match rust {
                Some((d, calls)) => {
                    p.primed.0 |= d.full;
                    p.index_changed |= !quiet(d);
                    merge(&mut p.rust, &mut p.rust_calls, d, calls);
                }
                None => {
                    p.primed.0 = false;
                    p.index_changed = true;
                    p.errors.1 += 1;
                }
            }
            match plugin {
                Some((d, resume)) => {
                    p.primed.1 |= d.full;
                    p.index_changed |= !quiet(d);
                    merge(&mut p.plugin, &mut p.plugin_resume, d, resume);
                }
                None => {
                    p.primed.1 = false;
                    p.index_changed = true;
                    p.errors.0 += 1;
                }
            }
            p.index_results += 1;
            p.index_gen += 1;
        });
    }

    /// One live tick of the slot: the Rust reader's rows (`None`: its read failed) and the
    /// plugin's.
    pub fn live(&self, rust: Option<&[LiveSession]>, plugin: &[LiveSession]) {
        let plugin = plugin.to_vec();
        let rust = rust.map(<[LiveSession]>::to_vec);
        self.shared.put(|p| match rust {
            Some(r) => p.live = Some((r, plugin, p.index_gen)),
            None => {
                p.live = None;
                p.errors.1 += 1;
            }
        });
    }

    /// The plugin's live read failed (its rows weren't served this tick).
    pub fn plugin_failed(&self) {
        self.shared.put(|p| {
            p.live = None;
            p.errors.0 += 1;
        });
    }
}

impl Drop for PairTee {
    fn drop(&mut self) {
        self.shared.put(|p| p.gone = true);
    }
}

#[cfg(test)]
impl PairTee {
    /// Wait until the thread took what it was handed.
    pub(crate) fn wait_taken(&self) {
        let deadline = Instant::now() + std::time::Duration::from_secs(60);
        while Instant::now() < deadline {
            {
                let p = self.shared.lock();
                if p.index_results == 0 && p.live.is_none() && p.errors == (0, 0) {
                    return;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

static TEES: Mutex<Vec<Arc<PairTee>>> = Mutex::new(Vec::new());

/// The tee comparing agent `id`, if one is attached.
pub fn tee(id: ProviderId) -> Option<Arc<PairTee>> {
    TEES.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|t| t.id == id)
        .cloned()
}

/// Make `tee` the one slots for its agent feed, replacing (and so ending) an earlier one.
pub fn attach(tee: PairTee) {
    let mut tees = TEES.lock().unwrap_or_else(PoisonError::into_inner);
    tees.retain(|t| t.id != tee.id);
    tees.push(Arc::new(tee));
}

/// Drop the tee for agent `id`, ending its thread (it writes the counts as it ends, once no slot
/// holds the tee any more).
pub fn detach(id: ProviderId) {
    TEES.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|t| t.id != id);
}

/// Start comparing what the slot for `entry`'s agent hands over, counting into `file`. The
/// thread ends when the tee goes, writing the counts.
pub fn start(host: Arc<Host>, entry: Arc<PluginEntry>, file: PathBuf) -> std::io::Result<PairTee> {
    let id = entry.manifest.id;
    let shared = Arc::new(Shared::default());
    let theirs = Arc::clone(&shared);
    let mut run = Run {
        host,
        id,
        hash: entry.hash.clone(),
        manifest: manifest_differences(&entry.manifest),
        rust: Vec::new(),
        rust_calls: BTreeMap::new(),
        plugin: BTreeMap::new(),
        plugin_resume: BTreeMap::new(),
        primed: (false, false),
        prose_seen: BTreeMap::new(),
        index_report: None,
        last_live: None,
        live_report: None,
        in_step: None,
    };
    let mut counts = starting_counts(&file, &entry.hash, ReaderSide::Plugin);
    std::thread::Builder::new()
        .name(format!("switchyard-shadow-rust-{}", id.as_str()))
        .spawn(move || {
            let mut since_write = Instant::now();
            let mut started = Instant::now();
            let mut dirty = false;
            loop {
                let (index, live, errors, gone) = {
                    let mut p = theirs.lock();
                    while p.index_results == 0 && p.live.is_none() && p.errors == (0, 0) && !p.gone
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
                        p.index_results = 0;
                        let changed = std::mem::take(&mut p.index_changed);
                        // The rows are copied only when they changed.
                        let rows = changed.then(|| Taken {
                            rust: p.rust.values().cloned().collect(),
                            rust_calls: p.rust_calls.clone(),
                            plugin: p.plugin.clone(),
                            plugin_resume: p.plugin_resume.clone(),
                        });
                        (p.primed, rows)
                    });
                    // A live tick read over older index rows than the ones taken here isn't
                    // compared against them.
                    let live = p.live.take().map(|(r, pl, g)| (r, pl, g == p.index_gen));
                    (index, live, std::mem::take(&mut p.errors), p.gone)
                };
                counts.plugin_errors += errors.0;
                counts.rust_errors += errors.1;
                // The plugin's files changed: its counts start again for the new version.
                if let Some(e) = run.host.entry(id.as_str())
                    && e.hash != run.hash
                {
                    counts.run_ms += started.elapsed().as_millis() as u64;
                    started = Instant::now();
                    counts.updated = now_ms();
                    let _ = counts.write(&file);
                    counts = starting_counts(&file, &e.hash, ReaderSide::Plugin);
                    run.hash.clone_from(&e.hash);
                    run.manifest = manifest_differences(&e.manifest);
                    run.prose_seen.clear();
                    run.index_report = None;
                    run.last_live = None;
                    run.live_report = None;
                }
                let had = index.is_some() || live.is_some() || errors != (0, 0);
                // A panic here is a host bug: it's counted and the comparison starts over.
                let pass = caught(|| {
                    if let Some((primed, rows)) = index {
                        run.index(primed, rows, &mut counts);
                    }
                    if let Some((rust, plugin, current)) = live {
                        run.live(rust, plugin, current, &mut counts);
                    }
                });
                if pass.is_err() {
                    counts.panics += 1;
                    run.index_report = None;
                    run.last_live = None;
                    run.live_report = None;
                }
                dirty |= had;
                if gone || (dirty && since_write.elapsed() >= WRITE_EVERY) {
                    counts.run_ms += started.elapsed().as_millis() as u64;
                    started = Instant::now();
                    counts.updated = now_ms();
                    let _ = counts.write(&file);
                    since_write = Instant::now();
                    dirty = false;
                }
                if gone {
                    return;
                }
            }
        })?;
    Ok(PairTee { id, shared })
}

/// Both sides' rows as the thread takes them.
struct Taken {
    rust: Vec<Session>,
    rust_calls: BTreeMap<String, RustCalls>,
    plugin: BTreeMap<String, Session>,
    plugin_resume: BTreeMap<String, Option<ResumeCmd>>,
}

/// The comparing thread's state.
struct Run {
    host: Arc<Host>,
    id: ProviderId,
    /// The plugin's permission hash the counts are for.
    hash: String,
    manifest: Vec<String>,
    rust: Vec<Session>,
    rust_calls: BTreeMap<String, RustCalls>,
    plugin: BTreeMap<String, Session>,
    plugin_resume: BTreeMap<String, Option<ResumeCmd>>,
    primed: (bool, bool),
    /// Sessions whose turns were compared, with their `last` then.
    prose_seen: BTreeMap<String, Option<i64>>,
    index_report: Option<(ShadowReport, usize)>,
    last_live: Option<(LiveRows, LiveRows)>,
    live_report: Option<(ShadowReport, usize)>,
    /// For the live ids it names, those whose index rows differ between the sides
    /// (`out_of_step`); dropped when the index rows change.
    in_step: Option<(Vec<String>, BTreeSet<String>)>,
}

impl Run {
    /// One index pass, compared when neither side changed since the last and both are whole.
    fn index(&mut self, primed: (bool, bool), rows: Option<Taken>, counts: &mut Counts) {
        counts.index.passes += 1;
        self.primed = primed;
        let changed = rows.is_some();
        if let Some(t) = rows {
            self.rust = t.rust;
            self.rust_calls = t.rust_calls;
            self.plugin = t.plugin;
            self.plugin_resume = t.plugin_resume;
            let ids = &self.rust_calls;
            self.prose_seen.retain(|id, _| ids.contains_key(id));
            self.index_report = None;
            self.in_step = None;
        }
        if changed || primed != (true, true) {
            self.index_report = None;
            return;
        }
        if self.index_report.is_none() {
            let plugin: Vec<Session> = self.plugin.values().cloned().collect();
            let (rc, pr) = (&self.rust_calls, &self.plugin_resume);
            let report = compare_with(
                &self.rust,
                &plugin,
                |s| Some(("resume", resume_json(rc.get(&s.id)?.resume.as_ref()))),
                |s| Some(("resume", resume_json(pr.get(&s.id)?.as_ref()))),
            );
            self.index_report = Some((report, self.rust.len()));
        }
        if let Some((report, rows)) = &self.index_report {
            counts.index.add(report, *rows);
        }
        counts.manifest.clone_from(&self.manifest);
        self.sample_prose(counts);
    }

    /// Compare the turns of up to `PROSE_SAMPLE` sessions both sides index, newest first, that
    /// weren't compared since their `last` moved (as `shadow_run`).
    fn sample_prose(&mut self, counts: &mut Counts) {
        let mut due: Vec<(&str, Option<i64>)> = self
            .rust
            .iter()
            .filter(|s| {
                self.plugin.contains_key(&s.id) && self.prose_seen.get(&s.id) != Some(&s.last)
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
            let plugin = match shadow_prose(&self.host, self.id, &id) {
                Ok(all) => ProseTail::of(all, PROSE_LIMITS),
                Err(_) => {
                    counts.prose.plugin_errors += 1;
                    continue;
                }
            };
            counts.prose.checked += 1;
            // Turns only, and a mismatch read again once on both sides (as `shadow_run`).
            let again = || {
                let r = src.as_ref().map(|s| s.read_tail(PROSE_LIMITS));
                let p = shadow_prose(&self.host, self.id, &id);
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

    /// Of sessions `ids`, those whose index rows (the rows each side's live rows are laid over)
    /// aren't the same on both sides, or are on one side only. Resume answers aren't rows, so
    /// not compared.
    fn out_of_step(&mut self, ids: Vec<String>) -> BTreeSet<String> {
        if let Some((seen, off)) = &self.in_step
            && *seen == ids
        {
            return off.clone();
        }
        let rust: BTreeMap<&str, &Session> = self.rust.iter().map(|s| (s.id.as_str(), s)).collect();
        let off: BTreeSet<String> = ids
            .iter()
            .filter(|id| match (rust.get(id.as_str()), self.plugin.get(*id)) {
                (None, None) => false,
                (Some(r), Some(p)) => {
                    !compare(std::slice::from_ref(*r), std::slice::from_ref(p)).clean()
                }
                _ => true,
            })
            .cloned()
            .collect();
        self.in_step = Some((ids, off.clone()));
        off
    }

    /// One live tick, compared when both indexes are whole, it was read over the index rows
    /// held here (`current`), and neither side's rows changed since the last tick. Each side
    /// lays its live rows over its own index, so while one side's index pass is late, or a pass
    /// read a transcript a moment before the other, a session's live rows differ by when each
    /// index read, not by how (SY-44.9): a session whose index rows aren't the same on both
    /// sides (`out_of_step`) is left out of the tick, and the tick counted as `out_of_step`.
    /// The index rows themselves are compared on settled index passes.
    fn live(
        &mut self,
        rust: Vec<LiveSession>,
        plugin: Vec<LiveSession>,
        current: bool,
        counts: &mut Counts,
    ) {
        counts.live.passes += 1;
        let ids: BTreeSet<String> = rust
            .iter()
            .chain(&plugin)
            .map(|l| l.session.id.clone())
            .collect();
        if self.primed != (true, true) || !current {
            self.last_live = None;
            self.live_report = None;
            return;
        }
        let off = self.out_of_step(ids.into_iter().collect());
        if !off.is_empty() {
            counts.live.out_of_step += 1;
        }
        let keep = |rows: Vec<LiveSession>| -> Vec<LiveSession> {
            rows.into_iter()
                .filter(|l| !off.contains(&l.session.id))
                .collect()
        };
        let now = (normalized(keep(rust)), normalized(keep(plugin)));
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
