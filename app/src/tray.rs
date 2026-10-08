//! The tray icon: waiting count beside the icon (macOS menu bar title, Linux AppIndicator label) and
//! in the tooltip, and the menu: Show panel, Open dashboard, Quit. Linux shows it through
//! libayatana-appindicator, which needs GNOME's AppIndicator extension (on by default on Ubuntu).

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

/// Show `n` as the waiting count: beside the icon when above 0, always in the tooltip. Phase 3 calls
/// this from the engine's snapshots.
pub fn set_waiting_count<R: Runtime>(app: &AppHandle<R>, n: usize) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        log!("[tray] set_waiting_count({n}): no tray");
        return;
    };
    let title = tray.set_title((n > 0).then(|| n.to_string()));
    let tooltip = tray.set_tooltip(Some(format!("Switchyard: {n} waiting")));
    if let Err(e) = title.and(tooltip) {
        log!("[tray] set_waiting_count({n}) failed: {e}");
    }
}
