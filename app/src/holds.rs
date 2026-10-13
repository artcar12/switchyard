//! Session holds (SY-42) in the running app, on their own thread so the engine's tick never waits
//! on the DB (as `search`). Every `INDEX_POLL` (2 s, as often as the index can see a new prompt)
//! it:
//!
//! - clears the hold of each indexed session (live or dormant) that got a prompt after the hold
//!   was set (`Store::clear_resumed_holds`), from the engine's latest snapshot;
//! - notices writes from outside the app (`switchyard hold`) by the store connection's
//!   `data_version`, which another process's commit moves and the app's own writes don't (the
//!   api, the search thread and this thread share the one connection). The thread reads it once
//!   when it starts, so a write before its first poll counts.
//!
//! Either one emits `changed` ("meta"), so the panel and dashboard refetch their meta, as after a
//! pin; a hold written by the CLI shows within about one poll. Store errors are logged once per
//! distinct line, by kind (no session text).

use std::time::Duration;

use switchyard_core::constants::INDEX_POLL;
use switchyard_core::engine::Snapshot;
use switchyard_core::store::Store;
use tauri::{AppHandle, Manager, Runtime};

use crate::{emit_changed, engine, log};

/// Start the holds thread (once per process; engine restarts keep it).
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("switchyard-holds".into())
        .spawn(move || {
            let mut seen = first_seen(&handle);
            loop {
                std::thread::sleep(INDEX_POLL);
                check(&handle, &mut seen);
            }
        });
    if let Err(e) = spawned {
        log!("[holds] no holds thread: {e}; holds won't clear themselves or follow the CLI");
    }
}

/// The store's `data_version` as the thread starts (`None` with no store, or when it can't be
/// read: then the first poll only reads it).
fn first_seen<R: Runtime>(app: &AppHandle<R>) -> Option<i64> {
    app.try_state::<Store>()
        .and_then(|store| store.data_version().ok())
}

/// One poll: `changed` ("meta") when a hold was cleared or another process wrote to the store.
/// `seen` is the `data_version` the last poll read (`None` when none was read yet).
pub fn check<R: Runtime>(app: &AppHandle<R>, seen: &mut Option<i64>) {
    // No store: no holds.
    let Some(store) = app.try_state::<Store>() else {
        return;
    };
    let snapshot = app
        .try_state::<engine::Current>()
        .map(|c| c.get(Duration::ZERO))
        .unwrap_or_default();
    if poll(&store, &snapshot, now_ms(), seen) {
        emit_changed(app, "meta");
    }
}

/// `check` without the app: whether a hold was cleared or the store's `data_version` moved since
/// `seen`, which it updates.
pub fn poll(store: &Store, snapshot: &Snapshot, now: i64, seen: &mut Option<i64>) -> bool {
    let mut changed = false;
    // Read before this poll's own clears, which don't move it anyway.
    match store.data_version() {
        Ok(v) => {
            changed |= seen.is_some_and(|s| s != v);
            *seen = Some(v);
        }
        Err(e) => store.log_once(&format!("[holds] data_version: {}", e.kind())),
    }
    match store.clear_resumed_holds(&snapshot.sessions, now) {
        Ok(cleared) => changed |= cleared,
        Err(e) => store.log_once(&format!("[holds] clearing resumed holds: {}", e.kind())),
    }
    changed
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::json;
    use switchyard_core::model::MetaKind;
    use switchyard_core::store::DB_FILE;

    use switchyard_core::engine::Row;

    use super::*;

    /// A temp dir, removed on drop.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir =
                std::env::temp_dir().join(format!("switchyard-holds-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A snapshot with one live row: session `id` in `status` since `since`, its last prompt at
    /// `prompt`.
    fn snapshot(id: &str, status: &str, since: i64, prompt: i64) -> Snapshot {
        let mut row: Row = serde_json::from_value(json!({
            "id": id, "provider": "claude_code", "machine": "box", "account": "cli",
            "kind": "cli", "class": "personal", "project": "garden", "project_source": "cwd",
            "turns": 2, "archived": false, "dormant": false, "outcome": "ok", "prs": [],
            "pid": 42, "status": status, "status_since": since, "owner": null
        }))
        .unwrap();
        row.session.last_prompt_at = Some(prompt);
        Snapshot {
            at: 1,
            live: vec![row.clone()],
            sessions: Arc::new(vec![Arc::new(row)]),
        }
    }

    fn held(store: &Store, id: &str) -> bool {
        store
            .meta(MetaKind::Session, id)
            .unwrap()
            .is_some_and(|m| m.held_at.is_some())
    }

    #[test]
    fn a_poll_sees_the_clis_writes_and_clears_resumed_holds() {
        let dir = Dir::new("poll");
        let app = Store::open(&dir.0.join(DB_FILE)).unwrap();
        let idle = snapshot("s1", "idle", 50, 40);
        let mut seen = None;
        assert!(
            !poll(&app, &idle, 100, &mut seen),
            "first poll: nothing to compare"
        );
        assert!(!poll(&app, &idle, 100, &mut seen));
        // The app's own hold (the api's write): its changed comes from the api command.
        app.set_hold("s1", None, 100).unwrap();
        assert!(!poll(&app, &idle, 110, &mut seen));
        // The CLI holds another session over its own connection.
        let cli = Store::open(&dir.0.join(DB_FILE)).unwrap();
        cli.set_hold("s2", Some("a reply"), 120).unwrap();
        assert!(poll(&app, &idle, 130, &mut seen));
        assert!(!poll(&app, &idle, 140, &mut seen), "once");
        // s1 busy again without a new prompt (a background shell's re-stamp): kept.
        assert!(!poll(
            &app,
            &snapshot("s1", "busy", 150, 40),
            160,
            &mut seen
        ));
        assert!(held(&app, "s1"));
        // A prompt after its hold: cleared, announced.
        let prompted = snapshot("s1", "busy", 170, 170);
        assert!(poll(&app, &prompted, 180, &mut seen));
        assert!(!held(&app, "s1") && held(&app, "s2"));
        assert!(!poll(&app, &prompted, 190, &mut seen));
    }

    #[test]
    fn a_cli_hold_reaches_the_windows_as_a_meta_change() {
        use std::sync::Mutex;
        use tauri::Listener;
        use tauri::test::{mock_builder, mock_context, noop_assets};

        let dir = Dir::new("app");
        let db = dir.0.join(DB_FILE);
        let current = engine::Current::default();
        current.set(Arc::new(snapshot("s1", "idle", 50, 40)));
        let app = mock_builder()
            .manage(Store::open(&db).unwrap())
            .manage(current)
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let heard = Arc::new(Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&heard);
        app.listen(crate::CHANGED, move |e| {
            sink.lock().unwrap().push(e.payload().to_owned());
        });
        let handle = app.handle();
        // The thread starts, and the CLI writes before its first poll.
        let mut seen = first_seen(handle);
        assert!(seen.is_some());
        Store::open(&db)
            .unwrap()
            .set_hold("s1", Some("SY-12"), now_ms())
            .unwrap();
        check(handle, &mut seen);
        check(handle, &mut seen);
        assert_eq!(*heard.lock().unwrap(), [r#"{"source":"meta"}"#]);
        assert!(held(&app.state::<Store>(), "s1"));
    }
}
