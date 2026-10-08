//! The refresh loop (spec §3 Engine, as ccsessiond `daemon.py` `Sessions`).
//!
//! - `prime()`: the quick first read (ccsessiond `prime`): the process table, the live sessions,
//!   an index of only what they need (`Scan::Live`: every desktop record, the live sessions'
//!   transcripts), the live sessions again over that index. Its snapshot is the first one; the
//!   full index is due at the first `tick`.
//! - `tick(now)`: what is due at `now`: the live sessions every `LIVE_POLL`, the index every
//!   `INDEX_POLL` (`Scan::Changed`), the process table when the live id set changed or every
//!   `PROCS_POLL` (owner resolution). Returns whether the snapshot's rows changed, so the app can
//!   emit `changed`.
//! - `run(stop, publish)`: a blocking loop over `tick` for a background thread.
//! - `index_now(now)`: an index scan in place, waiting for it (`switchyard --once --full`).
//!
//! The index scan never holds up the live read: `tick` takes each provider's scan state out as an
//! `IndexJob` (`SessionProvider::index_job`), runs the jobs on a thread of their own, and merges
//! the results (`apply_index`) at the first tick after they finish, while the providers keep
//! answering `live()` from their previous index (ccsessiond scanned outside its main lock). With
//! `set_inline_index(true)` the jobs run inside `tick` instead (tests drive the engine with a
//! fake clock, the `Instant`s passed in, and a fake `Platform`).
//!
//! Owners are resolved in batches (`SessionProvider::owners`) against one process table: changed
//! index rows after a scan, every row when the table changes, the live rows on every live read.
//!
//! The snapshot holds, per ccsessiond:
//! - `live`: the live rows (`/v1/live`), in provider order, then the provider's read order.
//! - `sessions`: every index row, with the live row laid over it when it is the same session
//!   (`/v1/sessions`, where `get(sid)` answers with the live row), newest `last` first.
//!
//! Every row carries `machine` (this host's name, as ccsessiond's default), its live `status`
//! (null when not live) and its `owner`. The per-project class flip lands with the store (phase 6);
//! until then `class` is the provider's base rule.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::constants::{INDEX_POLL, LIVE_POLL, PROCS_POLL};
use crate::model::{Config, LiveSession, LiveStatus, Provider, Session};
use crate::platform::{Platform, ProcInfo, host_name};
use crate::providers::{self, IndexJob, IndexResult, Scan, SessionProvider, claude_code};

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
}

/// What the engine publishes, and what `switchyard --once --json` prints.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Epoch ms of the live read this snapshot is current as of (0: never read). Moves on every
    /// live read, also when nothing changed, so a reader can tell a stalled engine.
    pub at: i64,
    /// Sessions with a running process (ccsessiond `/v1/live`).
    pub live: Vec<Row>,
    /// Every indexed session, live ones with their live row (ccsessiond `/v1/sessions`).
    /// Shared between snapshots while the index and the live rows haven't changed.
    pub sessions: Arc<Vec<Row>>,
}

impl Snapshot {
    pub fn empty() -> Self {
        Self::default()
    }

    /// Same rows (everything but `at`).
    pub fn same_rows(&self, other: &Snapshot) -> bool {
        self.live == other.live
            && (Arc::ptr_eq(&self.sessions, &other.sessions) || self.sessions == other.sessions)
    }
}

/// A provider and what the engine holds from it.
struct Slot {
    provider: Box<dyn SessionProvider>,
    /// Index rows by id, with their owner.
    index: HashMap<String, (Session, Option<SessionOwner>)>,
    /// The last live read, with owners.
    live: Vec<(LiveSession, Option<SessionOwner>)>,
}

/// One result per slot; `None` when that provider's job panicked.
type IndexResults = Vec<Option<IndexResult>>;

