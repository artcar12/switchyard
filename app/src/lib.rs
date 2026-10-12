//! Switchyard's Tauri 2 shell (spec §3 app/): tray, single instance, autostart, the panel and
//! dashboard windows, and the one command the UI calls.
//!
//! The UI talks to the core through `api(method, path, body)`, which forwards to
//! `switchyard_core::api::api` and returns its `{ status, body }` envelope (ui/src/transport/tauri.ts
//! unwraps it). Every action, open and archive included, is a route on that seam; there are no
//! per-action commands. The `changed` event tells the UI to refetch.
//!
//! The engine runs on its own thread (`engine`) from `setup` on; the `api` command answers from
//! its latest snapshot, and the thread emits `changed` when a snapshot's rows change. The `api`
//! command emits it too, to every window, after a write the other windows show (a settings save,
//! a pin, an archive), with the source "settings", "meta" or "archive".
//!
//! The store (spec §3 Store: settings and pins) is `switchyard.db` in the app data dir, opened in
//! `setup`. If it can't be opened the error is logged and the app runs without it: settings are
//! the defaults and nothing the UI saves is kept.
//!
//! The `api` command passes the core an `api::Ctx`: the snapshot, the store and `AppHost`, which
//! is the engine's `Reindex` handle (an archive asks it for an index re-read) and the core's
//! `Opener` (open a session, open the config file), built in `setup` with the real spawner, the
//! claude-open sidecar beside the app's executable (macOS) and `config.json` in the app data dir.
//! It also carries the engine's `Flips` (filled from the store in `setup`; a stored override sets
//! it), `ConfigStatus` (the config file's problems, for `/api/live`) and `SharedClasses` (the
//! shared project-classes file, spec §2: read in `setup`, after the one-off move of the stored
//! flips and `work_repos` into it, `classify::migrate_to_shared`; an override writes to it while
//! it exists).
//!
//! macOS activation: a Regular app (Dock icon, app menu, Cmd-Tab), because the dashboard is an
//! ordinary window. With the Overlay setting on, the panel is a non-activating NSPanel (`overlay`),
//! whose clicks don't activate the app whatever the policy. Launch doesn't steal focus either:
//! `activate_ignoring_other_apps(false)` stops tao from forcing the app frontmost before `setup`,
//! so a login-item or background launch stays behind the frontmost app, while a launch from
//! Finder or the Dock is brought forward by LaunchServices.

mod autostart;
pub mod engine;
pub mod log;
mod overlay;
mod search;
mod tray;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use switchyard_core::api::{ApiResponse, Ctx, Host, OpenResponse, OpenState};
use switchyard_core::classify::ClassFlips;
use switchyard_core::engine::{ConfigStatus, Flips, Reindex, Row, SharedClasses};
use switchyard_core::model::{
    CLASSES_LAST_GOOD_FILE, CONFIG_FILE, Class, Config, Paths, project_classes_file, read_config,
};
use switchyard_core::open::{FindEnv, OpenError, Opener, Os, SystemSpawner, script_dir};
use switchyard_core::store::{DB_FILE, Store};
use switchyard_core::summaries::{Runner, SUMMARY_WAIT, Summaries, load_config};
use tauri::ipc::Invoke;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, EventTarget, Manager, Runtime, Webview, WindowEvent};

pub use tray::set_waiting_count;

/// Window labels (tauri.conf.json `app.windows`).
pub const DASHBOARD: &str = "dashboard";
pub const PANEL: &str = "panel";

/// The event that tells the UI its data changed.
pub const CHANGED: &str = "changed";

/// The first this-many api calls are logged, so a launch shows the UI reached the backend without
/// logging every poll afterwards.
const LOGGED_API_CALLS: usize = 32;
static API_CALLS: AtomicUsize = AtomicUsize::new(0);

