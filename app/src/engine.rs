//! The engine on a background thread (spec §3 Engine): primed at launch, then ticked until the app
//! exits. Each snapshot goes into managed state (`Current`), which the `api` command answers from,
//! and a snapshot whose rows changed is announced with `changed`.
//!
//! Config: the defaults (`~/.claude`, `~/Projects`, the Claude desktop data dirs) until the
//! config file is read (phase 6).

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, RwLock};
use std::time::Instant;

use switchyard_core::engine::{Engine, Snapshot};
use switchyard_core::model::{Config, Paths};
use switchyard_core::platform::native;
use tauri::{AppHandle, Manager, Runtime};

use crate::{emit_changed, log};

/// The engine's latest snapshot (managed state).
#[derive(Default)]
pub struct Current(RwLock<Arc<Snapshot>>);

impl Current {
    pub fn get(&self) -> Arc<Snapshot> {
        match self.0.read() {
            Ok(s) => Arc::clone(&s),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    pub fn set(&self, snapshot: Arc<Snapshot>) {
        match self.0.write() {
            Ok(mut s) => *s = snapshot,
            Err(poisoned) => *poisoned.into_inner() = snapshot,
        }
    }
}

/// The current snapshot; empty before the engine's first one (or without managed state).
pub fn current<R: Runtime>(app: &AppHandle<R>) -> Arc<Snapshot> {
    app.try_state::<Current>()
        .map(|c| c.get())
        .unwrap_or_default()
}

/// Start the engine thread. Needs `Current` managed.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    let app = app.clone();
    let spawned = std::thread::Builder::new()
        .name("switchyard-engine".into())
        .spawn(move || run(app));
    if let Err(e) = spawned {
        log!("[engine] no engine thread: {e}");
    }
}

fn run<R: Runtime>(app: AppHandle<R>) {
    let Some(paths) = Paths::from_env() else {
        log!("[engine] HOME is not set: no sessions");
        return;
    };
    let mut engine = Engine::new(&Config::defaults(&paths), native());
    let t = Instant::now();
    let first = engine.prime(t);
    log!(
        "[engine] primed in {} ms: {} live, {} sessions",
        t.elapsed().as_millis(),
        first.live.len(),
        first.sessions.len()
    );
    for e in engine.errors() {
        log!("[engine] {e}");
    }
    publish(&app, &first, true);
    // Never stopped: the thread ends with the process.
    let stop = AtomicBool::new(false);
    engine.run(&stop, |snapshot, changed| publish(&app, snapshot, changed));
}

fn publish<R: Runtime>(app: &AppHandle<R>, snapshot: &Arc<Snapshot>, changed: bool) {
    if let Some(c) = app.try_state::<Current>() {
        c.set(Arc::clone(snapshot));
    }
    if changed {
        emit_changed(app, "engine");
    }
}
