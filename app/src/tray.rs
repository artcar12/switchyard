//! The tray icon: waiting count beside the icon (macOS menu bar title, Linux AppIndicator label) and
//! in the tooltip, and the menu: Show panel, Open dashboard, Quit. Linux shows it through
//! libayatana-appindicator, which needs GNOME's AppIndicator extension (on by default on Ubuntu).
//!
//! The count is the number of live sessions in status `waiting` in the engine's latest snapshot
//! (`show_waiting`, called on every engine tick, so within one live poll of a change). The tray is
//! only touched when the count changes. Tauri runs the tray calls on the main loop; on Linux that
//! is `app_indicator_set_label` (no popup, no nested GTK loop).

use std::sync::atomic::{AtomicUsize, Ordering};

use switchyard_core::engine::Snapshot;
use switchyard_core::model::LiveStatus;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Runtime};

use crate::{DASHBOARD, PANEL, log, show_window};

const TRAY_ID: &str = "main";

pub fn build<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    let show_panel = MenuItem::with_id(app, "show_panel", "Show panel", true, None::<&str>)?;
    let open_dashboard =
        MenuItem::with_id(app, "open_dashboard", "Open dashboard", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Switchyard", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&show_panel, &open_dashboard, &separator, &quit])?;

    let builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .show_menu_on_left_click(true)
        .tooltip("Switchyard")
        .on_menu_event(|app, event| {
            let id = event.id().as_ref();
            log!("[tray] menu: {id}");
            match id {
                "show_panel" => show_window(app, PANEL),
                "open_dashboard" => show_window(app, DASHBOARD),
                "quit" => app.exit(0),
                _ => {}
            }
        });

    // macOS: a monochrome template image, tinted by the menu bar. Linux: the colour app icon, since
    // a black glyph would vanish on GNOME's dark top bar.
    #[cfg(target_os = "macos")]
    let builder = builder
        .icon(tauri::image::Image::from_bytes(include_bytes!(
            "../icons/tray.png"
        ))?)
        .icon_as_template(true);
    #[cfg(not(target_os = "macos"))]
    let builder = match app.default_window_icon() {
        Some(icon) => builder.icon(icon.clone()),
        None => builder,
    };

    builder.build(app)?;
    Ok(())
}

/// Live sessions waiting on the user.
pub fn waiting(snapshot: &Snapshot) -> usize {
    snapshot
        .live
        .iter()
        .filter(|r| r.status == Some(LiveStatus::Waiting))
        .count()
}

/// The count last shown, so the tray is set only when it changes.
pub struct Shown(AtomicUsize);

impl Shown {
    /// Nothing shown yet: the first count is a change.
    const NONE: usize = usize::MAX;

    pub const fn new() -> Self {
        Self(AtomicUsize::new(Self::NONE))
    }

    /// Record `n` as shown; true when it differs from the last one.
    pub fn changed(&self, n: usize) -> bool {
        self.0.swap(n, Ordering::Relaxed) != n
    }

    /// `n` didn't reach the tray: forget it (unless a newer count was recorded since), so the
    /// next tick tries again.
    pub fn forget(&self, n: usize) {
        let _ = self
            .0
            .compare_exchange(n, Self::NONE, Ordering::Relaxed, Ordering::Relaxed);
    }
}

impl Default for Shown {
    fn default() -> Self {
        Self::new()
    }
}

static SHOWN: Shown = Shown::new();

/// Show `n` as the waiting count if it differs from the one shown.
pub fn show_waiting<R: Runtime>(app: &AppHandle<R>, n: usize) {
    if SHOWN.changed(n) {
        log!("[tray] waiting: {n}");
        // Tray setters wait for the main thread; queue the update there instead, so a busy main
        // thread can't stall the engine's tick.
        let handle = app.clone();
        let queued = app.run_on_main_thread(move || {
            if !set_waiting_count(&handle, n) {
                SHOWN.forget(n);
            }
        });
        if queued.is_err() {
            SHOWN.forget(n);
        }
    }
}

/// Show `n` as the waiting count: beside the icon when above 0, always in the tooltip. False
/// when it didn't reach the tray.
pub fn set_waiting_count<R: Runtime>(app: &AppHandle<R>, n: usize) -> bool {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        log!("[tray] set_waiting_count({n}): no tray");
        return false;
    };
    let title = tray.set_title((n > 0).then(|| n.to_string()));
    let tooltip = tray.set_tooltip(Some(format!("Switchyard: {n} waiting")));
    match title.and(tooltip) {
        Ok(()) => true,
        Err(e) => {
            log!("[tray] set_waiting_count({n}) failed: {e}");
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn snapshot(statuses: &[Option<&str>]) -> Snapshot {
        let live: Vec<_> = statuses
            .iter()
            .enumerate()
            .map(|(i, status)| {
                json!({
                    "id": format!("s{i}"), "provider": "claude_code", "machine": "box",
                    "account": "cli", "kind": "cli", "class": "personal", "project": null,
                    "project_source": "none", "turns": 1, "archived": false, "dormant": false,
                    "outcome": "ok", "prs": [], "pid": 40 + i, "status": status, "owner": null
                })
            })
            .collect();
        serde_json::from_value(json!({ "at": 1, "live": live, "sessions": [] })).expect("snapshot")
    }

    #[test]
    fn waiting_counts_live_rows_in_status_waiting() {
        assert_eq!(waiting(&Snapshot::empty()), 0);
        let mixed = snapshot(&[
            Some("waiting"),
            Some("busy"),
            Some("waiting"),
            Some("idle"),
            Some("error"),
            Some("unknown"),
            None,
        ]);
        assert_eq!(waiting(&mixed), 2);
        assert_eq!(waiting(&snapshot(&[Some("busy"), None])), 0);
    }

    #[test]
    fn shown_reports_only_changes() {
        let shown = Shown::new();
        // The first count is shown, even 0 (it replaces whatever the tray had).
        assert!(shown.changed(0));
        assert!(!shown.changed(0));
        assert!(shown.changed(2));
        assert!(!shown.changed(2));
        assert!(!shown.changed(2));
        assert!(shown.changed(1));
        assert!(shown.changed(0));
        assert!(!shown.changed(0));
    }

    #[test]
    fn a_count_that_failed_is_tried_again() {
        let shown = Shown::new();
        assert!(shown.changed(3));
        shown.forget(3);
        assert!(shown.changed(3));
        // A newer count recorded meanwhile isn't forgotten by an older failure.
        assert!(shown.changed(4));
        shown.forget(3);
        assert!(!shown.changed(4));
    }
}
