//! The panel's Overlay setting (spec §2 Panel, Settings > Appearance). macOS only; on Linux the
//! panel is always a normal window and the setting does nothing.
//!
//! Overlay on: the panel window becomes a non-activating NSPanel (tauri-nspanel), configured as
//! session-tiles' FloatingPanel: floating level, on every Space and over full-screen apps, and a
//! click on it neither activates Switchyard nor takes focus from the frontmost app. Unlike
//! FloatingPanel it has no native title bar: S1 found that a mouse-down in the title-bar strip of a
//! titled non-activating panel still activates the app (tile clicks don't), so the panel is
//! borderless and the page draws its own drag strip (`data-tauri-drag-region`).
//!
//! Overlay off: the window is turned back into Tauri's own window class with the style mask, level
//! and Spaces behaviour it had: a normal window.
//!
//! The setting is applied at launch and whenever an answer to GET or PUT /api/settings carries it
//! (`follow_settings`, called from the `api` command), so a change in Settings applies at once.

use serde_json::Value;
use switchyard_core::api::ApiResponse;
use tauri::{AppHandle, Runtime};

/// The `overlay` value in a successful answer to /api/settings; `None` for any other answer.
fn overlay_in(path: &str, res: &ApiResponse) -> Option<bool> {
    let route = path.split('?').next().unwrap_or(path);
    if res.status != 200 || route.trim_end_matches('/') != "/api/settings" {
        return None;
    }
    res.body.get("overlay").and_then(Value::as_bool)
}

/// Apply the overlay setting carried by a settings answer. Other answers pass through.
pub fn follow_settings<R: Runtime>(app: &AppHandle<R>, path: &str, res: &ApiResponse) {
    if let Some(on) = overlay_in(path, res) {
        set(app, on);
    }
}

/// Turn the overlay on or off (a no-op when it already is). Any thread.
#[cfg(target_os = "macos")]
pub fn set<R: Runtime>(app: &AppHandle<R>, on: bool) {
    let handle = app.clone();
    if let Err(e) = app.run_on_main_thread(move || mac::apply(&handle, on)) {
        crate::log!("[overlay] {on}: not applied: {e}");
    }
}

/// Linux: the panel is a normal window (spec §2).
#[cfg(not(target_os = "macos"))]
pub fn set<R: Runtime>(_app: &AppHandle<R>, _on: bool) {}

/// Show the panel without activating the app, if it is the overlay. False when it isn't (the
/// caller shows it as a normal window).
#[cfg(target_os = "macos")]
pub fn show<R: Runtime>(app: &AppHandle<R>) -> bool {
    use tauri::Manager;
    use tauri_nspanel::{ManagerExt, WebviewPanelManager};

    if app.try_state::<WebviewPanelManager<R>>().is_none()
        || app.get_webview_panel(crate::PANEL).is_err()
    {
        return false;
    }
    let handle = app.clone();
    let shown = app.run_on_main_thread(move || {
        // orderFrontRegardless: in front, without making it key or activating the app.
        if let Ok(panel) = handle.get_webview_panel(crate::PANEL) {
            panel.show();
        }
    });
    if let Err(e) = shown {
        crate::log!("[overlay] show failed: {e}");
    }
    true
}

#[cfg(target_os = "macos")]
mod mac {
    use std::panic::AssertUnwindSafe;
    use std::sync::OnceLock;

    use objc2_app_kit::{
        NSFloatingWindowLevel, NSWindow, NSWindowCollectionBehavior, NSWindowLevel,
        NSWindowStyleMask,
    };
    use tauri::{AppHandle, Manager, Runtime, WebviewWindow};
    use tauri_nspanel::{ManagerExt, Panel, WebviewPanelManager, WebviewWindowExt};

    use crate::{PANEL, log};

    // `tauri_panel!` emits its own `use` lines, so it lives in a module of its own (S1).
    mod class {
        tauri_nspanel::tauri_panel! {
            panel!(SwitchyardPanel {
                config: {
                    can_become_key_window: true,
                    can_become_main_window: false,
                    is_floating_panel: true
                }
            })
        }
    }
    use class::SwitchyardPanel;

    /// The window's own style mask, level and Spaces behaviour, from before its first conversion;
    /// restored when the overlay is turned off.
    #[derive(Clone, Copy)]
    struct Normal {
        mask: NSWindowStyleMask,
        level: NSWindowLevel,
        behavior: NSWindowCollectionBehavior,
    }

    static NORMAL: OnceLock<Normal> = OnceLock::new();

    /// Borderless: no title-bar strip, whose mouse-downs activate the app (S1); resizable from
    /// the edges.
    fn borderless() -> NSWindowStyleMask {
        NSWindowStyleMask::Borderless | NSWindowStyleMask::Resizable
    }

    /// As FloatingPanel: on every Space, over full-screen apps, not moved by Space switches.
    fn overlay_behavior() -> NSWindowCollectionBehavior {
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::FullScreenAuxiliary
            | NSWindowCollectionBehavior::Stationary
    }

    fn ns_window<R: Runtime>(window: &WebviewWindow<R>) -> Option<&NSWindow> {
        let ns = window.ns_window().ok()?;
        // SAFETY: Tauri's NSWindow for this window, alive while the window is; used on the main
        // thread only.
        Some(unsafe { &*ns.cast::<NSWindow>() })
    }

