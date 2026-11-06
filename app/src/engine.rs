//! The engine on a background thread (spec §3 Engine): primed at launch, then ticked until the app
//! exits. Each snapshot goes into managed state (`Current`), which the `api` command answers from,
//! and a snapshot whose rows changed is announced with `changed`.
//!
//! - Until the first snapshot, an api call waits for it (up to `PRIME_WAIT`), so a window that
//!   loads before the prime finishes doesn't show an empty list; the prime's `changed` covers a
//!   slower prime.
//! - The engine logs its errors and caught panics to the app log. If its loop ever ends (it
//!   shouldn't) or panics through, it is started again, after a pause that doubles up to
//!   `RESTART_MAX`.
//! - Each snapshot also sets the tray's waiting count (when it changed).
//! - Each snapshot whose rows changed is offered to the search thread (`search`), which keeps the
//!   store's search index in step, with the providers it holds in full (`Engine::full_index`);
//!   so is one whose set of those changed, so sessions removed while the app was off leave the
//!   index even when that scan changed no row. The offer is a swap under a lock: the tick never
//!   waits on it.
//! - Session holds (SY-42) are cleared and the CLI's writes noticed on their own thread
//!   (`holds`), from the latest snapshot, so the tick never waits on the DB for them either.
//! - App Nap: opted out on macOS for the life of the process (`hold_off_app_nap`). App Nap
//!   throttles the timers and CPU of an app with no visible window, so with the panel and
//!   dashboard hidden the 0.5 s live poll could slip by seconds and the tray count, which the user
//!   sees without any window (spec §2 Tray), would miss its 2 s. The poll is the engine's design
//!   (ccsessiond polled the same way as a service, never napped); the activity keeps it on time
//!   and doesn't keep the Mac awake.
//!
//! Config: `config.json` in the app data dir (spec §3 Config file), read at each engine start
//! and watched from then on (`Engine::watch_config`): an edit applies at the engine's next
//! poll; an edit with problems keeps the previous config, and the problems go to the log and,
//! through the managed `ConfigStatus`, to `/api/live`. Without a data dir, the defaults. The
//! per-project flips come from the managed `Flips`, which `setup` fills from the store and the
//! api's override route updates, and the shared project-classes file through the managed
//! `SharedClasses` (read in `setup`, watched by the engine like `config.json`, written by the
//! override route while it exists); the handles outlive an engine restart.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use switchyard_core::api::Ctx;
use switchyard_core::engine::{ConfigStatus, Engine, Flips, Reindex, SharedClasses, Snapshot};
use switchyard_core::model::{CONFIG_FILE, Config, ConfigWatch, Paths, config_migrate};
use switchyard_core::platform::native;
use switchyard_core::plugins::host::Runtime as PluginRuntime;
use switchyard_core::plugins::{active, shadow_pair, shadow_run, trust};
use switchyard_core::providers::panic_message;
use switchyard_core::providers::registry;
use switchyard_core::store::Store;
use tauri::{AppHandle, Manager, Runtime};

use crate::{emit_changed, holds, log, search, tray};

/// How long an api call waits for the engine's first snapshot.
pub const PRIME_WAIT: Duration = Duration::from_secs(3);

/// The longest pause before the engine is started again.
const RESTART_MAX: Duration = Duration::from_secs(60);

/// The engine's latest snapshot (managed state); `None` until the first one.
#[derive(Default)]
pub struct Current {
    snapshot: Mutex<Option<Arc<Snapshot>>>,
    ready: Condvar,
}

impl Current {
    fn lock(&self) -> MutexGuard<'_, Option<Arc<Snapshot>>> {
        self.snapshot.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The latest snapshot, waiting up to `wait` for the first one (empty if none comes).
    pub fn get(&self, wait: Duration) -> Arc<Snapshot> {
        let guard = self.lock();
        let (guard, _) = self
            .ready
            .wait_timeout_while(guard, wait, |s| s.is_none())
            .unwrap_or_else(|p| p.into_inner());
        guard.clone().unwrap_or_default()
    }

    pub fn set(&self, snapshot: Arc<Snapshot>) {
        *self.lock() = Some(snapshot);
        self.ready.notify_all();
    }
}

