//! Start at login (Settings `autostart`, spec §7; off by default).
//!
//! The login item itself is the source of truth, not the stored setting (the login item can be
//! changed outside the app): the app overwrites `autostart` in the answers to GET /api/settings and
//! PUT /api/settings with the real state, and a PUT changes the login item only when its value
//! differs from that state. An unrelated settings save therefore can't flip it. Debug builds (`tauri dev`, `cargo run`) never write; they log what
//! they would have done, so a dev build can't register itself as a login item.

use serde_json::Value;
use switchyard_core::api::ApiResponse;
use tauri::{AppHandle, Manager, Runtime};
use tauri_plugin_autostart::AutoLaunchManager;

use crate::log;

/// Apply a settings answer's `autostart` and report the real state in it. Other answers pass
/// through untouched.
pub fn patch_settings<R: Runtime>(
    app: &AppHandle<R>,
    method: &str,
    path: &str,
    res: &mut ApiResponse,
) {
    let route = path.split('?').next().unwrap_or(path);
    if res.status != 200 || route.trim_end_matches('/') != "/api/settings" {
        return;
    }
    let Some(launcher) = app.try_state::<AutoLaunchManager>() else {
        return;
    };
    let Some(body) = res.body.as_object_mut() else {
        return;
    };
    let current = match launcher.is_enabled() {
        Ok(on) => on,
        Err(e) => {
            log!("[autostart] state unknown, left as is: {e}");
            return;
        }
    };
    let mut state = current;
    if method.eq_ignore_ascii_case("PUT")
        && let Some(want) = body.get("autostart").and_then(Value::as_bool)
        && want != current
    {
        if cfg!(debug_assertions) {
            log!("[autostart] debug build: not turning start at login {want}");
        } else {
            let r = if want {
                launcher.enable()
            } else {
                launcher.disable()
            };
            log!("[autostart] start at login {want}: {r:?}");
            state = launcher.is_enabled().unwrap_or(current);
        }
    }
    body.insert("autostart".into(), Value::Bool(state));
}
