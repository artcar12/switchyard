//! Index on change (SY-44.11, spec §12 2026-11-05): each reader's read roots are watched
//! (`platform::watch`), and a watched reader indexes only after a change under them, plus a
//! fallback index that reads everything every `index_fallback_secs` (default 60 s). A change is
//! indexed once its events go quiet for `SETTLE`, or `MAX_WAIT` after the first if they don't,
//! and at most once per `CHANGE_GAP`: a burst of writes is one index (FSEvents, as measured
//! here, sends the first batch at once and the rest a latency later).
//!
//! A reader that can't be watched indexes every `INDEX_POLL` as before, so nothing waits on a
//! watch that isn't there: it lists no roots, none is there yet, a root is refused (a file system
//! that doesn't send changes; tried again after `RETRY`), the watch couldn't start or was lost,
//! or it is still starting.
//!
//! The roots are asked for every `INDEX_POLL` (a few stats): a root not there yet is watched once
//! it appears, a new glob match or desktop data dir once it shows up, and a root link pointed
//! elsewhere starts a new watch. A file root is watched through its folder. Arming a watch
//! counts as a change: something written between the reader's last index and the watch's start
//! would otherwise wait for the fallback.
//!
//! Watches start and stop on threads of their own (`Watching::Arming`, `Running`): FSEvents waits
//! on `fseventsd` for both, which can take over 100 ms, and the tick never waits. Each watch's
//! events carry its generation, so a watch still stopping (or one started for roots since
//! replaced) marks nothing.
//!
//! The states go to a status file (`Engine::set_watch_status`) that `switchyard doctor` reads.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::constants::INDEX_POLL;
use crate::model::ProviderId;
use crate::platform::watch::{self, Event, Watch};

/// The shortest gap between two change-driven indexes of one reader: a burst of writes (an agent
/// streaming a turn) is one index per gap, however many events it sends. `INDEX_POLL`, so a reader
/// whose files keep changing is indexed no more often than before (SY-44.11).
pub(super) const CHANGE_GAP: Duration = INDEX_POLL;

/// How long the watcher gathers events before telling the engine (the FSEvents latency).
pub(super) const WATCH_LATENCY: Duration = Duration::from_millis(300);

/// How long after a merged result a watched reader's next change index waits: an index that
/// ran longer than `CHANGE_GAP` still leaves the engine a rest.
pub(super) const REST: Duration = Duration::from_secs(1);

/// A change is indexed once no event came for this long (past the watcher's latency, so the
/// batch FSEvents holds back joins the first)...
pub(super) const SETTLE: Duration = Duration::from_millis(400);

/// ...or this long after its first event, if events keep coming (an agent streaming a turn).
pub(super) const MAX_WAIT: Duration = Duration::from_secs(1);

/// How long a watch that couldn't start waits before it is tried again.
pub(super) const RETRY: Duration = Duration::from_secs(60);

/// How long a watch may take to start before it counts as failed (`fseventsd` not answering).
pub(super) const START_MAX: Duration = Duration::from_secs(30);

/// Each watch's generation: its sink marks changes only while it is its reader's current watch.
static GENERATION: AtomicU64 = AtomicU64::new(1);

/// The changes seen per reader since its last index, shared with the watches' sinks.
#[derive(Clone, Default)]
pub(super) struct Changes(Arc<Mutex<BTreeMap<ProviderId, Seen>>>);

#[derive(Default)]
pub(super) struct Seen {
    /// The generation of the reader's current watch (0: none).
    generation: u64,
    /// The roots something changed under.
    roots: BTreeSet<PathBuf>,
    /// Something changed that a root doesn't say (a watch armed, lost or restarted): read all.
    all: bool,
    /// The watch was lost: why.
    lost: Option<String>,
    /// When the first and the latest event since the last take came.
    first: Option<Instant>,
    latest: Option<Instant>,
}

impl Changes {
    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<ProviderId, Seen>> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Whether anything changed for `id` since its last `take`.
    pub(super) fn dirty(&self, id: ProviderId) -> bool {
        self.lock()
            .get(&id)
            .is_some_and(|s| s.all || !s.roots.is_empty())
    }

    /// When `id`'s changes may be indexed: `None` when there are none; `Some(None)` at once (a
    /// watch armed); else once the events settled (`SETTLE`, `MAX_WAIT`).
    pub(super) fn ready(&self, id: ProviderId) -> Option<Option<Instant>> {
        let map = self.lock();
        let s = map.get(&id).filter(|s| s.all || !s.roots.is_empty())?;
        Some(match (s.first, s.latest) {
            (Some(first), Some(latest)) => Some((latest + SETTLE).min(first + MAX_WAIT)),
            _ => None,
        })
    }