/// The current snapshot, waiting up to `PRIME_WAIT` for the first one; empty without managed
/// state.
pub fn current<R: Runtime>(app: &AppHandle<R>) -> Arc<Snapshot> {
    app.try_state::<Current>()
        .map(|c| c.get(PRIME_WAIT))
        .unwrap_or_default()
}

/// Start the engine thread. Needs `Current` managed.
pub fn start<R: Runtime>(app: &AppHandle<R>) {
    hold_off_app_nap();
    search::start(app);
    holds::start(app);
    let handle = app.clone();
    let spawned = std::thread::Builder::new()
        .name("switchyard-engine".into())
        .spawn(move || supervise(&handle));
    if let Err(e) = spawned {
        log!("[engine] no engine thread: {e}");
        // Api calls answer (empty) at once instead of waiting for a prime that won't come.
        publish(Some(app), &Arc::default(), false);
    }
}

/// Run the engine; start it again whenever it stops.
fn supervise<R: Runtime>(app: &AppHandle<R>) {
    let mut pause = Duration::from_secs(1);
    loop {
        let started = Instant::now();
        let stopped = catch_unwind(AssertUnwindSafe(|| run(app)));
        let ran = started.elapsed();
        match stopped {
            Ok(Stop::Never) => return,
            Ok(Stop::Returned) => log!("[engine] loop ended; restarting in {} s", pause.as_secs()),
            Err(p) => log!(
                "[engine] panicked: {}; restarting in {} s",
                panic_message(&*p),
                pause.as_secs()
            ),
        }
        std::thread::sleep(pause);
        // A run that lasted a while (the run alone, not the pause before the next) resets the
        // pause.
        pause = if ran > RESTART_MAX {
            Duration::from_secs(1)
        } else {
            (pause * 2).min(RESTART_MAX)
        };
    }
}

enum Stop {
    /// Nothing to run (no HOME): don't restart.
    Never,
    Returned,
}

/// Move a config file's legacy keys into `plugins` (plugin design §8), keeping the file as it was
/// beside it. Only logged when it fails: the file then reads as before, migrated in memory.
fn migrate_config(file: &std::path::Path) {
    match config_migrate::migrate_config_file(file) {
        Ok(moved) if moved.is_empty() => {}
        Ok(moved) => log!("[engine] config: moved {} into plugins", moved.join(", ")),
        Err(e) => log!("[engine] config: legacy keys not migrated: {e}"),
    }
}

