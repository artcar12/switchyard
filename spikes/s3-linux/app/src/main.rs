//! Switchyard phase-0 spike S3 (throwaway). Two windows (placeholder skins panel, claude-dash
//! dashboard on mock data), a tray icon with a menu and a waiting count, and window-behaviour
//! probes (always on top, position) that log what the window reports back.
//!
//!   s3-linux [--page panel|dashboard|both] [--skin NAME] [--skins-url PATH|file://URL]
//!            [--on-top] [--pos X,Y] [--window-test] [--no-tray] [--quit-after SECS]
//!
//! Everything is logged to stdout as `[+secs] ...`; scripts/run.sh tees it into results/.

use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::{Duration, Instant};

use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, RunEvent, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent,
};

static T0: OnceLock<Instant> = OnceLock::new();
static WAITING: AtomicU32 = AtomicU32::new(2);

macro_rules! log {
    ($($arg:tt)*) => {{
        let t = T0.get_or_init(Instant::now).elapsed().as_secs_f64();
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "[+{:7.2}] {}", t, format!($($arg)*));
        let _ = out.flush();
    }};
}

#[derive(Clone, Debug)]
struct Opts {
    page: String,
    skin: Option<String>,
    skins_url: String,
    on_top: bool,
    pos: Option<(f64, f64)>,
    window_test: bool,
    tray: bool,
    quit_after: Option<u64>,
}

fn parse_opts() -> Opts {
    let mut o = Opts {
        page: "both".into(),
        skin: None,
        skins_url: "skins.html".into(),
        on_top: false,
        pos: None,
        window_test: false,
        tray: true,
        quit_after: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--page" => o.page = args.next().unwrap_or_default(),
            "--skin" => o.skin = args.next(),
            "--skins-url" => o.skins_url = args.next().unwrap_or_default(),
            "--on-top" => o.on_top = true,
            "--pos" => {
                o.pos = args.next().and_then(|v| {
                    let (x, y) = v.split_once(',')?;
                    Some((x.trim().parse().ok()?, y.trim().parse().ok()?))
                })
            }
            "--window-test" => o.window_test = true,
            "--no-tray" => o.tray = false,
            "--quit-after" => o.quit_after = args.next().and_then(|v| v.parse().ok()),
            "-h" | "--help" => {
                println!("{}", include_str!("main.rs").lines().take(9).collect::<Vec<_>>().join("\n"));
                std::process::exit(0);
            }
            other => eprintln!("ignoring unknown argument {other}"),
        }
    }
    o
}

fn skins_url(o: &Opts) -> WebviewUrl {
    let mut u = o.skins_url.clone();
    if let Some(skin) = &o.skin {
        u.push(if u.contains('?') { '&' } else { '?' });
        u.push_str("skin=");
        u.push_str(skin);
    }
    if u.starts_with("file://") || u.starts_with("http://") || u.starts_with("https://") {
        WebviewUrl::External(u.parse().expect("bad --skins-url"))
    } else {
        WebviewUrl::App(u.into())
    }
}

fn log_env() {
    for k in [
        "XDG_SESSION_TYPE",
        "XDG_CURRENT_DESKTOP",
        "WAYLAND_DISPLAY",
        "DISPLAY",
        "GDK_BACKEND",
        "WEBKIT_DISABLE_DMABUF_RENDERER",
        "WEBKIT_DISABLE_COMPOSITING_MODE",
    ] {
        log!("env {k}={}", std::env::var(k).unwrap_or_else(|_| "<unset>".into()));
    }
    log!("tauri {} on {} {}", tauri::VERSION, std::env::consts::OS, std::env::consts::ARCH);
}

/// What the window says about itself. Every getter is logged even when it errors.
fn report(w: &WebviewWindow, why: &str) {
    let l = w.label().to_string();
    log!(
        "[{l}] {why}: outer_position={:?} inner_position={:?} outer_size={:?} scale={:?}",
        w.outer_position().map(|p| (p.x, p.y)),
        w.inner_position().map(|p| (p.x, p.y)),
        w.outer_size().map(|s| (s.width, s.height)),
        w.scale_factor()
    );
    log!(
        "[{l}] {why}: always_on_top={:?} visible={:?} focused={:?} minimized={:?} monitor={:?}",
        w.is_always_on_top(),
        w.is_visible(),
        w.is_focused(),
        w.is_minimized(),
        w.current_monitor().map(|m| m.map(|m| (m.name().cloned(), m.size().width, m.size().height)))
    );
}

