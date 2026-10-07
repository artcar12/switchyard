//! Spike S1 (SY-2): a Tauri 2 window turned into a non-activating NSPanel with tauri-nspanel,
//! configured like session-tiles' FloatingPanel (App.swift), showing CSS ports of two skins.
//!
//! Env (run.sh sets these; the app is launched with `open -n -g`, so it is its own responsible process):
//!   S1_SKIN     djdeck | starship | both | blank (default djdeck)
//!   S1_STILL=1  stop all animations          S1_OPTS  page experiments: nochase, steps
//!   S1_POS      "x,y" logical top-left; default as FloatingPanel: the saved frame, else 20 pt in from
//!               the top-right of the main screen's visibleFrame
//!   S1_AUTOSAVE=0  don't restore/save the frame (measurements use a fixed position)
//!   S1_PIDFILE  write our pid here          S1_CTL   FIFO: each "probe N" line triggers a state probe
//!   S1_WININFO  path of tools/wininfo, run after each Space change and each probe
//! Everything that matters for the spike is logged to stdout with a timestamp: window properties after
//! show and after 3 s, app activation, key-window changes, occlusion changes, Space switches (each
//! followed by a window-server check), tile clicks, and probes. No timers: idle cost is zero.

use std::io::BufRead;
use std::ptr::NonNull;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::Message;
use objc2_app_kit::{
    NSApplication, NSApplicationDidBecomeActiveNotification, NSApplicationDidResignActiveNotification,
    NSFloatingWindowLevel, NSPanel, NSScreen, NSWindowButton, NSWindowDidBecomeKeyNotification,
    NSWindowDidChangeOcclusionStateNotification, NSWindowDidResignKeyNotification, NSWindowOcclusionState,
    NSWorkspace, NSWorkspaceActiveSpaceDidChangeNotification, NSWorkspaceDidActivateApplicationNotification,
};
use objc2_foundation::{
    ns_string, MainThreadMarker, NSNotification, NSNotificationCenter, NSNotificationName, NSOperationQueue, NSPoint,
};
use tauri::{ActivationPolicy, AppHandle, LogicalPosition, LogicalSize, Manager, Position, Size, TitleBarStyle, WebviewUrl};
use tauri_nspanel::{CollectionBehavior, ManagerExt, PanelBuilder, PanelLevel, StyleMask};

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
fn s1_quit(app: AppHandle) {
    log("quit requested from the panel");
    app.exit(0);
}

/// Called from the page on pointerdown. AppKit has already handled the mouseDown (and any activation
/// it causes) by the time the page sees it, so this state is "at the click".
#[tauri::command]
fn s1_click(app: AppHandle, what: String) {
    let h = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Ok(panel) = h.get_webview_panel("panel") {
            log(format!("click {what}: {}", state(panel.as_panel(), MainThreadMarker::new().unwrap())));
        }
    });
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

fn names(bits: usize, table: &[(usize, &str)]) -> String {
    let v: Vec<_> = table.iter().filter(|(b, _)| bits & b != 0).map(|(_, n)| *n).collect();
    format!("{bits:#x} [{}]", v.join("|"))
}

fn style_mask_names(bits: usize) -> String {
    names(bits, &[
        (1 << 0, "Titled"), (1 << 1, "Closable"), (1 << 2, "Miniaturizable"), (1 << 3, "Resizable"),
        (1 << 4, "UtilityWindow"), (1 << 7, "NonactivatingPanel"), (1 << 12, "UnifiedTitleAndToolbar"),
        (1 << 13, "HUDWindow"), (1 << 14, "FullScreen"), (1 << 15, "FullSizeContentView"),
    ])
}

fn collection_names(bits: usize) -> String {
    names(bits, &[
        (1 << 0, "CanJoinAllSpaces"), (1 << 1, "MoveToActiveSpace"), (1 << 2, "Managed"), (1 << 3, "Transient"),
        (1 << 4, "Stationary"), (1 << 5, "ParticipatesInCycle"), (1 << 6, "IgnoresCycle"),
        (1 << 7, "FullScreenPrimary"), (1 << 8, "FullScreenAuxiliary"), (1 << 9, "FullScreenNone"),
    ])
}

/// One line of live state, logged on every event.
fn state(p: &NSPanel, mtm: MainThreadMarker) -> String {
    let app = NSApplication::sharedApplication(mtm);
    format!(
        "appActive={} panelKey={} panelVisible={} onActiveSpace={} occlusionVisible={} win={} level={} frontmost={}",
        app.isActive(),
        p.isKeyWindow(),
        p.isVisible(),
        p.isOnActiveSpace(),
        p.occlusionState().contains(NSWindowOcclusionState::Visible),
        p.windowNumber(),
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
         becomesKeyOnlyIfNeeded={} hidesOnDeactivate={} movableByWindowBackground={} canBecomeKey={} canBecomeMain={} \
         activationPolicy={:?} frame={:?}",
        style_mask_names(p.styleMask().0),
        collection_names(p.collectionBehavior().0),
        p.level(),
        p.isFloatingPanel(),
        p.becomesKeyOnlyIfNeeded(),
        p.hidesOnDeactivate(),
        p.isMovableByWindowBackground(),
        p.canBecomeKeyWindow(),
        p.canBecomeMainWindow(),
        app.activationPolicy(),
        p.frame(),
    ));
    log(format!("{when}: {}", state(p, mtm)));
}