    /// Mark everything under `id` changed.
    pub(super) fn all(&self, id: ProviderId) {
        self.lock().entry(id).or_default().all = true;
    }

    /// The roots changed for `id` since the last take (`None`: all of them may have), cleared.
    pub(super) fn take(&self, id: ProviderId) -> Option<Vec<PathBuf>> {
        let mut map = self.lock();
        let seen = map.get_mut(&id)?;
        let all = std::mem::take(&mut seen.all);
        let roots = std::mem::take(&mut seen.roots);
        seen.first = None;
        seen.latest = None;
        if all {
            None
        } else {
            Some(roots.into_iter().collect())
        }
    }

    /// The loss `id`'s current watch reported, if any, cleared.
    fn take_lost(&self, id: ProviderId) -> Option<String> {
        self.lock().get_mut(&id)?.lost.take()
    }

    /// Forget `id` (its reader went): a late event of its watch marks nothing.
    pub(super) fn forget(&self, id: ProviderId) {
        self.lock().remove(&id);
    }

    /// Make `generation` `id`'s current watch: events of any other mark nothing, and a loss an
    /// older one reported is dropped. Already current, nothing changes (a loss the watch
    /// reported while it started is kept).
    fn current(&self, id: ProviderId, generation: u64) {
        let mut map = self.lock();
        let seen = map.entry(id).or_default();
        if seen.generation != generation {
            seen.generation = generation;
            seen.lost = None;
        }
    }

    /// The sink of watch `generation` over `roots` (`roots[i]` is what `Changed(i)` names).
    fn sink(&self, id: ProviderId, generation: u64, roots: Vec<PathBuf>) -> watch::Sink {
        let changes = self.clone();
        Arc::new(move |event| {
            let mut map = changes.lock();
            let Some(seen) = map.get_mut(&id).filter(|s| s.generation == generation) else {
                return;
            };
            let now = Instant::now();
            seen.first.get_or_insert(now);
            seen.latest = Some(now);
            match event {
                Event::Changed(i) => match roots.get(i) {
                    Some(r) => {
                        seen.roots.insert(r.clone());
                    }
                    None => seen.all = true,
                },
                Event::Lost(why) => {
                    seen.all = true;
                    seen.lost = Some(why);
                }
            }
        })
    }
}

/// A running watch, stopped on a thread of its own when dropped: starting and stopping an FSEvents
/// stream waits on `fseventsd` (over 100 ms on a busy Mac), never on the engine's tick.
pub(super) struct Running(Option<Watch>);

impl Drop for Running {
    fn drop(&mut self) {
        if let Some(w) = self.0.take() {
            // If no thread can start, the closure (and the watch) is dropped here instead.
            let _ = std::thread::Builder::new()
                .name("switchyard-unwatch".into())
                .spawn(move || drop(w));
        }
    }
}

/// The folders to watch for `wanted`: those there (a file root through its folder), sorted and
/// without repeats, as given and canonical; and those not there yet.
fn split(wanted: &[PathBuf]) -> (Vec<PathBuf>, Vec<PathBuf>, Vec<PathBuf>) {
    let mut there = Vec::new();
    let mut missing = Vec::new();
    for r in wanted {
        match std::fs::metadata(r) {
            Ok(m) if m.is_dir() => there.push(r.clone()),
            Ok(_) => match r.parent() {
                Some(p) => there.push(p.to_path_buf()),
                None => missing.push(r.clone()),
            },
            Err(_) => missing.push(r.clone()),
        }
    }
    there.sort();
    there.dedup();
    let real = there
        .iter()
        .map(|r| std::fs::canonicalize(r).unwrap_or_else(|_| r.clone()))
        .collect();
    (there, real, missing)
}

/// A reader's watch.
#[derive(Default)]
pub(super) enum Watching {
    /// Not looked at yet (a new or replaced reader): the next check asks for its roots.
    #[default]
    Unsynced,
    /// It lists no roots (a test fake, a plugin with no read roots): every `INDEX_POLL`.
    NoRoots,
    /// Watched: the folders there are (as given and as watched, canonical), and the roots not
    /// there yet (watched once they appear).
    On {
        wanted: Vec<PathBuf>,
        roots: Vec<PathBuf>,
        real: Vec<PathBuf>,
        missing: Vec<PathBuf>,
        _watch: Running,
    },
    /// Starting on a thread of its own (polled every `INDEX_POLL` meanwhile), as `On` will be,
    /// with the watch's generation, when it started, and the failure before it if any (the
    /// same failure again changes nothing).
    Arming {
        wanted: Vec<PathBuf>,
        roots: Vec<PathBuf>,
        real: Vec<PathBuf>,
        missing: Vec<PathBuf>,
        generation: u64,
        at: Instant,
        before: Option<(String, Option<SystemTime>)>,
        started: Receiver<Result<Watch, String>>,
    },
    /// Not watched (every `INDEX_POLL`): why, and when to try again.
    Off {
        roots: Vec<PathBuf>,
        why: String,
        retry: Instant,
    },
}