pub struct Engine {
    platform: Box<dyn Platform>,
    slots: Vec<Slot>,
    machine: String,
    /// The last process table read, kept when a read fails.
    procs: Vec<ProcInfo>,
    live_ids: BTreeSet<(Provider, String)>,
    last_live: Option<Instant>,
    last_index: Option<Instant>,
    last_procs: Option<Instant>,
    /// The index scan running on its own thread.
    indexing: Option<JoinHandle<IndexResults>>,
    inline_index: bool,
    snapshot: Arc<Snapshot>,
    /// The last failure of each provider read still failing, as "<provider> <read>: <error>".
    errors: BTreeMap<(Provider, &'static str), String>,
}

impl Engine {
    /// The engine over every provider (`providers::all`), on `platform`.
    pub fn new(config: &Config, platform: impl Platform + 'static) -> Engine {
        Self::with_providers(platform, providers::all(config))
    }

    pub fn with_providers(
        platform: impl Platform + 'static,
        providers: Vec<Box<dyn SessionProvider>>,
    ) -> Engine {
        Engine {
            platform: Box::new(platform),
            slots: providers
                .into_iter()
                .map(|provider| Slot {
                    provider,
                    index: HashMap::new(),
                    live: Vec::new(),
                })
                .collect(),
            machine: host_name(),
            procs: Vec::new(),
            live_ids: BTreeSet::new(),
            last_live: None,
            last_index: None,
            last_procs: None,
            indexing: None,
            inline_index: false,
            snapshot: Arc::new(Snapshot::empty()),
            errors: BTreeMap::new(),
        }
    }

    /// The name stamped on every row (default: the host name up to its first dot).
    pub fn machine(&self) -> &str {
        &self.machine
    }

    /// Use another machine name. Rows already read keep the old one until they are read again.
    pub fn set_machine(&mut self, machine: impl Into<String>) {
        self.machine = machine.into();
    }

    /// Run index scans inside `tick` instead of on a thread of their own.
    pub fn set_inline_index(&mut self, inline: bool) {
        self.inline_index = inline;
    }

    /// The current snapshot.
    pub fn snapshot(&self) -> Arc<Snapshot> {
        Arc::clone(&self.snapshot)
    }

    /// The process table the owners were resolved against.
    pub fn procs(&self) -> &[ProcInfo] {
        &self.procs
    }

    /// Whether an index scan is running on its own thread.
    pub fn indexing(&self) -> bool {
        self.indexing.is_some()
    }

    /// Provider reads failing as of their last try, as "<provider> <live|index>: <error>". A
    /// failed read keeps that provider's previous rows.
    pub fn errors(&self) -> Vec<String> {
        self.errors
            .iter()
            .map(|((p, what), e)| format!("{} {what}: {e}", p.as_str()))
            .collect()
    }

    /// The quick first read (see the module docs). Also restarts the cadence at `now`, with the
    /// full index due at once.
    pub fn prime(&mut self, now: Instant) -> Arc<Snapshot> {
        self.read_procs(now);
        // The process table was read just now: don't read it again for the new live id set.
        self.read_live(now, false);
        self.index_inline(Scan::Live, now);
        self.read_live(now, false);
        self.rebuild();
        self.stamp();
        self.last_index = None;
        self.snapshot()
    }

    /// Whether `prime()` has run.
    pub fn primed(&self) -> bool {
        self.last_live.is_some()
    }

    /// Run what is due at `now` (primes first if needed). True when the snapshot's rows changed.
    pub fn tick(&mut self, now: Instant) -> bool {
        if !self.primed() {
            let before = self.snapshot();
            return !self.prime(now).same_rows(&before);
        }
        let mut dirty = false;
        let mut indexed = false;
        if self.indexing.as_ref().is_some_and(JoinHandle::is_finished) {
            dirty |= self.finish_index(now);
            indexed = true;
        }
        if self.indexing.is_none() && due(self.last_index, INDEX_POLL, now) {
            if self.inline_index {
                dirty |= self.index_inline(Scan::Changed, now);
                indexed = true;
            } else {
                self.start_index(Scan::Changed, now);
            }
        }
        // After an index merge the live rows are laid over the new index rows at once.
        let live_due = indexed || due(self.last_live, LIVE_POLL, now);
        if live_due {
            dirty |= self.read_live(now, true);
        }
        let changed = dirty && self.rebuild();
        if live_due {
            self.stamp();
        }
        changed
    }

