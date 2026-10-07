//! Spike S1 (SY-2): a Tauri 2 window turned into a non-activating NSPanel with tauri-nspanel,
//! configured like session-tiles' FloatingPanel (App.swift), showing CSS ports of two skins.
//!
//! Env: S1_SKIN = djdeck | starship | both | blank (default djdeck); S1_STILL=1 stops all animations;
//!      S1_POS = "x,y" logical top-left (default: top-right corner of the primary screen).
//! Everything the panel does that matters for the spike is logged to stdout with a timestamp:
//! window properties after show, frontmost app before/after, and (event-driven, no polling)
//! app activation, key-window changes, occlusion changes and Space switches.

use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::Instant;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::Message;
use objc2_app_kit::{
    NSApplication, NSApplicationDidBecomeActiveNotification, NSFloatingWindowLevel, NSApplicationDidResignActiveNotification,
    NSPanel, NSWindowButton, NSWindowDidBecomeKeyNotification, NSWindowDidChangeOcclusionStateNotification,
    NSWindowDidResignKeyNotification, NSWindowOcclusionState, NSWorkspace,
    NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{MainThreadMarker, NSNotification, NSNotificationCenter, NSNotificationName, NSOperationQueue};
use tauri::{ActivationPolicy, LogicalPosition, LogicalSize, Position, Size, TitleBarStyle, WebviewUrl};
use tauri_nspanel::{CollectionBehavior, PanelBuilder, PanelLevel, StyleMask};

static START: OnceLock<Instant> = OnceLock::new();

fn log(msg: impl AsRef<str>) {
    use std::io::Write;
    let t = START.get().map(|s| s.elapsed().as_secs_f64()).unwrap_or(0.0);
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "[{t:8.3}] {}", msg.as_ref());
    let _ = out.flush();
}

// tauri_panel! emits its own `use` lines, so it lives in a module of its own.
mod panel_class {
    use tauri_nspanel::tauri_panel;
    tauri_panel! {
        panel!(TilesPanel {
            config: {
                can_become_key_window: true,
                can_become_main_window: false,
                is_floating_panel: true
            }
        })
    }
}
use panel_class::TilesPanel;

#[tauri::command]
fn s1_log(msg: String) {
    log(msg);
}

#[tauri::command]
fn s1_quit(app: tauri::AppHandle) {
    log("quit requested from the panel");
    app.exit(0);
}

fn frontmost() -> String {
    let ws = NSWorkspace::sharedWorkspace();
    match ws.frontmostApplication() {
        Some(a) => format!(
            "{} (pid {})",
            a.localizedName().map(|s| s.to_string()).unwrap_or_default(),
            a.processIdentifier()
        ),
        None => "none".into(),
    }
}

fn style_mask_names(bits: usize) -> String {
    let names = [
        (1 << 0, "Titled"),
        (1 << 1, "Closable"),
        (1 << 2, "Miniaturizable"),
        (1 << 3, "Resizable"),
        (1 << 4, "UtilityWindow"),
        (1 << 7, "NonactivatingPanel"),
        (1 << 12, "UnifiedTitleAndToolbar"),
        (1 << 13, "HUDWindow"),
        (1 << 14, "FullScreen"),
        (1 << 15, "FullSizeContentView"),
    ];
    let v: Vec<_> = names.iter().filter(|(b, _)| bits & b != 0).map(|(_, n)| *n).collect();
    format!("{bits:#x} [{}]", v.join("|"))
}

fn collection_names(bits: usize) -> String {
    let names = [
        (1 << 0, "CanJoinAllSpaces"),
        (1 << 1, "MoveToActiveSpace"),
        (1 << 2, "Managed"),
        (1 << 3, "Transient"),
        (1 << 4, "Stationary"),
        (1 << 5, "ParticipatesInCycle"),
        (1 << 6, "IgnoresCycle"),
        (1 << 7, "FullScreenPrimary"),
        (1 << 8, "FullScreenAuxiliary"),
        (1 << 9, "FullScreenNone"),
    ];
    let v: Vec<_> = names.iter().filter(|(b, _)| bits & b != 0).map(|(_, n)| *n).collect();
    format!("{bits:#x} [{}]", v.join("|"))
}