/// Native state plus the window server's view (tools/wininfo --check), after `delay`.
/// For probes it also asks the page to report its animations (window.__s1probe).
fn check(h: AppHandle, label: String, delay: Duration, probe: Option<u64>) {
    std::thread::spawn(move || {
        std::thread::sleep(delay);
        let h2 = h.clone();
        let l2 = label.clone();
        let _ = h.run_on_main_thread(move || {
            if let Ok(panel) = h2.get_webview_panel("panel") {
                log(format!("{l2} native: {}", state(panel.as_panel(), MainThreadMarker::new().unwrap())));
            }
            if let (Some(n), Some(w)) = (probe, h2.get_webview_window("panel")) {
                let _ = w.eval(format!("window.__s1probe && window.__s1probe({n})"));
            }
        });
        match std::env::var("S1_WININFO") {
            Ok(tool) => match std::process::Command::new(&tool).args(["--check", &std::process::id().to_string()]).output() {
                Ok(o) => log(format!("{label} wininfo: {}", String::from_utf8_lossy(&o.stdout).trim())),
                Err(e) => log(format!("{label} wininfo: failed to run {tool}: {e}")),
            },
            Err(_) => log(format!("{label} wininfo: S1_WININFO not set")),
        }
    });
}

/// Event-driven observers: no timers, so they cost nothing while idle.
fn observe(p: Retained<NSPanel>, h: AppHandle) {
    let me = std::process::id() as i32;
    let main_q = NSOperationQueue::mainQueue();
    let spaces = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let add = |center: &NSNotificationCenter, name: &NSNotificationName, obj: Option<&AnyObject>, label: &'static str, kind: u8| {
        let p = p.clone();
        let h = h.clone();
        let spaces = spaces.clone();
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            let mtm = MainThreadMarker::new().expect("main queue");
            let mut extra = String::new();
            if kind == 1 {
                let ws = NSWorkspace::sharedWorkspace();
                if ws.frontmostApplication().map(|a| a.processIdentifier()) == Some(me) {
                    extra.push_str(" <<< S1 ITSELF WAS ACTIVATED (focus stolen) >>>");
                }
            }
            log(format!("event {label}: {}{extra}", state(&p, mtm)));
            if kind == 2 {
                // Let the Space switch animation finish, then ask the window server.
                let n = spaces.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                check(h.clone(), format!("space check {n}"), Duration::from_millis(900), None);
            }
        });
        let token = unsafe { center.addObserverForName_object_queue_usingBlock(Some(name), obj, Some(&main_q), &block) };
        std::mem::forget(token);
    };
    let ws_center = NSWorkspace::sharedWorkspace().notificationCenter();
    let center = NSNotificationCenter::defaultCenter();
    let win: &AnyObject = p.as_ref();
    unsafe {
        add(&ws_center, NSWorkspaceActiveSpaceDidChangeNotification, None, "activeSpaceDidChange", 2);
        add(&ws_center, NSWorkspaceDidActivateApplicationNotification, None, "didActivateApplication", 1);
        add(&center, NSApplicationDidBecomeActiveNotification, None, "S1 app didBecomeActive (BAD: app activated)", 0);
        add(&center, NSApplicationDidResignActiveNotification, None, "S1 app didResignActive", 0);
        add(&center, NSWindowDidBecomeKeyNotification, Some(win), "panel didBecomeKey", 0);
        add(&center, NSWindowDidResignKeyNotification, Some(win), "panel didResignKey", 0);
        add(&center, NSWindowDidChangeOcclusionStateNotification, Some(win), "panel occlusionChanged", 0);
    }
}

/// Reads "probe N" lines from the S1_CTL FIFO (blocking read: no CPU while idle).
fn control_loop(h: AppHandle, path: String) {
    std::thread::spawn(move || loop {
        let f = match std::fs::File::open(&path) {
            Ok(f) => f,
            Err(e) => {
                log(format!("ctl: cannot open {path}: {e}"));
                return;
            }
        };
        for line in std::io::BufReader::new(f).lines().map_while(Result::ok) {
            if let Some(n) = line.trim().strip_prefix("probe ").and_then(|n| n.parse::<u64>().ok()) {
                check(h.clone(), format!("probe {n}"), Duration::ZERO, Some(n));
            }
        }
    });
}