fn build_windows(app: &AppHandle, o: &Opts) -> tauri::Result<()> {
    if o.page == "panel" || o.page == "both" {
        let url = skins_url(o);
        log!("[panel] url {url:?}");
        let mut b = WebviewWindowBuilder::new(app, "panel", url)
            .title("S3 panel (skins)")
            .inner_size(420.0, 600.0)
            .always_on_top(o.on_top);
        if let Some((x, y)) = o.pos {
            b = b.position(x, y);
        }
        let w = b.build()?;
        report(&w, "created");
    }
    if o.page == "dashboard" || o.page == "both" {
        let w = WebviewWindowBuilder::new(app, "dashboard", WebviewUrl::App("dashboard/index.html".into()))
            .title("S3 dashboard (claude-dash build, mock data)")
            .inner_size(1200.0, 800.0)
            .build()?;
        report(&w, "created");
    }
    Ok(())
}

fn show(app: &AppHandle, label: &str, o: &Opts) {
    if let Some(w) = app.get_webview_window(label) {
        let _ = w.show();
        let _ = w.unminimize();
        let _ = w.set_focus();
        report(&w, "show");
    } else {
        let mut o = o.clone();
        o.page = label.into();
        if let Err(e) = build_windows(app, &o) {
            log!("[{label}] create failed: {e}");
        }
    }
}

fn panel(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window("panel")
}

fn move_panel(app: &AppHandle, x: f64, y: f64) {
    if let Some(w) = panel(app) {
        let r = w.set_position(LogicalPosition::new(x, y));
        log!("[panel] set_position({x},{y}) -> {r:?}");
        std::thread::spawn(move || {
            sleep(Duration::from_millis(400));
            report(&w, &format!("after set_position({x},{y})"));
        });
    }
}

fn set_waiting(app: &AppHandle, n: u32) {
    WAITING.store(n, Ordering::SeqCst);
    if let Some(tray) = app.tray_by_id("main") {
        let a = tray.set_title(Some(n.to_string()));
        let b = tray.set_tooltip(Some(format!("{n} waiting")));
        log!("[tray] waiting={n}: set_title -> {a:?}, set_tooltip -> {b:?}");
    }
}