    /// Set the style mask of the window while it still has Tauri's class (see `turn_on`).
    fn set_mask(ns: &NSWindow, mask: NSWindowStyleMask) -> Result<(), String> {
        objc2::exception::catch(AssertUnwindSafe(|| ns.setStyleMask(mask)))
            .map_err(|e| e.map_or_else(|| "unknown exception".into(), |e| e.to_string()))
    }

    /// Main thread only.
    pub(super) fn apply<R: Runtime>(app: &AppHandle<R>, on: bool) {
        // No panel plugin (tests): nothing to convert.
        if app.try_state::<WebviewPanelManager<R>>().is_none() {
            return;
        }
        match (on, app.get_webview_panel(PANEL).ok()) {
            (true, None) => turn_on(app),
            (false, Some(panel)) => turn_off(panel.as_ref()),
            _ => {}
        }
    }

    // Order matters. WebKit key-value-observes the window, so its class is a KVO subclass of
    // Tauri's; the panel conversion swaps the class, after which WebKit can't remove those
    // observers (an Objective-C exception, which left the window without a content view in a
    // test). Adding or removing `Titled` rebuilds the window's frame view, which makes WebKit
    // re-register. So `Titled` only changes while the window has its own class: dropped before the
    // conversion, restored after converting back. On the panel only `NonactivatingPanel` changes.

    fn turn_on<R: Runtime>(app: &AppHandle<R>) {
        let Some(window) = app.get_webview_window(PANEL) else {
            log!("[overlay] on: no {PANEL} window");
            return;
        };
        let Some(ns) = ns_window(&window) else {
            log!("[overlay] on: no native window");
            return;
        };
        NORMAL.get_or_init(|| Normal {
            mask: ns.styleMask(),
            level: ns.level(),
            behavior: ns.collectionBehavior(),
        });
        if let Err(e) = set_mask(ns, borderless()) {
            log!("[overlay] on: borderless failed, left a normal window: {e}");
            return;
        }
        let panel = match window.to_panel::<SwitchyardPanel<R>>() {
            Ok(p) => p,
            Err(e) => {
                log!("[overlay] on: not a panel: {e}");
                return;
            }
        };
        // tauri-nspanel ≥ 2.1.1 also sets the window server's activation-prevention tag here.
        if let Err(e) = panel.set_style_mask(borderless() | NSWindowStyleMask::NonactivatingPanel) {
            log!("[overlay] on: non-activating failed: {e}");
        }
        panel.set_level(NSFloatingWindowLevel as i64);
        panel.set_floating_panel(true);
        panel.set_becomes_key_only_if_needed(true);
        panel.set_hides_on_deactivate(false);
        panel.set_collection_behavior(overlay_behavior());
        panel.set_has_shadow(true);
        let p = panel.as_panel();
        log!(
            "[overlay] on: styleMask={:#x} level={} collectionBehavior={:#x}",
            p.styleMask().0,
            p.level(),
            p.collectionBehavior().0
        );
    }

    fn turn_off<R: Runtime>(panel: &dyn Panel<R>) {
        let Some(normal) = NORMAL.get().copied() else {
            log!("[overlay] off: no saved window state");
            return;
        };
        // Clears the activation-prevention tag too.
        if let Err(e) = panel.set_style_mask(borderless()) {
            log!("[overlay] off: activating failed: {e}");
        }
        panel.set_level(normal.level as i64);
        panel.set_floating_panel(false);
        panel.set_becomes_key_only_if_needed(false);
        panel.set_collection_behavior(normal.behavior);
        let Some(window) = panel.to_window() else {
            log!("[overlay] off: the window wasn't restored");
            return;
        };
        let Some(ns) = ns_window(&window) else {
            log!("[overlay] off: no native window");
            return;
        };
        if let Err(e) = set_mask(ns, normal.mask) {
            log!("[overlay] off: title bar not restored: {e}");
        }
        log!(
            "[overlay] off: styleMask={:#x} level={} collectionBehavior={:#x}",
            ns.styleMask().0,
            ns.level(),
            ns.collectionBehavior().0
        );
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn answer(status: u16, body: Value) -> ApiResponse {
        ApiResponse { status, body }
    }

    #[test]
    fn overlay_comes_from_a_settings_answer_only() {
        let on = answer(200, json!({ "skin": "dj_deck", "overlay": true }));
        let off = answer(200, json!({ "overlay": false }));
        assert_eq!(overlay_in("/api/settings", &on), Some(true));
        assert_eq!(overlay_in("/api/settings/", &off), Some(false));
        assert_eq!(overlay_in("/api/settings?x=1", &on), Some(true));
        // A failed write, another route, or no overlay field: nothing to apply.
        assert_eq!(overlay_in("/api/settings", &answer(400, json!({}))), None);
        let rejected = answer(400, json!({ "overlay": true }));
        assert_eq!(overlay_in("/api/settings", &rejected), None);
        assert_eq!(overlay_in("/api/live", &on), None);
        assert_eq!(overlay_in("/api/settingsx", &on), None);
        assert_eq!(overlay_in("/api/settings", &answer(200, json!({}))), None);
        let not_bool = answer(200, json!({ "overlay": "yes" }));
        assert_eq!(overlay_in("/api/settings", &not_bool), None);
    }
}