fn main() {
    let _ = START.set(Instant::now());
    let skin = std::env::var("S1_SKIN").unwrap_or_else(|_| "djdeck".into());
    let still = std::env::var("S1_STILL").map(|v| v == "1").unwrap_or(false);
    let opts = std::env::var("S1_OPTS").unwrap_or_default();
    let autosave = std::env::var("S1_AUTOSAVE").map(|v| v != "0").unwrap_or(true);
    let height = if skin == "both" { 760.0 } else { 420.0 };
    log(format!("s1-overlay pid={} skin={skin} still={still} opts={opts:?} autosave={autosave}", std::process::id()));
    if let Ok(path) = std::env::var("S1_PIDFILE") {
        let _ = std::fs::write(path, std::process::id().to_string());
    }

    let mut app = tauri::Builder::default()
        // Tauri's default is true: tao's applicationDidFinishLaunching calls
        // activateIgnoringOtherApps(true), which would steal focus at launch.
        .activate_ignoring_other_apps(false)
        .plugin(tauri_nspanel::init())
        .invoke_handler(tauri::generate_handler![s1_log, s1_quit, s1_click])
        .setup(move |app| {
            let mtm = MainThreadMarker::new().expect("setup runs on the main thread");
            log(format!(
                "before panel: appActive={} activationPolicy={:?} frontmost={}",
                NSApplication::sharedApplication(mtm).isActive(),
                NSApplication::sharedApplication(mtm).activationPolicy(),
                frontmost()
            ));
            let pos = std::env::var("S1_POS").ok().and_then(|s| {
                let (a, b) = s.split_once(',')?;
                Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?))
            });

            let js = format!("window.__S1 = {{ skin: {skin:?}, still: {still}, opts: {opts:?} }};");
            let panel = PanelBuilder::<_, TilesPanel>::new(app.handle(), "panel")
                .url(WebviewUrl::App("index.html".into()))
                .title("S1 Tiles")
                .size(Size::Logical(LogicalSize::new(380.0, height)))
                .position(Position::Logical(LogicalPosition::new(pos.map_or(0.0, |p| p.0), pos.map_or(0.0, |p| p.1))))
                // Not PanelLevel::Floating: tauri-nspanel 2.1.0 maps that to 4, but NSFloatingWindowLevel
                // (what FloatingPanel's `.floating` is) is 3. Use AppKit's own constant.
                .level(PanelLevel::Custom(NSFloatingWindowLevel as i32))
                .floating(true)
                .hides_on_deactivate(false)
                .becomes_key_only_if_needed(true)
                // As FloatingPanel. In a WKWebView the page gets the mouse, so background drags come from
                // data-tauri-drag-region on the panel background, header and grid gaps (ui/app.js).
                .movable_by_window_background(true)
                .released_when_closed(false)
                // Policy is set to Prohibited while the NSWindow is created, so creation can't activate us.
                .no_activate(true)
                // Exactly FloatingPanel's mask: titled | resizable | nonactivatingPanel | fullSizeContentView
                // (replaces Tauri's default, which also has closable | miniaturizable).
                .style_mask(StyleMask::empty().titled().resizable().nonactivating_panel().full_size_content_view())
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
            // Placement as FloatingPanel: saved frame if any, else 20 pt in from the top-right of the main
            // screen's visibleFrame; then autosave under a name.
            if pos.is_none() {
                let restored = autosave && p.setFrameUsingName(ns_string!("S1TilesPanel"));
                if !restored {
                    if let Some(screen) = NSScreen::mainScreen(mtm) {
                        let v = screen.visibleFrame();
                        let f = p.frame();
                        p.setFrameOrigin(NSPoint::new(
                            v.origin.x + v.size.width - f.size.width - 20.0,
                            v.origin.y + v.size.height - f.size.height - 20.0,
                        ));
                    }
                }
                log(format!("placement: restoredFromAutosave={restored}"));
            }
            if autosave {
                p.setFrameAutosaveName(ns_string!("S1TilesPanel"));
            }
            // orderFrontRegardless: show without making key or activating (FloatingPanel.showPanel).
            panel.show();
            dump(p, mtm, "after show");
            observe(p.retain(), app.handle().clone());
            if let Ok(ctl) = std::env::var("S1_CTL") {
                control_loop(app.handle().clone(), ctl);
            }

            let handle = app.handle().clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(3));
                let h2 = handle.clone();
                let _ = handle.run_on_main_thread(move || {
                    if let Ok(panel) = h2.get_webview_panel("panel") {
                        dump(panel.as_panel(), MainThreadMarker::new().unwrap(), "after 3 s");
                    }
                });
            });
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application");
    // Before run(): tao applies this policy in applicationDidFinishLaunching, ahead of setup. Setting it
    // inside setup (as before) left the app Regular until then.
    app.set_activation_policy(ActivationPolicy::Accessory);
    app.run(|_, _| {});
}