fn build_tray(app: &AppHandle) -> tauri::Result<()> {
    let show_panel = MenuItem::with_id(app, "show_panel", "Show panel", true, None::<&str>)?;
    let show_dash = MenuItem::with_id(app, "show_dashboard", "Open dashboard", true, None::<&str>)?;
    let on_top = CheckMenuItem::with_id(app, "on_top", "Panel always on top", true, false, None::<&str>)?;
    let tl = MenuItem::with_id(app, "move_tl", "Move panel to 40,40", true, None::<&str>)?;
    let mid = MenuItem::with_id(app, "move_mid", "Move panel to 700,300", true, None::<&str>)?;
    let rep = MenuItem::with_id(app, "report", "Log window state", true, None::<&str>)?;
    let test = MenuItem::with_id(app, "window_test", "Run window test", true, None::<&str>)?;
    let bump = MenuItem::with_id(app, "bump", "Waiting count +1", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let sep = || PredefinedMenuItem::separator(app);
    let menu = Menu::with_items(
        app,
        &[&show_panel, &show_dash, &sep()?, &on_top, &tl, &mid, &rep, &test, &sep()?, &bump, &quit],
    )?;
    let icon = app.default_window_icon().cloned().expect("no default icon");
    let on_top_item = on_top.clone();
    TrayIconBuilder::with_id("main")
        .icon(icon)
        .menu(&menu)
        .show_menu_on_left_click(true)
        .tooltip("S3 spike")
        .on_menu_event(move |app, ev| {
            let id = ev.id.as_ref();
            log!("[tray] menu: {id}");
            let o = app.state::<Opts>().inner().clone();
            match id {
                "show_panel" => show(app, "panel", &o),
                "show_dashboard" => show(app, "dashboard", &o),
                "on_top" => {
                    if let Some(w) = panel(app) {
                        let want = on_top_item.is_checked().unwrap_or(false);
                        let r = w.set_always_on_top(want);
                        log!("[panel] set_always_on_top({want}) -> {r:?}");
                        report(&w, "after set_always_on_top");
                    }
                }
                "move_tl" => move_panel(app, 40.0, 40.0),
                "move_mid" => move_panel(app, 700.0, 300.0),
                "report" => {
                    for w in app.webview_windows().values() {
                        report(w, "tray report");
                    }
                }
                "window_test" => spawn_window_test(app.clone()),
                "bump" => set_waiting(app, WAITING.load(Ordering::SeqCst) + 1),
                "quit" => app.exit(0),
                _ => {}
            }
        })
        .on_tray_icon_event(|_, ev| log!("[tray] icon event: {ev:?}"))
        .build(app)?;
    log!("[tray] built (title/tooltip/click support varies on Linux; see REPORT)");
    set_waiting(app, WAITING.load(Ordering::SeqCst));
    Ok(())
}

/// Scripted probe on the panel: each step logs what was asked and what the window reports.
fn spawn_window_test(app: AppHandle) {
    std::thread::spawn(move || {
        let Some(w) = panel(&app) else {
            log!("[test] no panel window");
            return;
        };
        let pause = || sleep(Duration::from_millis(600));
        log!("[test] ---- window test start ----");
        report(&w, "test 0 initial");
        for (i, (x, y)) in [(40.0, 40.0), (700.0, 300.0), (200.0, 120.0)].into_iter().enumerate() {
            let r = w.set_position(LogicalPosition::new(x, y));
            pause();
            let got = w.outer_position().ok().map(|p| {
                let s = w.scale_factor().unwrap_or(1.0);
                ((p.x as f64 / s).round(), (p.y as f64 / s).round())
            });
            log!(
                "[test] {}: set_position({x},{y}) -> {r:?}; outer_position (logical) = {got:?} => {}",
                i + 1,
                if got == Some((x, y)) { "MATCH" } else { "MISMATCH" }
            );
        }
        let r = w.set_size(LogicalSize::new(380.0, 520.0));
        pause();
        log!("[test] set_size(380,520) -> {r:?}");
        report(&w, "test after set_size");
        let r = w.set_always_on_top(true);
        pause();
        log!("[test] set_always_on_top(true) -> {r:?}; is_always_on_top = {:?}", w.is_always_on_top());
        log!("[test] LOOK NOW (15 s): click another window over the panel. Does the panel stay on top?");
        sleep(Duration::from_secs(15));
        let r = w.set_always_on_top(false);
        log!("[test] set_always_on_top(false) -> {r:?}; is_always_on_top = {:?}", w.is_always_on_top());
        let r = w.hide();
        pause();
        log!("[test] hide() -> {r:?}; is_visible = {:?}", w.is_visible());
        let r = w.show();
        pause();
        log!("[test] show() -> {r:?}; is_visible = {:?}", w.is_visible());
        let r = w.set_focus();
        pause();
        log!("[test] set_focus() -> {r:?}; is_focused = {:?}", w.is_focused());
        let r = w.center();
        pause();
        report(&w, &format!("test after center() -> {r:?}"));
        log!("[test] ---- window test end ----");
    });
}

fn main() {
    T0.get_or_init(Instant::now);
    let opts = parse_opts();
    log!("opts {opts:?}");
    log_env();
    let app = tauri::Builder::default()
        .manage(opts.clone())
        .setup(|app| {
            let o = app.state::<Opts>().inner().clone();
            let h = app.handle().clone();
            build_windows(&h, &o)?;
            if o.tray {
                if let Err(e) = build_tray(&h) {
                    log!("[tray] build failed: {e}");
                }
            }
            if o.window_test {
                let h2 = h.clone();
                std::thread::spawn(move || {
                    sleep(Duration::from_secs(3));
                    spawn_window_test(h2);
                });
            }
            if let Some(s) = o.quit_after {
                let h2 = h.clone();
                std::thread::spawn(move || {
                    sleep(Duration::from_secs(s));
                    log!("quit-after {s}s");
                    h2.exit(0);
                });
            }
            Ok(())
        })
        .on_window_event(|w, ev| match ev {
            WindowEvent::Moved(p) => log!("[{}] event Moved({}, {})", w.label(), p.x, p.y),
            WindowEvent::Resized(s) => log!("[{}] event Resized({}x{})", w.label(), s.width, s.height),
            WindowEvent::Focused(f) => log!("[{}] event Focused({f})", w.label()),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                log!("[{}] event ScaleFactorChanged({scale_factor})", w.label())
            }
            WindowEvent::CloseRequested { .. } => log!("[{}] event CloseRequested", w.label()),
            _ => {}
        })
        .build(tauri::generate_context!())
        .expect("error building the S3 app");
    let keep_alive = opts.tray;
    app.run(move |_, ev| {
        // With a tray, keep running when every window is closed; Quit or --quit-after exits.
        if let RunEvent::ExitRequested { api, code, .. } = ev {
            if code.is_none() && keep_alive {
                api.prevent_exit();
            }
        }
    });
}