    /// An index scan in place (waiting for one already running first), then the live rows over
    /// it. True when the snapshot's rows changed.
    pub fn index_now(&mut self, now: Instant) -> bool {
        let mut dirty = self.index_inline(Scan::Changed, now);
        dirty |= self.read_live(now, true);
        let changed = dirty && self.rebuild();
        self.stamp();
        changed
    }

    /// When the next read is due (in the past when overdue). `None` before `prime()`.
    pub fn next_due(&self) -> Option<Instant> {
        let live = self.last_live? + LIVE_POLL;
        if self.indexing.is_some() {
            // The scan's result is picked up by the next live read.
            return Some(live);
        }
        Some(match self.last_index {
            Some(t) => live.min(t + INDEX_POLL),
            None => self.last_live?,
        })
    }

    /// Prime if needed, then tick until `stop` is set. `publish(snapshot, changed)` gets every
    /// snapshot after a read (`changed`: its rows differ from the previous one's).
    pub fn run(&mut self, stop: &AtomicBool, mut publish: impl FnMut(&Arc<Snapshot>, bool)) {
        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            match self.next_due() {
                Some(next) if next > now => {
                    std::thread::sleep((next - now).min(LIVE_POLL));
                }
                _ => {
                    let changed = self.tick(now);
                    publish(&self.snapshot, changed);
                }
            }
        }
    }

    /// Re-read the process table. True when it changed. A failed read keeps the previous table.
    fn read_procs(&mut self, now: Instant) -> bool {
        self.last_procs = Some(now);
        match self.platform.process_table() {
            Some(t) if t != self.procs => {
                self.procs = t;
                true
            }
            _ => false,
        }
    }

    fn jobs(&mut self, scan: Scan) -> Vec<IndexJob> {
        self.slots
            .iter_mut()
            .map(|s| s.provider.index_job(scan))
            .collect()
    }

    /// Start an index scan on its own thread (in place if no thread can be started).
    fn start_index(&mut self, scan: Scan, now: Instant) {
        let jobs = self.jobs(scan);
        let shared = Arc::new(std::sync::Mutex::new(Some(jobs)));
        let theirs = Arc::clone(&shared);
        let spawned = std::thread::Builder::new()
            .name("switchyard-index".into())
            .spawn(move || {
                let jobs = theirs.lock().map(|mut j| j.take()).ok().flatten();
                run_jobs(jobs.unwrap_or_default())
            });
        match spawned {
            Ok(h) => self.indexing = Some(h),
            Err(e) => {
                self.errors.insert(
                    (Provider::ClaudeCode, "index"),
                    format!("no index thread: {e}"),
                );
                let jobs = shared.lock().map(|mut j| j.take()).ok().flatten();
                let results = run_jobs(jobs.unwrap_or_default());
                self.apply_results(results, now);
            }
        }
    }

    /// An index scan on this thread. True when any row was added, changed or removed.
    fn index_inline(&mut self, scan: Scan, now: Instant) -> bool {
        let mut dirty = false;
        if self.indexing.is_some() {
            dirty |= self.finish_index(now);
        }
        let jobs = self.jobs(scan);
        dirty | self.apply_results(run_jobs(jobs), now)
    }

    /// Wait for the running scan and merge it.
    fn finish_index(&mut self, now: Instant) -> bool {
        let Some(h) = self.indexing.take() else {
            return false;
        };
        let n = self.slots.len();
        let results = h.join().unwrap_or_else(|_| (0..n).map(|_| None).collect());
        self.apply_results(results, now)
    }

    /// Merge one scan's results, a result per slot. True when any row was added, changed or
    /// removed.
    fn apply_results(&mut self, results: IndexResults, now: Instant) -> bool {
        self.last_index = Some(now);
        let mut changed = false;
        for (slot, result) in self.slots.iter_mut().zip(results) {
            let p = slot.provider.provider();
            let delta = match result {
                Some(r) => slot.provider.apply_index(r),
                None => Err(providers::ProviderError::Format(
                    "index scan panicked".into(),
                )),
            };
            let delta = match delta {
                Ok(d) => d,
                Err(e) => {
                    self.errors.insert((p, "index"), e.to_string());
                    continue;
                }
            };
            self.errors.remove(&(p, "index"));
            if delta.full {
                changed |= !slot.index.is_empty();
                slot.index.clear();
            }
            let mut sessions = delta.sessions;
            for s in &mut sessions {
                s.machine.clone_from(&self.machine);
            }
            let owners = owners_of(
                slot.provider.as_ref(),
                &sessions.iter().collect::<Vec<_>>(),
                &self.procs,
            );
            for (s, owner) in sessions.into_iter().zip(owners) {
                slot.index.insert(s.id.clone(), (s, owner));
                changed = true;
            }
            for id in &delta.removed {
                changed |= slot.index.remove(id).is_some();
            }
        }
        changed
    }