/// One REST-shaped call into the core (spec §3 transport seam).
#[tauri::command]
async fn api<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    method: String,
    path: String,
    body: Option<Value>,
) -> ApiResponse {
    // Off the async runtime: it may wait (briefly) for the engine's first snapshot, and it reads
    // and writes the DB and desktop records.
    let handle = app.clone();
    let (m, p) = (method.clone(), path.clone());
    let answered = tauri::async_runtime::spawn_blocking(move || {
        let snapshot = engine::current(&handle);
        let store = handle.try_state::<Store>();
        let reindex = handle.try_state::<Reindex>();
        let opener = handle.try_state::<Opener>();
        let flips = handle.try_state::<Flips>();
        let config = handle.try_state::<ConfigStatus>();
        let summaries = handle.try_state::<Summaries>();
        let classes = handle.try_state::<SharedClasses>();
        let host = AppHost {
            reindex: reindex.as_ref().map(|r| r.inner()),
            opener: opener.as_ref().map(|o| o.inner()),
            flips: flips.as_ref().map(|f| f.inner()),
            config: config.as_ref().map(|c| c.inner()),
            summaries: summaries.as_ref().map(|s| s.inner()),
            classes: classes.as_ref().map(|c| c.inner()),
        };
        let ctx = Ctx::new(&snapshot)
            .with_store(store.as_ref().map(|s| s.inner()))
            .with_host(&host);
        switchyard_core::api::api(&ctx, &m, &p, body.as_ref())
    })
    .await;
    // The log gets the route without its query string (a search's words are session-like text).
    let route = path.split('?').next().unwrap_or_default();
    // A panic's message may quote session content: neither the log nor the answer repeats it.
    let mut res = answered.unwrap_or_else(|_| {
        log!("[api] {method} {route}: the call panicked");
        ApiResponse {
            status: 500,
            body: serde_json::json!({ "error": "the api call failed" }),
        }
    });
    autostart::patch_settings(&app, &method, &path, &mut res);
    overlay::follow_settings(&app, &method, &path, &res);
    // Another window (the dashboard's Settings, the panel) may hold the old values: tell every
    // window, so the next save there doesn't write them back.
    if let Some(source) = write_source(&method, &path, res.status) {
        emit_changed(&app, source);
    }
    if API_CALLS.fetch_add(1, Ordering::Relaxed) < LOGGED_API_CALLS {
        log!(
            "[api] {}: {method} {route} -> {}",
            webview.label(),
            res.status
        );
    }
    res
}

/// The api's host in the app: the engine's re-read, flips and config-status handles, the opener
/// and the summary runs, each `None` when not managed (tests): no re-read, flips not applied, no
/// config error, opens refused with 501 `open_unavailable` and summary runs with 501
/// `summaries_unavailable`, no shared project-classes file.
struct AppHost<'a> {
    reindex: Option<&'a Reindex>,
    opener: Option<&'a Opener>,
    flips: Option<&'a Flips>,
    config: Option<&'a ConfigStatus>,
    summaries: Option<&'a Summaries>,
    classes: Option<&'a SharedClasses>,
}

impl Host for AppHost<'_> {
    fn reindex(&self) {
        if let Some(r) = self.reindex {
            r.request();
        }
    }

    fn open(&self, row: &Row) -> Result<OpenResponse, OpenError> {
        self.opener.ok_or_else(OpenError::unavailable)?.open(row)
    }

    fn open_config(&self) -> Result<(), OpenError> {
        self.opener
            .ok_or_else(OpenError::unavailable)?
            .open_config()
    }

    fn open_state(&self, token: &str) -> Result<OpenState, OpenError> {
        self.opener
            .ok_or_else(OpenError::unavailable)?
            .open_state(token)
    }

    fn summaries(&self) -> Option<&Summaries> {
        self.summaries
    }

    fn class_flips_changed(&self, flips: ClassFlips) {
        if let Some(f) = self.flips {
            f.set(flips);
        }
    }

    fn config_error(&self) -> Option<String> {
        self.config.and_then(ConfigStatus::error)
    }

    fn class_flip_stored(&self, key: &str, class: Option<Class>) {
        if let Some(f) = self.flips {
            f.change(key, class);
        }
    }

    fn class_config(&self) -> Option<Config> {
        self.config.and_then(ConfigStatus::current)
    }

    fn project_classes(&self) -> Option<SharedClasses> {
        self.classes.cloned()
    }
}

