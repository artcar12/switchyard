//! Index on change end to end (SY-44.11 AC #3): the `archived` reader fixture laid out under a
//! temp home, read by the engine over the Claude Code provider with its folders watched, and no
//! re-read asked for. A new session, a new turn, a title change and an archive each show within
//! 2 s of the write, on the real clock, while the fallback index (60 s) never comes due (the
//! whole test takes about 12 s). Nothing
//! here reads or writes the real `~/.claude` or desktop data dirs.

#![cfg(any(target_os = "macos", target_os = "linux"))]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use switchyard_core::api::{Ctx, api};
use switchyard_core::engine::{Engine, Snapshot};
use switchyard_core::model::{Config, Paths, Session};
use switchyard_core::platform::native;
use switchyard_core::providers::claude_code::ClaudeCode;

/// A temp dir (canonical), removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "switchyard-onchange-{}-{}-{tag}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Home(fs::canonicalize(&dir).unwrap())
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The `archived` reader case under `home` (as `tests/archive.rs` lays it out). Returns the
/// case's `config.app_dirs`.
fn lay_out(home: &Path) -> Vec<PathBuf> {
    let case =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude/reader/archived.json");
    let text = fs::read_to_string(case)
        .unwrap()
        .replace("{{HOME}}", home.to_str().unwrap());
    let case: Value = serde_json::from_str(&text).unwrap();
    for d in case["dirs"].as_array().unwrap() {
        fs::create_dir_all(home.join(d.as_str().unwrap())).unwrap();
    }
    for (rel, content) in case["files"].as_object().unwrap() {
        let path = home.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, body(content)).unwrap();
    }
    case["config"]["app_dirs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| PathBuf::from(p.as_str().unwrap()))
        .collect()
}

/// A record (one JSON object) or a transcript (one line per item).
fn body(content: &Value) -> String {
    match content {
        Value::Array(lines) => lines.iter().map(|l| format!("{l}\n")).collect(),
        other => serde_json::to_string_pretty(other).unwrap(),
    }
}

fn engine(home: &Path) -> Engine {
    let dirs = lay_out(home);
    let mut cfg = Config::defaults(&Paths {
        home: home.to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    cfg.claude_dir = home.join(".claude");
    cfg.projects_root = home.join("Projects");
    cfg.claude_data_root = home.join("Library/Application Support");
    cfg.claude_data_dirs = Some(dirs);
    let mut e = Engine::with_providers(native(), vec![Box::new(ClaudeCode::new(&cfg))]);
    e.set_inline_index(true);
    e
}

fn find<'a>(snap: &'a Snapshot, id: &str) -> Option<&'a Session> {
    snap.sessions
        .iter()
        .find(|r| r.session.id == id)
        .map(|r| &r.session)
}

/// Tick on the real clock every 50 ms until `shows` holds; how long it took. Panics past 2 s.
fn shows(engine: &mut Engine, what: &str, shows: impl Fn(&Snapshot) -> bool) -> Duration {
    let start = Instant::now();
    loop {
        engine.tick(Instant::now());
        if shows(&engine.snapshot()) {
            return start.elapsed();
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "{what}: not shown within 2 s"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn line(kind: &str, home: &Path, text: &str, at: &str) -> Value {
    let content = if kind == "user" {
        json!(text)
    } else {
        json!([{ "type": "text", "text": text }])
    };
    json!({
        "type": kind,
        "cwd": format!("{}/Projects/garden", home.display()),
        "timestamp": at,
        "message": { "role": kind, "content": content }
    })
}

#[test]
fn a_new_session_a_new_turn_a_title_and_an_archive_each_show_within_2_s() {
    let home = Home::new("e2e");
    let h = &home.0;
    let mut engine = engine(h);
    engine.prime(Instant::now());
    // The watch starts on a thread of its own: tick until it runs.
    let start = Instant::now();
    while engine.watch_report().readers[0].state != "watching"
        && start.elapsed() < Duration::from_secs(3)
    {
        engine.tick(Instant::now());
        std::thread::sleep(Duration::from_millis(20));
    }
    let report = engine.watch_report();
    assert_eq!(report.fallback_secs, 60);
    let claude = &report.readers[0];
    assert_eq!(claude.state, "watching", "{claude:?}");
    // The projects dir and the one desktop data dir there; the other is looked for.
    assert_eq!(claude.folders, 2, "{claude:?}");
    let snap = engine.snapshot();
    let kept = find(&snap, "s-kept").expect("s-kept");
    let turns = kept.turns;
    assert_eq!(kept.title.as_deref(), Some("Still out"));
    assert!(!kept.archived);
    let mut took = Vec::new();
    // Each write comes after a quiet spell (past the 2 s gap between two change-driven indexes),
    // as one person's actions do; inside a burst the reader is indexed every 2 s, as before.
    let quiet = |engine: &mut Engine| {
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(2100) {
            engine.tick(Instant::now());
            std::thread::sleep(Duration::from_millis(50));
        }
    };

    // Past the arm's index (a change: it reads all) and its gap.
    quiet(&mut engine);
    quiet(&mut engine);
    // A new session.
    let dir = h.join(".claude/projects/-garden");
    let new = vec![
        line("user", h, "new work", "2026-10-02T09:00:00.000Z"),
        line("assistant", h, "Started.", "2026-10-02T09:01:00.000Z"),
    ];
    fs::write(dir.join("s-new.jsonl"), body(&Value::Array(new))).unwrap();
    took.push(shows(&mut engine, "new session", |s| {
        find(s, "s-new").is_some()
    }));

    quiet(&mut engine);
    // A new turn in a session.
    let mut more = fs::read_to_string(dir.join("s-kept.jsonl")).unwrap();
    for l in [
        line("user", h, "and more", "2026-10-02T10:00:00.000Z"),
        line("assistant", h, "More done.", "2026-10-02T10:01:00.000Z"),
    ] {
        more.push_str(&format!("{l}\n"));
    }
    fs::write(dir.join("s-kept.jsonl"), more).unwrap();
    took.push(shows(&mut engine, "new turn", |s| {
        find(s, "s-kept").is_some_and(|k| k.turns > turns)
    }));

    quiet(&mut engine);
    // A title change, in the desktop record (written in place, as the desktop app does).
    let record = engine
        .snapshot()
        .sessions
        .iter()
        .find(|r| r.session.id == "s-kept")
        .and_then(|r| r.record.clone())
        .expect("the desktop record's path");
    let text = fs::read_to_string(&record).unwrap();
    fs::write(&record, text.replace("Still out", "Renamed")).unwrap();
    took.push(shows(&mut engine, "title", |s| {
        find(s, "s-kept").is_some_and(|k| k.title.as_deref() == Some("Renamed"))
    }));

    quiet(&mut engine);
    // An archive through the API, with no host to ask for a re-read: only the watch tells.
    let snap = engine.snapshot();
    let r = api(
        &Ctx::new(&snap),
        "POST",
        "/api/sessions/s-kept/archive",
        Some(&json!({ "archived": true })),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    took.push(shows(&mut engine, "archive", |s| {
        find(s, "s-kept").is_some_and(|k| k.archived)
    }));
    eprintln!("shown after {took:?}");
}