fn run<R: Runtime>(app: &AppHandle<R>) -> Stop {
    let Some(paths) = Paths::from_env() else {
        log!("[engine] HOME is not set: no sessions");
        publish(Some(app), &Arc::default(), false);
        return Stop::Never;
    };
    let file = app
        .path()
        .app_data_dir()
        .ok()
        .map(|dir| dir.join(CONFIG_FILE));
    if let Some(file) = &file {
        migrate_config(file);
    }
    let watch = file.map(|f| ConfigWatch::new(f, paths.clone()));
    let status = app.try_state::<ConfigStatus>().map(|s| s.inner().clone());
    let (config, config_error, watch) = match watch {
        // After a restart over a file with problems: the last good config, not the defaults.
        Some(mut w) => {
            let (c, e) = status.clone().unwrap_or_default().starting_config(&mut w);
            (c, e, Some(w))
        }
        None => {
            log!("[engine] no app data dir: the default config, no config file");
            (Config::defaults(&paths), None, None)
        }
    };
    load_plugins(app, &config);
    let mut engine = Engine::new(&config, native());
    engine.set_log(|line| log!("{line}"));
    // How each reader is indexed (on change or polled, and why), for `switchyard doctor`.
    if let Ok(dir) = app.path().app_data_dir() {
        engine.set_watch_status(dir.join(switchyard_core::engine::WATCH_FILE));
    }
    attach_shadow(app, &mut engine, &config);
    // The reversed shadows' tees go when this run ends (returned or panicked), so their threads
    // write the counts as the engine stops, as the rollback's shadow does with the engine.
    let _tees = DetachTees;
    if let Some(status) = status {
        engine.set_config_status(status);
    }
    if let Some(flips) = app.try_state::<Flips>() {
        engine.set_flips(flips.inner().clone());
    }
    if let Some(classes) = app.try_state::<SharedClasses>() {
        engine.set_shared_classes(classes.inner().clone());
    }
    if let Some(w) = watch {
        log!("[engine] config file: {}", w.file().display());
        engine.watch_config(w, config_error);
    }
    // The api's archive route asks for an index re-read through the managed handle, which
    // outlives an engine restart.
    if let Some(r) = app.try_state::<Reindex>() {
        engine.set_reindex(r.inner().clone());
    }
    let full = engine.full_index();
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
    publish(Some(app), &first, true);
    let mut offered = full.providers();
    search::offer(app, &first, offered.clone());
    // A logged check of the round trip the UI makes first (status and row count only: the rows
    // are session content).
    let snapshot = current(app);
    let live = switchyard_core::api::api(&Ctx::new(&snapshot), "GET", "/api/live", None);
    let rows = live.body["sessions"].as_array().map_or(0, Vec::len);
    log!(
        "[api] self-check GET /api/live -> {} ({rows} rows)",
        live.status
    );
    // Never stopped: the thread ends with the process.
    let stop = AtomicBool::new(false);
    let mut plugins_looked = Instant::now();
    engine.run(&stop, |snapshot, changed| {
        publish(Some(app), snapshot, changed);
        // A plugin folder added, changed or removed, or a plugin turned on or off in the config,
        // is noticed within `PLUGINS_POLL` (the Plugins tab and an approval look at once).
        if plugins_looked.elapsed() >= PLUGINS_POLL {
            plugins_looked = Instant::now();
            if let Some(status) = app.try_state::<ConfigStatus>() {
                let cfg = status.current().unwrap_or_else(|| config.clone());
                active::reload(&cfg, &approvals(app));
            }
        }
        // Set with the snapshot on this thread (`Engine::rebuild`), so it describes this one.
        let providers = full.providers();
        if changed || providers != offered {
            offered.clone_from(&providers);
            search::offer(app, snapshot, providers);
        }
    });
    Stop::Returned
}

/// How often the engine thread looks at the plugin folders again.
const PLUGINS_POLL: Duration = Duration::from_secs(30);

/// The store's plugin approvals (none without a store, or when it can't be read: logged).
fn approvals<R: Runtime>(
    app: &AppHandle<R>,
) -> Vec<(String, switchyard_core::store::PluginApproval)> {
    let Some(store) = app.try_state::<Store>() else {
        return Vec::new();
    };
    store.plugin_approvals().unwrap_or_else(|e| {
        log!("[plugins] approvals: {e}; no third-party plugin loads");
        Vec::new()
    })
}

/// Find and register the plugins (plugin design §10): third-party ones in
/// `<app data dir>/plugins`, loaded once approved. No Deno runs until a plugin is called.
fn load_plugins<R: Runtime>(app: &AppHandle<R>, config: &Config) {
    let Ok(dir) = app.path().app_data_dir() else {
        return;
    };
    let host = active::host(
        dir.join("plugin-runtime"),
        Arc::new(|line: &str| log!("[plugins] {line}")),
    );
    let a = active::load(config, &approvals(app), active::dirs(Some(dir)), host);
    for i in &a.installed {
        log!("[plugins] {}: {:?}", i.id, a.state(i));
    }
}

/// Detaches every first-party agent's reversed-shadow tee when dropped.
struct DetachTees;

impl Drop for DetachTees {
    fn drop(&mut self) {
        for id in switchyard_core::providers::FIRST_PARTY {
            shadow_pair::detach(id);
        }
    }
}