/// claude-open where Tauri puts an `externalBin` sidecar: beside the app's executable (macOS
/// only; `None` elsewhere). Whether it is there is checked at each open.
fn sidecar() -> Option<PathBuf> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let exe = tauri::utils::platform::current_exe().ok()?;
    Some(exe.parent()?.join("claude-open"))
}

/// The opener for this machine: the real spawner, `config.json` in `data_dir` (none without
/// one), resume scripts where R3 puts them, the agent search from `HOME`, `PATH` and `SHELL`.
pub fn opener(data_dir: Option<&Path>) -> Opener {
    let os = Os::native();
    let home = Paths::from_env().map(|p| p.home).unwrap_or_default();
    let run_dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from);
    let scripts = script_dir(os, &std::env::temp_dir(), run_dir.as_deref());
    let mut opener = Opener::new(
        os,
        FindEnv::from_env(home),
        Box::new(SystemSpawner),
        scripts,
    )
    .with_sidecar(sidecar())
    .with_config_file(data_dir.map(|d| d.join(CONFIG_FILE)));
    opener.set_log(|line| log!("{line}"));
    opener
}

/// Summary runs (spec §5 phase 7) for this app: the real spawner, the engine's config at each
/// run (the one its providers drop summary runs by; before the engine has one, `config.json` in
/// `data_dir`, or the defaults without one), the provider's program found as Open finds it, the
/// result saved to the store, and `changed` ("summary") when a run ends.
pub fn summaries<R: Runtime>(app: &AppHandle<R>, data_dir: Option<&Path>) -> Summaries {
    let file = data_dir.map(|d| d.join(CONFIG_FILE));
    let (reading, finding, saving, telling) = (app.clone(), app.clone(), app.clone(), app.clone());
    Summaries::new(Runner {
        spawner: Box::new(SystemSpawner),
        config: Box::new(move || {
            let engine = reading
                .try_state::<ConfigStatus>()
                .and_then(|s| s.current());
            match engine {
                Some(c) => Ok(c),
                None => load_config(file.as_deref(), Paths::from_env().as_ref()),
            }
        }),
        resolve: Box::new(move |provider, word| {
            let opener = finding
                .try_state::<Opener>()
                .ok_or("no opener in this app")?;
            opener.program_path(provider, word).map_err(|e| e.detail)
        }),
        save: Box::new(move |key, topic| {
            let store = saving
                .try_state::<Store>()
                .ok_or("no store: the summary can't be kept")?;
            store.put_topic(key, topic).map_err(|e| e.kind())
        }),
        done: Box::new(move |_key| emit_changed(&telling, "summary")),
        log: Box::new(|line| log!("{line}")),
        wait: SUMMARY_WAIT,
    })
}

/// The `changed` source for an answer that stored something other windows show: a settings save,
/// a pin or other meta change, an archive. None for reads and refusals. (The engine announces
/// what it sees itself, with source "engine".)
fn write_source(method: &str, path: &str, status: u16) -> Option<&'static str> {
    if status != 200 {
        return None;
    }
    let route = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    match (method.to_ascii_uppercase().as_str(), route) {
        ("PUT", "/api/settings") => Some("settings"),
        ("POST", "/api/meta") => Some("meta"),
        ("POST", "/api/override") => Some("override"),
        // A switch, or a run started (its end is announced by the run itself).
        ("POST" | "PUT", r) if r.starts_with("/api/projects/") && r.ends_with("/summary") => {
            Some("summary")
        }
        ("POST", r) if r.starts_with("/api/sessions/") && r.ends_with("/archive") => {
            Some("archive")
        }
        _ => None,
    }
}

/// The app's command handler, shared by `run` and the tests.
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![api]
}

#[derive(Clone, Serialize)]
struct Changed<'a> {
    source: &'a str,
}

/// Tell every window to refetch. `source` says why (passed as the payload).
pub fn emit_changed<R: Runtime>(app: &AppHandle<R>, source: &str) {
    if let Err(e) = app.emit(CHANGED, Changed { source }) {
        log!("[event] {CHANGED} ({source}) failed: {e}");
    }
}

