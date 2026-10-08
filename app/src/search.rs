//! Keeps the store's search index (`switchyard_core::store::search`) in step with the engine,
//! off the engine's thread. The engine thread only `offer`s each snapshot whose rows changed: it
//! replaces the one waiting, if any, and wakes the search thread, which syncs the newest one
//! (`Store::sync_search`) and drops the ones it never got to. So the live tick never waits on the
//! DB, and a burst of changes costs one sync.
//!
//! A sync that added or removed sessions emits `changed` ("search"), so the views refetch their
//! search results and facets; one that only updated rows doesn't (the next engine change brings
//! the refetch anyway). The log gets counts and timings only, never session text.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;

use switchyard_core::engine::Snapshot;
use switchyard_core::providers::panic_message;
use switchyard_core::store::{SearchSync, Store};
use tauri::{AppHandle, Manager, Runtime};

use crate::{emit_changed, log};

/// The newest snapshot waiting for the search thread (managed state).
#[derive(Default)]
pub struct Feed {
    next: Mutex<Option<Offer>>,
    ready: Condvar,
}

struct Offer {
    snapshot: Arc<Snapshot>,
    /// The snapshot holds the full index (`Engine::index_complete`).
    complete: bool,
}

impl Feed {
    fn lock(&self) -> MutexGuard<'_, Option<Offer>> {
        self.next.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Replace what is waiting with `snapshot`. Never blocks for longer than the swap.
    fn put(&self, snapshot: &Arc<Snapshot>, complete: bool) {
        *self.lock() = Some(Offer {
            snapshot: Arc::clone(snapshot),
            complete,
        });
        self.ready.notify_one();
    }

    /// Wait for the next snapshot.
    fn take(&self) -> Offer {
        let mut next = self.lock();
        loop {
            if let Some(o) = next.take() {
                return o;
            }
            next = self.ready.wait(next).unwrap_or_else(|p| p.into_inner());
        }
    }
}

/// Start the search thread (once per process; engine restarts keep it).
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let feed = Arc::new(Feed::default());
    app.manage(Arc::clone(&feed));
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("switchyard-search".into())
        .spawn(move || run(&handle, &feed));
    if let Err(e) = spawned {
        log!("[search] no search thread: {e}; the search index won't follow the sessions");
    }
}

/// Hand the search thread a snapshot (see the module docs).
pub fn offer<R: Runtime>(app: &AppHandle<R>, snapshot: &Arc<Snapshot>, complete: bool) {
    if let Some(feed) = app.try_state::<Arc<Feed>>() {
        feed.put(snapshot, complete);
    }
}

fn run<R: Runtime>(app: &AppHandle<R>, feed: &Feed) {
    let mut state = SearchSync::default();
    let mut first = true;
    loop {
        let offer = feed.take();
        // No store: nothing to keep (the api answers searches empty).
        let Some(store) = app.try_state::<Store>() else {
            continue;
        };
        let t = Instant::now();
        let synced = catch_unwind(AssertUnwindSafe(|| {
            store.sync_search(&offer.snapshot.sessions, offer.complete, &mut state)
        }));
        let ms = t.elapsed().as_millis();
        match synced {
            Ok(Ok(r)) => {
                if first || r.rebuilt || r.added + r.removed > 0 {
                    emit_changed(app, "search");
                }
                if first || r.rebuilt || (offer.complete && r.removed > 0) {
                    log!(
                        "[search] synced {} sessions in {ms} ms{}: {} added, {} changed, {} removed{}",
                        offer.snapshot.sessions.len(),
                        if r.rebuilt { " (index rebuilt)" } else { "" },
                        r.added,
                        r.changed,
                        r.removed,
                        if offer.complete {
                            ""
                        } else {
                            " (partial index)"
                        },
                    );
                }
                first = false;
            }
            Ok(Err(e)) => log!("[search] sync failed after {ms} ms: {}", e.kind()),
            Err(p) => {
                log!("[search] sync panicked: {}", panic_message(&*p));
                state = SearchSync::default();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_feed_keeps_only_the_newest_snapshot() {
        let feed = Arc::new(Feed::default());
        let snap = |at| {
            Arc::new(Snapshot {
                at,
                ..Snapshot::empty()
            })
        };
        feed.put(&snap(1), false);
        feed.put(&snap(2), true);
        let o = feed.take();
        assert_eq!((o.snapshot.at, o.complete), (2, true));
        // A take waits for the next put.
        let putter = Arc::clone(&feed);
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            putter.put(&snap(3), false);
        });
        assert_eq!(feed.take().snapshot.at, 3);
        h.join().unwrap();
    }
}