/// One line of live state, logged on every event.
fn state(p: &NSPanel, mtm: MainThreadMarker) -> String {
    let app = NSApplication::sharedApplication(mtm);
    let occ = p.occlusionState();
    format!(
        "appActive={} panelKey={} panelVisible={} onActiveSpace={} occlusionVisible={} level={} frontmost={}",
        app.isActive(),
        p.isKeyWindow(),
        p.isVisible(),
        p.isOnActiveSpace(),
        occ.contains(NSWindowOcclusionState::Visible),
        p.level(),
        frontmost()
    )
}

fn dump(p: &NSPanel, mtm: MainThreadMarker, when: &str) {
    let app = NSApplication::sharedApplication(mtm);
    let class = p.class().name().to_string_lossy().into_owned();
    let superclass = p.class().superclass().map(|c| c.name().to_string_lossy().into_owned()).unwrap_or_default();
    log(format!(
        "{when}: class={class} (super {superclass}) styleMask={} collectionBehavior={} level={} isFloatingPanel={} \
         becomesKeyOnlyIfNeeded={} hidesOnDeactivate={} canBecomeKey={} canBecomeMain={} activationPolicy={:?} frame={:?}",
        style_mask_names(p.styleMask().0),
        collection_names(p.collectionBehavior().0),
        p.level(),
        p.isFloatingPanel(),
        p.becomesKeyOnlyIfNeeded(),
        p.hidesOnDeactivate(),
        p.canBecomeKeyWindow(),
        p.canBecomeMainWindow(),
        app.activationPolicy(),
        p.frame(),
    ));
    log(format!("{when}: {}", state(p, mtm)));
}

/// Event-driven observers: no timers, so they cost nothing while idle.
fn observe(p: Retained<NSPanel>, mtm: MainThreadMarker) {
    let me = std::process::id() as i32;
    let main_q = NSOperationQueue::mainQueue();
    let add = |center: &NSNotificationCenter, name: &NSNotificationName, obj: Option<&AnyObject>, label: &'static str, check_self: bool| {
        let p = p.clone();
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            let mtm = MainThreadMarker::new().expect("main queue");
            let mut extra = String::new();
            if check_self {
                let ws = NSWorkspace::sharedWorkspace();
                if ws.frontmostApplication().map(|a| a.processIdentifier()) == Some(me) {
                    extra.push_str(" <<< S1 ITSELF WAS ACTIVATED (focus stolen) >>>");
                }
            }
            log(format!("event {label}: {}{extra}", state(&p, mtm)));
        });
        let token = unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), obj, Some(&main_q), &block) };
        std::mem::forget(token);
    };
    let ws_center = NSWorkspace::sharedWorkspace().notificationCenter();
    let center = NSNotificationCenter::defaultCenter();
    let win: &AnyObject = p.as_ref();
    unsafe {
        add(&ws_center, NSWorkspaceActiveSpaceDidChangeNotification, None, "activeSpaceDidChange", false);
        add(&ws_center, NSWorkspaceDidActivateApplicationNotification, None, "didActivateApplication", true);
        add(&center, NSApplicationDidBecomeActiveNotification, None, "S1 app didBecomeActive (BAD: app activated)", false);
        add(&center, NSApplicationDidResignActiveNotification, None, "S1 app didResignActive", false);
        add(&center, NSWindowDidBecomeKeyNotification, Some(win), "panel didBecomeKey", false);
        add(&center, NSWindowDidResignKeyNotification, Some(win), "panel didResignKey", false);
        add(&center, NSWindowDidChangeOcclusionStateNotification, Some(win), "panel occlusionChanged", false);
    }
    let _ = mtm;
}