/// Show, unminimise and focus a window. The overlay panel is only brought to the front: focusing
/// it would activate the app.
pub fn show_window<R: Runtime>(app: &AppHandle<R>, label: &str) {
    #[cfg(target_os = "macos")]
    if label == PANEL && overlay::show(app) {
        return;
    }
    let Some(w) = app.get_webview_window(label) else {
        log!("[window] {label}: not found");
        return;
    };
    let r = w.unminimize().and(w.show()).and(w.set_focus());
    if let Err(e) = r {
        log!("[window] {label}: show failed: {e}");
    }
}

/// Open the store in `dir` (the app data dir), with its errors going to the app log. `None` (logged)
/// when it can't be opened: the api then answers with the default settings and keeps nothing.
pub fn open_store(dir: &Path) -> Option<Store> {
    let path = dir.join(DB_FILE);
    match Store::open(&path) {
        Ok(mut store) => {
            store.set_log(|line| log!("{line}"));
            log!("[store] opened {}", path.display());
            Some(store)
        }
        Err(e) => {
            log!(
                "[store] can't open {}: {e}; running with the default settings, nothing is kept",
                path.display()
            );
            None
        }
    }
}

/// The engine's flips handle, filled from the managed store's flips. When they can't be read the
/// engine tries again every `INDEX_POLL` (and reports it) until they can, or until an override
/// stores and sets them (`Flips::load`).
pub fn flips_from(app: &AppHandle) -> Flips {
    let flips = Flips::default();
    let handle = app.clone();
    let read = move || match handle.try_state::<Store>() {
        Some(store) => store.class_overrides().map_err(|e| e.to_string()),
        None => Err("no store".to_owned()),
    };
    match flips.load(read) {
        Ok(n) => log!("[store] {n} class flips"),
        Err(e) => log!("[store] class flips: {e}; none applied until a read succeeds"),
    }
    flips
}

/// The shared project-classes file (spec §2) for this app: first the one-off move of the
/// store's flips and `config.json`'s `work_repos` into it (`classify::migrate_to_shared`, only
/// when the file exists and the config checks out; otherwise a later launch tries), then the
/// handle, read now, with the last good copy in `data_dir`. Logs counts, never the entries.
pub fn shared_classes(
    paths: &Paths,
    store: Option<&Store>,
    data_dir: Option<&Path>,
) -> SharedClasses {
    let file = project_classes_file(paths);
    if let (Some(store), Some(dir)) = (store, data_dir) {
        match read_config(&dir.join(CONFIG_FILE), paths) {
            Ok(cfg) => {
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX));
                match switchyard_core::classify::migrate_to_shared(
                    store,
                    &file,
                    &cfg.work_repos,
                    now,
                ) {
                    Ok(Some(m)) => log!(
                        "[classes] moved the class flips and work_repos into {}: {} added, {} \
                         personal flips left as the file says",
                        file.display(),
                        m.added,
                        m.left
                    ),
                    Ok(None) => {}
                    Err(e) => log!("[classes] not moved into {} yet: {e}", file.display()),
                }
            }
            Err(_) => {
                log!("[classes] config.json has problems: the flips are moved at a later launch")
            }
        }
    }
    let classes = SharedClasses::open(
        file.clone(),
        data_dir.map(|d| d.join(CLASSES_LAST_GOOD_FILE)),
    );
    match (classes.rules(), classes.error()) {
        (_, Some(e)) => log!("[classes] {}: {e}", file.display()),
        (Some(r), None) => log!("[classes] {}: {}", file.display(), r.describe()),
        (None, None) => log!(
            "[classes] {}: not found; classifying with config.json and the per-project flips",
            file.display()
        ),
    }
    classes
}

/// Single instance needs a D-Bus session bus on Linux; without one the plugin can't start, so it is
/// left out there (logged) rather than taking the app down.
fn single_instance_available() -> bool {
    !cfg!(target_os = "linux") || std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some()
}

