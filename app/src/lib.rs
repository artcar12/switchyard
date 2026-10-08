//! Switchyard's Tauri 2 shell (spec §3 app/): tray, single instance, autostart, the panel and
//! dashboard windows, and the commands the UI calls.
//!
//! The UI talks to the core through one command, `api(method, path, body)`, which forwards to
//! `switchyard_core::api::api` and returns its `{ status, body }` envelope unchanged
//! (ui/src/transport/tauri.ts unwraps it). `open(id)` and `archive(id, flag)` are phase 4 stubs.
//! The `changed` event tells the UI to refetch.
//!
//! macOS activation: phase 1 stays a Regular app (Dock icon, app menu, Cmd-Tab), because the
//! dashboard is an ordinary window and the panel isn't the non-activating overlay yet (phase 3).
//! Launch still doesn't steal focus: `activate_ignoring_other_apps(false)` stops tao from forcing
//! the app frontmost before `setup`, so a login-item or background launch stays behind the
//! frontmost app, while a launch from Finder or the Dock is brought forward by LaunchServices.

pub mod log;
mod tray;

use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;
use serde_json::Value;
use switchyard_core::api::{ApiResponse, OkResponse, OpenResponse};
use tauri::ipc::Invoke;
use tauri::webview::PageLoadEvent;
use tauri::{AppHandle, Emitter, Manager, Runtime, Webview, WindowEvent};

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

/// A command failure, shaped as the UI's transport reads it: an HTTP-style status and a message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CommandError {
    pub status: u16,
    pub error: String,
}

impl CommandError {
    fn not_implemented(what: &str, phase: u8) -> Self {
        CommandError {
            status: 501,
            error: format!("{what} is not implemented yet (phase {phase})"),
        }
    }
}

/// One REST-shaped call into the core (spec §3 transport seam).
#[tauri::command]
async fn api<R: Runtime>(
    app: AppHandle<R>,
    webview: Webview<R>,
    method: String,
    path: String,
    body: Option<Value>,
) -> ApiResponse {
    let res = switchyard_core::api::api(&method, &path, body.as_ref());
    if API_CALLS.fetch_add(1, Ordering::Relaxed) < LOGGED_API_CALLS {
        log!(
            "[api] {}: {method} {path} -> {}",
            webview.label(),
            res.status
        );
    }
    if res.status == 200
        && method.eq_ignore_ascii_case("PUT")
        && is_settings(&path)
        && let Some(on) = res.body.get("autostart").and_then(Value::as_bool)
    {
        sync_autostart(&app, on);
    }
    res
}

fn is_settings(path: &str) -> bool {
    let route = path.split('?').next().unwrap_or(path);
    route.trim_end_matches('/') == "/api/settings"
}

/// Open a session in its owning app or a terminal. Phase 4.
#[tauri::command]
async fn open(id: String) -> Result<OpenResponse, CommandError> {
    let _ = id;
    Err(CommandError::not_implemented("open", 4))
}

/// Set or clear a Claude desktop record's archive flag. Phase 4.
#[tauri::command]
async fn archive(id: String, flag: bool) -> Result<OkResponse, CommandError> {
    let _ = (id, flag);
    Err(CommandError::not_implemented("archive", 4))
}

/// The app's command handler, shared by `run` and the tests.
pub fn handler<R: Runtime>() -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![api, open, archive]
}

/// Tell every window to refetch. `source` says why (logged and passed as the payload).
pub fn emit_changed<R: Runtime>(app: &AppHandle<R>, source: &str) {
    #[derive(Clone, Serialize)]
    struct Changed<'a> {
        source: &'a str,
    }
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

/// Turn start-at-login on or off (Settings `autostart`, spec §7; off by default). Settings are not
/// stored yet, so this runs only when the UI saves settings; it acts only on a change.
fn sync_autostart<R: Runtime>(app: &AppHandle<R>, on: bool) {
    use tauri_plugin_autostart::{AutoLaunchManager, ManagerExt};
    if app.try_state::<AutoLaunchManager>().is_none() {
        return;
    }
    let launcher = app.autolaunch();
    match launcher.is_enabled() {
        Ok(cur) if cur == on => {}
        Ok(_) => {
            let r = if on {
                launcher.enable()
            } else {
                launcher.disable()
            };
            log!("[autostart] set {on}: {r:?}");
        }
        Err(e) => log!("[autostart] state unknown: {e}"),
    }
}

pub fn run() {
    log!("[app] start: switchyard {}", switchyard_core::VERSION);

    let builder = tauri::Builder::default();
    // Must be the first plugin: a second launch hands its argv to this process and exits.
    let builder = builder.plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
        log!(
            "[single-instance] second launch ({} args): focusing the dashboard",
            argv.len()
        );
        show_window(app, DASHBOARD);
    }));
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
            if payload.event() == PageLoadEvent::Finished {
                log!("[window] {}: loaded {}", webview.label(), payload.url());
            }
        })
        .setup(|app| {
            match app.path().app_log_dir().map(|d| log::open(&d)) {
                Ok(Ok(path)) => log!(
                    "[app] switchyard {} logging to {}",
                    switchyard_core::VERSION,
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
            set_waiting_count(handle, 0);

            // A logged check of the core round trip the UI makes first.
            let live = switchyard_core::api::api("GET", "/api/live", None);
            log!(
                "[api] self-check GET /api/live -> {} {}",
                live.status,
                live.body
            );
            emit_changed(handle, "startup");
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

    #[test]
    fn api_live_round_trip_returns_the_empty_snapshot() {
        let res = invoke(
            "api",
            json!({ "method": "GET", "path": "/api/live", "body": null }),
        )
        .expect("api command");
        // Exactly the envelope ui/src/transport/tauri.ts unwraps: { status, body }.
        let keys: Vec<&str> = res
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["body", "status"]);
        assert_eq!(res["status"], 200);
        let body = &res["body"];
        assert!(body["now"].as_i64().is_some_and(|n| n > 0), "{body}");
        for k in ["sessions", "open_items", "pinned"] {
            assert_eq!(body[k], json!([]), "{k}");
        }
    }

    #[test]
    fn api_passes_errors_through_in_the_envelope() {
        let res = invoke(
            "api",
            json!({ "method": "GET", "path": "/api/nope", "body": null }),
        )
        .expect("api command");
        assert_eq!(res["status"], 404);
        assert!(res["body"]["error"].is_string(), "{res}");
    }

    #[test]
    fn open_and_archive_are_not_implemented() {
        for (cmd, args) in [
            ("open", json!({ "id": "s1" })),
            ("archive", json!({ "id": "s1", "flag": true })),
        ] {
            let err = invoke(cmd, args).expect_err(cmd);
            assert_eq!(err["status"], 501, "{cmd}: {err}");
            assert!(err["error"].is_string(), "{cmd}: {err}");
        }
    }
}