impl Watching {
    pub(super) fn on(&self) -> bool {
        matches!(self, Watching::On { .. })
    }
}

/// A reader's watch and when it was last checked.
#[derive(Default)]
pub(super) struct SlotWatch {
    pub(super) state: Watching,
    /// When the roots were last asked for.
    asked: Option<Instant>,
    /// Since when the state is what `status` says.
    since: Option<SystemTime>,
}

impl SlotWatch {
    /// Bring the watch up to date at `now`: pick up a watch that started, ask for the roots
    /// every `INDEX_POLL` (`roots` is the reader's `watch_roots`, called only then) and watch
    /// them when they changed, start a lost watch again. True when the state changed (the
    /// status file is written again).
    pub(super) fn check(
        &mut self,
        id: ProviderId,
        changes: &Changes,
        now: Instant,
        roots: impl FnOnce() -> Option<Vec<PathBuf>>,
    ) -> bool {
        if let Watching::Arming { started, at, .. } = &self.state {
            let got = match started.try_recv() {
                Ok(got) => got,
                Err(TryRecvError::Empty) if now.saturating_duration_since(*at) < START_MAX => {
                    return false;
                }
                Err(TryRecvError::Empty) => Err(format!(
                    "the watch didn't start within {} s",
                    START_MAX.as_secs()
                )),
                Err(TryRecvError::Disconnected) => Err("the watch's thread stopped".into()),
            };
            let Watching::Arming {
                wanted,
                roots,
                real,
                missing,
                generation,
                before,
                ..
            } = std::mem::take(&mut self.state)
            else {
                unreachable!("matched above")
            };
            return match got {
                Ok(w) => {
                    changes.current(id, generation);
                    // Whatever was written before the watch started is read by the next index.
                    changes.all(id);
                    self.since = Some(SystemTime::now());
                    self.state = Watching::On {
                        wanted,
                        roots,
                        real,
                        missing,
                        _watch: Running(Some(w)),
                    };
                    true
                }
                Err(why) => {
                    // A root gone since it was looked at is looked for at the poll cadence.
                    let retry = if why.contains("isn't there yet") {
                        now
                    } else {
                        now + RETRY
                    };
                    match before {
                        Some((was, since)) if was == why => {
                            self.since = since;
                            self.state = Watching::Off {
                                roots: wanted,
                                why,
                                retry,
                            };
                            false
                        }
                        _ => self.refused(wanted, why, retry),
                    }
                }
            };
        }
        if let Some(why) = changes.take_lost(id)
            && let Watching::On { wanted, .. } = &self.state
        {
            // Polled until the next check starts it again (the root may be back by then).
            let roots = wanted.clone();
            self.state = Watching::Off {
                roots,
                why,
                retry: now,
            };
            self.since = Some(SystemTime::now());
            return true;
        }
        let due = self
            .asked
            .is_none_or(|t| now.saturating_duration_since(t) >= INDEX_POLL);
        if !matches!(self.state, Watching::Unsynced) && !due {
            return false;
        }
        self.asked = Some(now);
        let wanted = roots();
        self.arm(id, changes, wanted, now)
    }

