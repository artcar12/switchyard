//! Switchyard's Tauri 2 shell (spec §3 app/): tray, single instance, autostart, the panel and
//! dashboard windows, and the one command the UI calls.
//!
//! The UI talks to the core through `api(method, path, body)`, which forwards to
//! `switchyard_core::api::api` and returns its `{ status, body }` envelope (ui/src/transport/tauri.ts
//! unwraps it). Every action, open and archive included, is a route on that seam; there are no
//! per-action commands. The `changed` event tells the UI to refetch.
//!
//! macOS activation: phase 1 stays a Regular app (Dock icon, app menu, Cmd-Tab), because the
//! dashboard is an ordinary window and the panel isn't the non-activating overlay yet (phase 3).
//! Launch still doesn't steal focus: `activate_ignoring_other_apps(false)` stops tao from forcing
//! the app frontmost before `setup`, so a login-item or background launch stays behind the
//! frontmost app, while a launch from Finder or the Dock is brought forward by LaunchServices.

mod autostart;
pub mod log;
mod tray;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;
use switchyard_core::api::ApiResponse;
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
    let mut res = switchyard_core::api::api(&method, &path, body.as_ref());
    autostart::patch_settings(&app, &method, &path, &mut res);
    if API_CALLS.fetch_add(1, Ordering::Relaxed) < LOGGED_API_CALLS {
        log!(
            "[api] {}: {method} {path} -> {}",
            webview.label(),
            res.status
        );
    }
    res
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

/// Show, unminimise and focus a window.
pub fn show_window<R: Runtime>(app: &AppHandle<R>, label: &str) {
    let Some(w) = app.get_webview_window(label) else {
        log!("[window] {label}: not found");
        return;
    };
    let r = w.unminimize().and(w.show()).and(w.set_focus());
    if let Err(e) = r {
        log!("[window] {label}: show failed: {e}");
    }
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
    let builder = builder.activate_ignoring_other_apps(false);

    let app = builder
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            None,
        ))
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
            // asynchronously at mount) is in place; the page refetches. Phase 2's engine snapshots
            // take over from here.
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
            // Always on top on macOS only; on Linux the panel is a normal window (spec §2).
            #[cfg(target_os = "macos")]
            if let Some(panel) = app.get_webview_window(PANEL)
                && let Err(e) = panel.set_always_on_top(true)
            {
                log!("[window] {PANEL}: always on top failed: {e}");
            }
            let handle = app.handle();
            match tray::build(handle) {
                Ok(()) => log!("[tray] built"),
                Err(e) => log!("[tray] build failed: {e}"),
            }
            set_waiting_count(handle, 0);

            // A logged check of the core round trip the UI makes first.
            let live = switchyard_core::api::api("GET", "/api/live", None);
            log!(
                "[api] self-check GET /api/live -> {} {}",
                live.status,
                live.body
            );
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

    use serde_json::{Value, json};
    use tauri::ipc::{CallbackFn, InvokeBody};
    use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder, mock_context, noop_assets};
    use tauri::webview::InvokeRequest;
    use tauri::{WebviewUrl, WebviewWindowBuilder};

    /// Invoke `cmd` with `args` over the mock IPC, as the UI's `invoke` does.
    fn invoke(cmd: &str, args: Value) -> Result<Value, Value> {
        let app = mock_builder()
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

    fn call(method: &str, path: &str, body: Value) -> Value {
        invoke(
            "api",
            json!({ "method": method, "path": path, "body": body }),
        )
        .expect("api command")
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
    fn api_passes_errors_through_in_the_envelope() {
        let res = call("GET", "/api/nope", Value::Null);
        assert_eq!(res["status"], 404);
        assert!(res["body"]["error"].is_string(), "{res}");
    }

    #[test]
    fn actions_go_through_the_api_seam() {
        let res = call(
            "POST",
            "/api/sessions/s1/archive",
            json!({ "archived": true }),
        );
        assert_eq!(res["status"], 200, "{res}");
        assert_eq!(res["body"], json!({ "ok": true }));
        for cmd in ["open", "archive"] {
            assert!(invoke(cmd, json!({ "id": "s1" })).is_err(), "{cmd}");
        }
    }
}