pub fn run() {
    log!("[app] start: switchyard {}", switchyard_core::VERSION);

    let mut builder = tauri::Builder::default();
    // Must be the first plugin: a second launch hands its argv to this process and exits.
    if single_instance_available() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            log!(
                "[single-instance] second launch ({} args): focusing the dashboard",
                argv.len()
            );
            show_window(app, DASHBOARD);
        }));
    } else {
        log!("[single-instance] no DBUS_SESSION_BUS_ADDRESS: running without single instance");
    }
    #[cfg(target_os = "macos")]
    let builder = builder
        .activate_ignoring_other_apps(false)
        .plugin(tauri_nspanel::init());

    let app = builder
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(engine::Current::default())
        .manage(Reindex::default())
        .manage(ConfigStatus::default())
        .invoke_handler(handler())
        .on_window_event(|window, event| {
            // Closing a window hides it; the tray brings it back, Quit exits.
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if let Err(e) = window.hide() {
                    log!("[window] {}: hide failed: {e}", window.label());
                }
            }
        })
        .on_page_load(|webview, payload| {
            if payload.event() != PageLoadEvent::Finished {
                return;
            }
            let label = webview.label().to_owned();
            log!("[window] {label}: loaded {}", payload.url());
            // One `changed` per page load, a moment later so the page's listener (registered
            // asynchronously at mount) is in place; the page refetches. The engine's `changed`
            // events take over from there.
            let app = webview.app_handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(1));
                let target = EventTarget::webview_window(label.as_str());
                if let Err(e) = app.emit_to(target, CHANGED, Changed { source: "load" }) {
                    log!("[event] {CHANGED} to {label} failed: {e}");
                }
            });
        })
        .setup(|app| {
            match app.path().app_log_dir().map(|d| log::open(&d)) {
                Ok(Ok(path)) => log!(
                    "[app] {} {} ({}) logging to {}",
                    app.package_info().name,
                    switchyard_core::VERSION,
                    app.config().identifier,
                    path.display()
                ),
                Ok(Err(e)) => log!("[app] no log file: {e}"),
                Err(e) => log!("[app] no log dir: {e}"),
            }
            for label in [DASHBOARD, PANEL] {
                let found = app.get_webview_window(label).is_some();
                log!("[window] {label}: created={found}");
            }
            let handle = app.handle();
            match tray::build(handle) {
                Ok(()) => log!("[tray] built"),
                Err(e) => log!("[tray] build failed: {e}"),
            }
            tray::show_waiting(handle, 0);
            let data_dir = match app.path().app_data_dir() {
                Ok(dir) => {
                    if let Some(store) = open_store(&dir) {
                        app.manage(store);
                        app.manage(flips_from(handle));
                    }
                    Some(dir)
                }
                Err(e) => {
                    log!("[store] no app data dir: {e}; running with the default settings");
                    None
                }
            };
            if let Some(paths) = Paths::from_env() {
                let store = app.try_state::<Store>();
                let store = store.as_ref().map(|s| s.inner());
                app.manage(shared_classes(&paths, store, data_dir.as_deref()));
            }
            app.manage(opener(data_dir.as_deref()));
            app.manage(summaries(handle, data_dir.as_deref()));
            // The Overlay setting as stored (macOS; spec §2); later saves apply it through the api
            // command.
            overlay::sync(handle);
            // The engine thread logs the api self-check after its prime.
            engine::start(handle);
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building the Switchyard app");

    app.run(|_app, _event| {
        // Dock icon clicked with every window hidden: bring the dashboard back.
        #[cfg(target_os = "macos")]
        if let tauri::RunEvent::Reopen {
            has_visible_windows: false,
            ..
        } = _event
        {
            show_window(_app, DASHBOARD);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;

    use serde_json::{Value, json};
    use switchyard_core::engine::Snapshot;
    use switchyard_core::store::{DB_FILE, Store};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets};
    use tauri::webview::InvokeRequest;
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    /// Invoke `cmd` with `args` over the mock IPC, as the UI's `invoke` does, with the engine's
    /// current snapshot set to `snapshot` (none managed when `None`).
    fn invoke_with(snapshot: Option<Snapshot>, cmd: &str, args: Value) -> Result<Value, Value> {
        invoke_in(snapshot, None, cmd, args)
    }

    /// `invoke_with`, with `store` managed (none when `None`).
    fn invoke_in(
        snapshot: Option<Snapshot>,
        store: Option<Store>,
        cmd: &str,
        args: Value,
    ) -> Result<Value, Value> {
        let mut builder = mock_builder();
        if let Some(s) = snapshot {
            let current = super::engine::Current::default();
            current.set(Arc::new(s));
            builder = builder.manage(current);
        }
        if let Some(store) = store {
            builder = builder.manage(store);
        }
        let app = builder
            .invoke_handler(super::handler())
            .build(mock_context(noop_assets()))
            .expect("mock app");
        let webview = WebviewWindowBuilder::new(&app, super::DASHBOARD, WebviewUrl::default())
            .build()
            .expect("mock window");
        get_ipc_response(
            &webview,
            InvokeRequest {
                cmd: cmd.into(),
                callback: CallbackFn(0),
                error: CallbackFn(1),
                url: webview.url().expect("webview url"),
                body: InvokeBody::Json(args),
                headers: Default::default(),
                invoke_key: INVOKE_KEY.to_string(),
            },
        )
        .map(|b| b.deserialize::<Value>().expect("json response"))
    }

    fn invoke(cmd: &str, args: Value) -> Result<Value, Value> {
        invoke_with(None, cmd, args)
    }

    fn call(method: &str, path: &str, body: Value) -> Value {
        invoke(
            "api",
            json!({ "method": method, "path": path, "body": body }),
        )
        .expect("api command")
    }

    #[test]
    fn api_answers_from_the_engine_snapshot() {
        let row = json!({
            "id": "s1", "provider": "claude_code", "machine": "box", "account": "cli",
            "kind": "cli", "class": "personal", "project": "garden", "project_source": "cwd",
            "turns": 2, "archived": false, "dormant": false, "outcome": "ok", "prs": [],
            "pid": 42, "status": "waiting", "owner": null
        });
        let snapshot: Snapshot = serde_json::from_value(json!({
            "at": 1, "live": [row.clone()], "sessions": [row]
        }))
        .expect("snapshot");
        let args = |path: &str| json!({ "method": "GET", "path": path, "body": null });
        let live = invoke_with(Some(snapshot.clone()), "api", args("/api/live")).unwrap();
        assert_eq!(live["body"]["sessions"][0]["id"], "s1");
        assert_eq!(live["body"]["sessions"][0]["status"], "waiting");
        let list = invoke_with(Some(snapshot), "api", args("/api/sessions")).unwrap();
        assert_eq!(list["body"]["total"], 1);
        assert_eq!(list["body"]["sessions"][0]["project_key"], "garden");
    }

    #[test]
    fn api_live_round_trip_returns_the_empty_snapshot() {
        let res = call("GET", "/api/live", Value::Null);
        // Exactly the envelope ui/src/transport/tauri.ts unwraps: { status, body }.
        let keys: BTreeSet<&str> = res
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, BTreeSet::from(["body", "status"]));
        assert_eq!(res["status"], 200);
        let body = &res["body"];
        assert!(body["now"].as_i64().is_some_and(|n| n > 0), "{body}");
        for k in ["sessions", "open_items", "pinned"] {
            assert_eq!(body[k], json!([]), "{k}");
        }
    }

    #[test]
    fn writes_name_their_changed_source() {
        use super::write_source;
        assert_eq!(write_source("PUT", "/api/settings", 200), Some("settings"));
        assert_eq!(write_source("PUT", "/api/settings/", 200), Some("settings"));
        assert_eq!(write_source("POST", "/api/meta", 200), Some("meta"));
        assert_eq!(write_source("POST", "/api/override", 200), Some("override"));
        assert_eq!(
            write_source("POST", "/api/sessions/s%201/archive", 200),
            Some("archive")
        );
        assert_eq!(
            write_source("PUT", "/api/projects/a%2Fb/summary", 200),
            Some("summary")
        );
        assert_eq!(
            write_source("POST", "/api/projects/a%2Fb/summary", 200),
            Some("summary")
        );
        assert_eq!(write_source("POST", "/api/projects/a/summary", 409), None);
        assert_eq!(write_source("GET", "/api/projects/a/summary", 200), None);
        // Reads, refusals and other routes announce nothing.
        assert_eq!(write_source("GET", "/api/settings", 200), None);
        assert_eq!(write_source("PUT", "/api/settings", 400), None);
        assert_eq!(write_source("POST", "/api/sessions/s1/archive", 409), None);
        assert_eq!(write_source("POST", "/api/sessions/s1/open", 200), None);
        assert_eq!(write_source("GET", "/api/live", 200), None);
    }

    #[test]
    fn api_passes_errors_through_in_the_envelope() {
        let res = call("GET", "/api/nope", Value::Null);
        assert_eq!(res["status"], 404);
        assert!(res["body"]["error"].is_string(), "{res}");
    }

    #[test]
    fn actions_go_through_the_api_seam() {
        // The empty snapshot has no session s1: the archive route answers, with ccsession's code.
        let res = call(
            "POST",
            "/api/sessions/s1/archive",
            json!({ "archived": true }),
        );
        assert_eq!(res["status"], 404, "{res}");
        assert_eq!(res["body"]["code"], "not_found");
        for cmd in ["open", "archive"] {
            assert!(invoke(cmd, json!({ "id": "s1" })).is_err(), "{cmd}");
        }
        // No opener managed: open answers its refusals in the envelope too.
        let res = call("POST", "/api/sessions/s1/open", Value::Null);
        assert_eq!(
            (res["status"].clone(), res["body"]["code"].clone()),
            (json!(404), json!("not_found"))
        );
        let res = call("POST", "/api/config/open", Value::Null);
        assert_eq!(res["status"], 501, "{res}");
        assert_eq!(res["body"]["code"], "open_unavailable");
    }

    /// A temp dir, removed on drop.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir =
                std::env::temp_dir().join(format!("switchyard-app-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn settings_and_pins_survive_a_restart_through_the_store() {
        let dir = Dir::new("restart");
        let mut settings = call("GET", "/api/settings", Value::Null)["body"].clone();
        settings["skin"] = "starship".into();
        settings["animations"] = (!settings["animations"].as_bool().unwrap()).into();
        let api = |method: &str, path: &str, body: Value| json!({ "method": method, "path": path, "body": body });
        // First run.
        let store = super::open_store(&dir.0).expect("store");
        let put = invoke_in(
            None,
            Some(store),
            "api",
            api("PUT", "/api/settings", settings.clone()),
        );
        assert_eq!(put.unwrap()["status"], 200);
        let store = super::open_store(&dir.0).expect("store");
        let pin = json!({ "kind": "session", "ref": "s1", "pinned": true });
        let res = invoke_in(None, Some(store), "api", api("POST", "/api/meta", pin)).unwrap();
        assert_eq!(res["body"]["meta"]["pinned"], true);
        // After a restart: a new app over the same DB.
        assert!(dir.0.join(DB_FILE).is_file());
        let store = super::open_store(&dir.0).expect("store");
        let got = invoke_in(
            None,
            Some(store),
            "api",
            api("GET", "/api/settings", Value::Null),
        );
        assert_eq!(got.unwrap()["body"], settings);
        let store = super::open_store(&dir.0).expect("store");
        let live = invoke_in(
            None,
            Some(store),
            "api",
            api("GET", "/api/live", Value::Null),
        );
        let pinned = &live.unwrap()["body"]["pinned"];
        assert_eq!(pinned[0]["ref"], "s1");
        assert_eq!(pinned[0]["pinned"], true);
    }

    #[test]
    fn an_unreadable_db_falls_back_to_the_defaults() {
        let dir = Dir::new("unreadable");
        std::fs::create_dir_all(&dir.0).unwrap();
        std::fs::write(
            dir.0.join(DB_FILE),
            "not a database, only text in its place",
        )
        .unwrap();
        assert!(super::open_store(&dir.0).is_none());
        // No store managed: the defaults, and a PUT is echoed but not kept.
        let defaults = call("GET", "/api/settings", Value::Null);
        assert_eq!(defaults["status"], 200);
        let mut s = defaults["body"].clone();
        s["skin"] = "starship".into();
        let put = call("PUT", "/api/settings", s.clone());
        assert_eq!(put["body"], s);
        assert_eq!(
            call("GET", "/api/settings", Value::Null)["body"],
            defaults["body"]
        );
    }
}