/// Start a continuous shadow for each first-party agent, before the engine's first scan: while
/// its plugin reads it (the default since P6), the Rust reader beside the plugin is compared with
/// it (`plugins::shadow_pair`, fed by the engine's paired slot); under the rollback
/// (`plugins.<id>.reader: "rust"`) the plugin shadows the Rust reader (`plugins::shadow_run`).
/// None without Deno, where a plugin couldn't run and every pass would count as a failure. The
/// arrangement in effect at the start is the one compared: a later change of reader is served at
/// once and compared from the next start.
fn attach_shadow<R: Runtime>(app: &AppHandle<R>, engine: &mut Engine, config: &Config) {
    let (Some(a), Ok(dir)) = (active::get(), app.path().app_data_dir()) else {
        return;
    };
    let first_party: Vec<_> = a.installed.iter().filter(|i| i.beside_rust()).collect();
    if first_party.is_empty() {
        return;
    }
    if PluginRuntime::find_deno().is_none() {
        for i in first_party {
            log!(
                "[plugins] {}: no deno found, so the Rust reader reads and no shadow runs",
                i.id
            );
        }
        return;
    }
    for i in first_party {
        let Some(entry) = a.host.entry(&i.id) else {
            continue;
        };
        let id = entry.manifest.id;
        let file = shadow_run::counts_file(&dir, id);
        if i.reader() {
            if !trust::shadow_on(config, id) {
                log!(
                    "[plugins] {}: the plugin reads; no Rust shadow (shadow: false)",
                    i.id
                );
                continue;
            }
            if !registry::plugin_reads(id) {
                log!(
                    "[plugins] {}: the plugin can't run, so the Rust reader reads",
                    i.id
                );
                continue;
            }
            match shadow_pair::start(Arc::clone(&a.host), entry, file.clone()) {
                Ok(tee) => {
                    log!(
                        "[plugins] {}: the plugin reads; Rust reader shadow running, counts in {}",
                        i.id,
                        file.display()
                    );
                    shadow_pair::attach(tee);
                }
                Err(e) => log!("[plugins] {}: no shadow thread: {e}", i.id),
            }
            continue;
        }
        match shadow_run::start(
            Arc::clone(&a.host),
            entry,
            config,
            Arc::new(native()),
            file.clone(),
        ) {
            Ok(tee) => {
                log!(
                    "[plugins] {}: the Rust reader reads (reader: rust); plugin shadow running, counts in {}",
                    i.id,
                    file.display()
                );
                engine.set_shadow(tee);
            }
            Err(e) => log!("[plugins] {}: no shadow thread: {e}", i.id),
        }
    }
}

/// Keep macOS from napping the app (see the module docs). The activity is never ended.
#[cfg(target_os = "macos")]
fn hold_off_app_nap() {
    use objc2_foundation::{NSActivityOptions, NSProcessInfo, NSString};

    let activity = NSProcessInfo::processInfo().beginActivityWithOptions_reason(
        NSActivityOptions::UserInitiatedAllowingIdleSystemSleep,
        &NSString::from_str("Live session status in the tray and panel"),
    );
    std::mem::forget(activity);
    log!("[engine] App Nap: off (activity held)");
}

#[cfg(not(target_os = "macos"))]
fn hold_off_app_nap() {}

fn publish<R: Runtime>(app: Option<&AppHandle<R>>, snapshot: &Arc<Snapshot>, changed: bool) {
    let Some(app) = app else { return };
    if let Some(c) = app.try_state::<Current>() {
        c.set(Arc::clone(snapshot));
    }
    tray::show_waiting(app, tray::waiting(snapshot));
    if changed {
        emit_changed(app, "engine");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn get_waits_for_the_first_snapshot() {
        let current = Arc::new(Current::default());
        // None yet: empty after the wait.
        let t = Instant::now();
        assert_eq!(*current.get(Duration::from_millis(20)), Snapshot::empty());
        assert!(t.elapsed() >= Duration::from_millis(20));
        // Set from another thread while a call waits: it gets that one.
        let setter = Arc::clone(&current);
        let primed = Snapshot {
            at: 7,
            ..Snapshot::empty()
        };
        let sent = primed.clone();
        let h = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(20));
            setter.set(Arc::new(sent));
        });
        assert_eq!(*current.get(Duration::from_secs(10)), primed);
        h.join().unwrap();
        // Once set, no wait.
        let t = Instant::now();
        assert_eq!(current.get(Duration::from_secs(10)).at, 7);
        assert!(t.elapsed() < Duration::from_secs(1));
    }
}