fn main() {
    let _ = START.set(Instant::now());
    let skin = std::env::var("S1_SKIN").unwrap_or_else(|_| "djdeck".into());
    let still = std::env::var("S1_STILL").map(|v| v == "1").unwrap_or(false);
    // Experiment switches passed to the page, e.g. "nochase" or "steps" (see ui/app.js).
    let opts = std::env::var("S1_OPTS").unwrap_or_default();
    let height = if skin == "both" { 760.0 } else { 420.0 };
    log(format!("s1-overlay pid={} skin={skin} still={still} opts={opts:?}", std::process::id()));

    tauri::Builder::default()
        .plugin(tauri_nspanel::init())
        .invoke_handler(tauri::generate_handler![s1_log, s1_quit])
        .setup(move |app| {
            // LSUIElement equivalent: no Dock icon, no menu bar, never the "active app" by default.
            app.set_activation_policy(ActivationPolicy::Accessory);
            let mtm = MainThreadMarker::new().expect("setup runs on the main thread");
            log(format!("before panel: frontmost={}", frontmost()));

            let (x, y) = match std::env::var("S1_POS").ok().and_then(|s| {
                let (a, b) = s.split_once(',')?;
                Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))
            }) {
                Some(p) => p,
                None => {
                    let m = app.primary_monitor()?.expect("a monitor");
                    let w = m.size().width as f64 / m.scale_factor();
                    (w - 380.0 - 20.0, 60.0)
                }
            };

            let js = format!("window.__S1 = {{ skin: {skin:?}, still: {still}, opts: {opts:?} }};");
            let panel = PanelBuilder::<_, TilesPanel>::new(app.handle(), "panel")
                .url(WebviewUrl::App("index.html".into()))
                .title("S1 Tiles")
                .size(Size::Logical(LogicalSize::new(380.0, height)))
                .position(Position::Logical(LogicalPosition::new(x, y)))
                // Not PanelLevel::Floating: tauri-nspanel 2.1.0 maps that to 4, but NSFloatingWindowLevel
                // (what FloatingPanel's `.floating` is) is 3. Use AppKit's own constant.
                .level(PanelLevel::Custom(NSFloatingWindowLevel as i32))
                .floating(true)
                .hides_on_deactivate(false)
                .becomes_key_only_if_needed(true)
                .released_when_closed(false)
                // Policy is set to Prohibited while the NSWindow is created, so creation can't activate us.
                .no_activate(true)
                // Exactly FloatingPanel's mask: titled | resizable | nonactivatingPanel | fullSizeContentView
                // (replaces Tauri's default, which also has closable | miniaturizable).
                .style_mask(
                    StyleMask::empty().titled().resizable().nonactivating_panel().full_size_content_view(),
                )
                .collection_behavior(CollectionBehavior::new().can_join_all_spaces().full_screen_auxiliary().stationary())
                .with_window(move |w| {
                    w.initialization_script(js)
                        .title_bar_style(TitleBarStyle::Overlay)
                        .hidden_title(true)
                        .resizable(true)
                        .min_inner_size(200.0, 100.0)
                        .accept_first_mouse(true)
                        .visible(false)
                })
                .build()?;

            let p = panel.as_panel();
            // Hide the traffic lights, as FloatingPanel does.
            for b in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
                if let Some(btn) = p.standardWindowButton(b) {
                    btn.setHidden(true);
                }
            }
            // orderFrontRegardless: show without making key or activating (FloatingPanel.showPanel).
            panel.show();
            dump(p, mtm, "after show");
            observe(p.retain(), mtm);

            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_secs(3));
                let h2 = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    use tauri_nspanel::ManagerExt;
                    let mtm = MainThreadMarker::new().unwrap();
                    if let Ok(panel) = h2.get_webview_panel("panel") {
                        dump(panel.as_panel(), mtm, "after 3 s");
                    }
                });
            });
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