    /// Watch `wanted` (`None`: the reader has none). Kept as it is when the folders are the
    /// same and the watch runs (or is starting), and when it failed the same way and isn't due
    /// to be tried again. True when the state changed.
    fn arm(
        &mut self,
        id: ProviderId,
        changes: &Changes,
        wanted: Option<Vec<PathBuf>>,
        now: Instant,
    ) -> bool {
        let Some(mut wanted) = wanted.filter(|w| !w.is_empty()) else {
            let changed = !matches!(self.state, Watching::NoRoots);
            if changed {
                self.state = Watching::NoRoots;
                self.since = Some(SystemTime::now());
            }
            return changed;
        };
        wanted.sort();
        wanted.dedup();
        if let Watching::Off { roots, retry, .. } = &self.state
            && *roots == wanted
            && now < *retry
        {
            return false;
        }
        let (there, real, missing) = split(&wanted);
        if let Watching::On {
            roots: r,
            real: was,
            missing: m,
            ..
        }
        | Watching::Arming {
            roots: r,
            real: was,
            missing: m,
            ..
        } = &self.state
            && *r == there
            && *was == real
            && *m == missing
        {
            return false;
        }
        if there.is_empty() {
            let why = match missing.first() {
                Some(m) => format!("{} isn't there yet", m.display()),
                None => "no folders to watch".into(),
            };
            // Looked for again at the next ask (every `INDEX_POLL`).
            return self.refused(wanted, why, now);
        }
        let before = match &self.state {
            Watching::Off { roots, why, .. } if *roots == wanted => Some((why.clone(), self.since)),
            _ => None,
        };
        // Started on a thread (`Watch::new` checks each folder, then starts the stream); a
        // later check picks it up. One started for a state since replaced is dropped there.
        let generation = GENERATION.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel();
        // `changed` names the canonical folders, as `host.roots()` and `roots.changed` do.
        let sink = changes.sink(id, generation, real.clone());
        let start = there.clone();
        let spawned = std::thread::Builder::new()
            .name("switchyard-watch-start".into())
            .spawn(move || {
                let _ = tx.send(Watch::new(&start, WATCH_LATENCY, sink));
            });
        if let Err(e) = spawned {
            return self.refused(wanted, format!("can't start a watch: {e}"), now + RETRY);
        }
        // Not watched until it runs: the reader polls meanwhile, and the old watch's events
        // stop counting.
        changes.current(id, generation);
        // "starting" since now; a start that fails the same way as before gets back the time of
        // that failure (`before`).
        let changed = self.state.on();
        self.since = Some(SystemTime::now());
        self.state = Watching::Arming {
            wanted,
            roots: there,
            real,
            missing,
            generation,
            at: now,
            before,
            started: rx,
        };
        changed
    }

    /// Not watched: `why`, tried again at `retry`. The same failure again changes nothing (the
    /// status file isn't rewritten). True when the state changed.
    fn refused(&mut self, wanted: Vec<PathBuf>, why: String, retry: Instant) -> bool {
        if let Watching::Off {
            roots,
            why: was,
            retry: at,
        } = &mut self.state
            && *roots == wanted
            && *was == why
        {
            *at = retry;
            return false;
        }
        self.since = Some(SystemTime::now());
        self.state = Watching::Off {
            roots: wanted,
            why,
            retry,
        };
        true
    }

    /// What the status file says about this reader.
    pub(super) fn status(&self, reader: &str) -> ReaderWatch {
        let since = self
            .since
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs());
        let (state, folders, missing, why) = match &self.state {
            Watching::Unsynced => ("starting", 0, Vec::new(), None),
            Watching::Arming { roots, missing, .. } => {
                ("starting", roots.len(), shown(missing), None)
            }
            Watching::NoRoots => ("polling", 0, Vec::new(), Some("no folders to watch".into())),
            Watching::On { roots, missing, .. } => ("watching", roots.len(), shown(missing), None),
            Watching::Off { roots, why, .. } => {
                ("polling", roots.len(), Vec::new(), Some(why.clone()))
            }
        };
        ReaderWatch {
            reader: reader.to_owned(),
            state: state.to_owned(),
            folders,
            missing,
            why,
            since,
        }
    }
}

fn shown(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.display().to_string()).collect()
}

/// The status file's name, in the app's data dir.
pub const WATCH_FILE: &str = "watch.json";

/// The status file (`WATCH_FILE` beside the app's other state): how each reader is indexed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchStatus {
    /// Seconds between fallback indexes of a watched reader.
    pub fallback_secs: u64,
    /// Seconds between indexes of a reader that isn't watched.
    pub poll_secs: u64,
    pub readers: Vec<ReaderWatch>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReaderWatch {
    pub reader: String,
    /// `watching` (indexed on change), `polling` (every `poll_secs`) or `starting`.
    pub state: String,
    /// The folders watched (or, polling, listed).
    pub folders: usize,
    /// Folders listed but not there yet, looked for every `poll_secs`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub missing: Vec<String>,
    /// Why it's polling.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Since when (Unix seconds).
    pub since: u64,
}

impl WatchStatus {
    /// Read the status file, if the app wrote one.
    pub fn read(path: &Path) -> Option<WatchStatus> {
        serde_json::from_slice(&std::fs::read(path).ok()?).ok()
    }

    /// Write it, through a temp file and a rename (doctor never reads half of it).
    pub(super) fn write(&self, path: &Path) -> std::io::Result<()> {
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&tmp, path)
    }
}
