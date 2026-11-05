//! Archive end to end (spec §3 Archive, SY-14.6): the `archived` reader fixture laid out under a
//! temp home, read by the engine over the Claude Code provider, archived through
//! `POST /api/sessions/{id}/archive`, and the engine's next tick shows it without waiting for the
//! index poll. Nothing here reads or writes the real `~/.claude` or desktop data dirs.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use switchyard_core::api::{Ctx, api};
use switchyard_core::constants::INDEX_POLL;
use switchyard_core::engine::{Engine, Snapshot};
use switchyard_core::model::{Config, Paths};
use switchyard_core::platform::native;
use switchyard_core::providers::claude_code::ClaudeCode;

/// A temp dir (canonical), removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "switchyard-archive-{}-{}-{tag}",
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

/// The `archived` reader case under `home`: its dirs, its records (one JSON object each) and its
/// transcripts (one line per item). Returns the case's `config.app_dirs`.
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
        let body = match content {
            Value::Array(lines) => lines.iter().map(|l| format!("{l}\n")).collect(),
            other => serde_json::to_string_pretty(other).unwrap(),
        };
        fs::write(path, body).unwrap();
    }
    case["config"]["app_dirs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| PathBuf::from(p.as_str().unwrap()))
        .collect()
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

fn archived(snap: &Snapshot, id: &str) -> bool {
    snap.sessions
        .iter()
        .find(|r| r.session.id == id)
        .unwrap()
        .session
        .archived
}

#[test]
fn archive_writes_the_record_and_the_next_tick_shows_it() {
    let home = Home::new("e2e");
    let mut engine = engine(&home.0);
    let t0 = Instant::now();
    engine.prime(t0);
    engine.tick(t0);
    let snap = engine.snapshot();
    assert!(!archived(&snap, "s-kept"));
    assert!(archived(&snap, "s-archived"));
    let record = snap
        .sessions
        .iter()
        .find(|r| r.session.id == "s-kept")
        .and_then(|r| r.record.clone())
        .expect("the desktop record's path");
    assert!(record.ends_with("local_c2.json"), "{}", record.display());
    let before = fs::read(&record).unwrap();

    let reindex = engine.reindex();
    let body = json!({ "archived": true });
    let ctx = Ctx::new(&snap).with_host(&reindex);
    let r = api(&ctx, "POST", "/api/sessions/s-kept/archive", Some(&body));
    assert_eq!((r.status, &r.body), (200, &json!({ "ok": true })));
    let after = fs::read(&record).unwrap();
    let expect = String::from_utf8(before)
        .unwrap()
        .replace("\"isArchived\": false", "\"isArchived\": true");
    assert_eq!(String::from_utf8(after).unwrap(), expect);

    // Well inside INDEX_POLL: only the request makes this tick scan.
    let soon = t0 + Duration::from_millis(100);
    assert!(Duration::from_millis(100) < INDEX_POLL);
    assert!(engine.tick(soon), "the re-read changed a row");
    let snap = engine.snapshot();
    assert!(archived(&snap, "s-kept"));
    assert!(archived(&snap, "s-archived"));

    // And back, through the snapshot it now publishes.
    let body = json!({ "archived": false });
    let ctx = Ctx::new(&snap).with_host(&reindex);
    let r = api(
        &ctx,
        "POST",
        "/api/sessions/s-archived/archive",
        Some(&body),
    );
    assert_eq!(r.status, 200, "{}", r.body);
    assert!(engine.tick(soon + Duration::from_millis(100)));
    assert!(!archived(&engine.snapshot(), "s-archived"));
}

#[test]
fn without_a_request_the_change_waits_for_the_index_poll() {
    let home = Home::new("poll");
    let mut engine = engine(&home.0);
    // The poll cadence of a reader that isn't watched (index on change: `tests/index_on_change.rs`).
    engine.set_watching(false);
    let t0 = Instant::now();
    engine.prime(t0);
    engine.tick(t0);
    let snap = engine.snapshot();
    // No host: the record is written, nobody asks for a re-read.
    let body = json!({ "archived": true });
    let r = api(
        &Ctx::new(&snap),
        "POST",
        "/api/sessions/s-kept/archive",
        Some(&body),
    );
    assert_eq!(r.status, 200);
    engine.tick(t0 + Duration::from_millis(100));
    assert!(!archived(&engine.snapshot(), "s-kept"));
    engine.tick(t0 + INDEX_POLL);
    assert!(archived(&engine.snapshot(), "s-kept"));
}