    /// Every provider's live sessions, then the process table if the live id set changed or it is
    /// due (`procs_check`). True when a live row or an owner changed.
    fn read_live(&mut self, now: Instant, procs_check: bool) -> bool {
        self.last_live = Some(now);
        let mut changed = false;
        for slot in &mut self.slots {
            let p = slot.provider.provider();
            match slot.provider.live(self.platform.as_ref(), &self.procs) {
                Ok(mut rows) => {
                    self.errors.remove(&(p, "live"));
                    for l in &mut rows {
                        l.session.machine.clone_from(&self.machine);
                    }
                    let owners = owners_of(
                        slot.provider.as_ref(),
                        &rows.iter().map(|l| &l.session).collect::<Vec<_>>(),
                        &self.procs,
                    );
                    let rows: Vec<_> = rows.into_iter().zip(owners).collect();
                    if rows != slot.live {
                        slot.live = rows;
                        changed = true;
                    }
                }
                Err(e) => {
                    self.errors.insert((p, "live"), e.to_string());
                }
            }
        }
        let ids: BTreeSet<(Provider, String)> = self
            .slots
            .iter()
            .flat_map(|s| {
                let p = s.provider.provider();
                s.live.iter().map(move |(l, _)| (p, l.session.id.clone()))
            })
            .collect();
        let ids_changed = ids != self.live_ids;
        self.live_ids = ids;
        if procs_check
            && (ids_changed || due(self.last_procs, PROCS_POLL, now))
            && self.read_procs(now)
        {
            changed |= self.resolve_owners();
        }
        changed
    }

    /// Every owner again, against the current process table. True when one changed.
    fn resolve_owners(&mut self) -> bool {
        let mut changed = false;
        for slot in &mut self.slots {
            let p = slot.provider.as_ref();
            let index = owners_of(
                p,
                &slot.index.values().map(|(s, _)| s).collect::<Vec<_>>(),
                &self.procs,
            );
            let live = owners_of(
                p,
                &slot
                    .live
                    .iter()
                    .map(|(l, _)| &l.session)
                    .collect::<Vec<_>>(),
                &self.procs,
            );
            // `values_mut` visits the rows in the order `values` did: nothing changed between.
            let olds = slot
                .index
                .values_mut()
                .map(|(_, o)| o)
                .chain(slot.live.iter_mut().map(|(_, o)| o));
            for (old, new) in olds.zip(index.into_iter().chain(live)) {
                if *old != new {
                    *old = new;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Build the rows from what the slots hold. True (and published) when they differ from the
    /// current snapshot's.
    fn rebuild(&mut self) -> bool {
        let live: Vec<Row> = self
            .slots
            .iter()
            .flat_map(|s| &s.live)
            .map(|(l, owner)| Row {
                session: l.session.clone(),
                status: Some(l.status),
                owner: owner.clone(),
            })
            .collect();
        let mut sessions = Vec::with_capacity(self.slots.iter().map(|s| s.index.len()).sum());
        for slot in &self.slots {
            let p = slot.provider.provider();
            let live_by_id: HashMap<&str, &(LiveSession, Option<SessionOwner>)> = slot
                .live
                .iter()
                .map(|x| (x.0.session.id.as_str(), x))
                .collect();
            for (id, (s, owner)) in &slot.index {
                sessions.push(match live_by_id.get(id.as_str()) {
                    Some((l, live_owner)) if same_session(p, s, &l.session) => Row {
                        session: l.session.clone(),
                        status: Some(l.status),
                        owner: live_owner.clone(),
                    },
                    _ => Row {
                        session: s.clone(),
                        status: None,
                        owner: owner.clone(),
                    },
                });
            }
        }
        // ccsessiond `query`: newest `last` first; ties by provider and id so the order is stable.
        sessions.sort_by(|a, b| {
            let (a, b) = (&a.session, &b.session);
            b.last
                .cmp(&a.last)
                .then_with(|| a.provider.cmp(&b.provider))
                .then_with(|| a.id.cmp(&b.id))
        });
        let old = &self.snapshot;
        if live == old.live && sessions == *old.sessions {
            return false;
        }
        self.snapshot = Arc::new(Snapshot {
            at: old.at,
            live,
            sessions: Arc::new(sessions),
        });
        true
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

/// Run each job, catching a panic as `None` so one provider can't take the others down.
fn run_jobs(jobs: Vec<IndexJob>) -> IndexResults {
    jobs.into_iter()
        .map(|job| catch_unwind(AssertUnwindSafe(job)).ok())
        .collect()
}

fn due(last: Option<Instant>, every: Duration, now: Instant) -> bool {
    last.is_none_or(|t| now.saturating_duration_since(t) >= every)
}

/// Whether a live row replaces the index row with its id in the session list. Claude Code keeps a
/// desktop row under another host session as it is (ccsession `_same_session`); for the other
/// providers an id is one session.
fn same_session(p: Provider, index: &Session, live: &Session) -> bool {
    match p {
        Provider::ClaudeCode => claude_code::same_session(index, live),
        _ => true,
    }
}

/// The owners of `sessions`, one per session, against one process table.
fn owners_of(
    p: &dyn SessionProvider,
    sessions: &[&Session],
    procs: &[ProcInfo],
) -> Vec<Option<SessionOwner>> {
    let mut out: Vec<Option<SessionOwner>> = p
        .owners(sessions, procs)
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
    out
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
    use crate::model::tests::sample_session;
    use crate::platform::ProcStart;
    use crate::providers::{IndexDelta, Owner, ProseEntry, ProviderError, ResumeCmd, apply_ready};

    /// A process table the test sets, counting reads.
    #[derive(Default)]
    struct PlatState {
        table: Mutex<Option<Vec<ProcInfo>>>,
        reads: AtomicUsize,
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
        live: Vec<LiveSession>,
        live_fails: bool,
        /// Returned by the next index job; otherwise an empty delta.
        next_delta: Option<IndexDelta>,
        /// Index jobs wait for it.
        gate: Option<Arc<Gate>>,
        index_calls: Vec<Scan>,
        live_calls: usize,
        owner_batches: usize,
    }

    struct FakeProvider(Arc<Mutex<ProvState>>);

    impl SessionProvider for FakeProvider {
        fn provider(&self) -> Provider {
            Provider::Opencode
        }
        fn live(
            &mut self,
            _: &dyn Platform,
            _: &[ProcInfo],
        ) -> Result<Vec<LiveSession>, ProviderError> {
            let mut st = self.0.lock().unwrap();
            st.live_calls += 1;
            if st.live_fails {
                return Err(ProviderError::Format("broken".into()));
            }
            Ok(st.live.clone())
        }
        fn index_job(&mut self, scan: Scan) -> IndexJob {
            let mut st = self.0.lock().unwrap();
            st.index_calls.push(scan);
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
            self.0.lock().unwrap().owner_batches += 1;
            of.iter().map(|s| self.owner(s, procs)).collect()
        }
        fn resume_cmd(&self, _: &Session) -> Option<ResumeCmd> {
            None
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

    fn session(id: &str, last: i64) -> Session {
        Session {
            id: id.into(),
            provider: Provider::Opencode,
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
        t0: Instant,
    }

    impl Rig {
        /// Index jobs inline; the prime's scan finds a, b, c.
        fn new() -> Rig {
            let plat = Arc::new(PlatState::default());
            *plat.table.lock().unwrap() = Some(vec![proc(7)]);
            let prov = Arc::new(Mutex::new(ProvState::default()));
            prov.lock().unwrap().next_delta = delta(
                true,
                vec![session("a", 1), session("b", 3), session("c", 2)],
                &[],
            );
            let mut engine = Engine::with_providers(
                FakePlatform(Arc::clone(&plat)),
                vec![Box::new(FakeProvider(Arc::clone(&prov)))],
            );
            engine.set_machine("box");
            engine.set_inline_index(true);
            Rig {
                engine,
                plat,
                prov,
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
                .chain(snap.sessions.iter())
                .map(|r| r.owner.as_ref().unwrap().pid)
                .collect()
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
        // Newest `last` first.
        assert_eq!(r.ids(), ["b", "c", "a"]);
        assert_eq!(snap.live.len(), 1);
        assert_eq!(snap.live[0].status, Some(LiveStatus::Busy));
        // The live row stands in for its index row.
        assert_eq!(snap.sessions[0].status, Some(LiveStatus::Busy));
        assert_eq!(snap.sessions[0].session.pid, Some(4242));
        assert_eq!(snap.sessions[1].status, None);
        for row in snap.live.iter().chain(snap.sessions.iter()) {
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
    fn owners_are_resolved_in_one_batch_per_row_set() {
        let mut r = Rig::new();
        r.prov().live = vec![live("a", LiveStatus::Idle)];
        r.engine.prime(r.t0);
        // Prime: live rows twice, the index once.
        assert_eq!(r.prov().owner_batches, 3);
        r.prov().owner_batches = 0;
        *r.plat.table.lock().unwrap() = Some(vec![proc(3)]);
        r.tick(10_000);
        // The empty full-index delta, the live read, then index and live rows for the new table.
        assert_eq!(r.prov().owner_batches, 4);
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
        // A full scan replaces everything.
        r.prov().next_delta = delta(true, vec![session("z", 1)], &[]);
        assert!(r.engine.index_now(r.at(4100)));
        assert_eq!(r.ids(), ["z"]);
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
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut ms = 1500;
        while r.engine.indexing() {
            assert!(Instant::now() < deadline, "the scan never finished");
            std::thread::sleep(Duration::from_millis(5));
            r.tick(ms);
            ms += 1;
        }
        assert_eq!(r.ids(), ["a", "d", "b", "c"]);
        // The next scan is due INDEX_POLL after the merge.
        let merged = ms - 1;
        r.prov().gate = None;
        r.tick(merged + 1999);
        assert_eq!(r.calls().0.len(), 2);
        r.tick(merged + 2000);
        assert_eq!(r.calls().0.len(), 3);
    }

    #[test]
    fn a_panicking_index_job_is_reported_and_the_rows_kept() {
        struct Panics;
        impl SessionProvider for Panics {
            fn provider(&self) -> Provider {
                Provider::Agy
            }
            fn live(
                &mut self,
                _: &dyn Platform,
                _: &[ProcInfo],
            ) -> Result<Vec<LiveSession>, ProviderError> {
                Ok(vec![])
            }
            fn index_job(&mut self, _: Scan) -> IndexJob {
                Box::new(|| panic!("scan failed"))
            }
            fn apply_index(&mut self, r: IndexResult) -> Result<IndexDelta, ProviderError> {
                apply_ready(r)
            }
            fn prose(&self, _: &str) -> Result<Vec<ProseEntry>, ProviderError> {
                Ok(vec![])
            }
            fn owner(&self, _: &Session, _: &[ProcInfo]) -> Option<Owner> {
                None
            }
            fn resume_cmd(&self, _: &Session) -> Option<ResumeCmd> {
                None
            }
        }
        let prov = Arc::new(Mutex::new(ProvState::default()));
        prov.lock().unwrap().next_delta = delta(true, vec![session("a", 1)], &[]);
        let mut engine = Engine::with_providers(
            FakePlatform(Arc::new(PlatState::default())),
            vec![Box::new(FakeProvider(prov)), Box::new(Panics)],
        );
        let snap = engine.prime(Instant::now());
        assert_eq!(snap.sessions.len(), 1, "the other provider's rows are in");
        assert_eq!(
            engine.errors(),
            ["agy index: unexpected format: index scan panicked"]
        );
    }

    #[test]
    fn a_failing_provider_keeps_its_rows_and_reports_the_error() {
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
        r.prov().live_fails = false;
        assert!(r.tick(1000));
        assert!(r.engine.snapshot().live.is_empty());
        assert!(r.engine.errors().is_empty());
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
}
