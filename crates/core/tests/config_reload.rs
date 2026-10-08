//! Config reload and the per-project flip end to end (SY-18.2): an invented Claude Code transcript
//! under a temp home, read by the engine over the real providers, with the config file in a temp
//! data dir. Edits to the file change the next snapshot's classes (and, for a key the providers
//! read, the providers); a bad edit keeps the previous config and is reported; a flip stored in
//! the store is applied, also by an engine started afresh over the reopened store. Nothing here
//! reads the real home, config file or DB; the process table is a fake, empty one.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use switchyard_core::constants::INDEX_POLL;
use switchyard_core::engine::{ConfigStatus, Engine, Flips};
use switchyard_core::model::{CONFIG_FILE, Class, ConfigWatch, LAST_GOOD_FILE, Paths};
use switchyard_core::platform::{Platform, ProcInfo, ProcPath, ProcStart};
use switchyard_core::store::{DB_FILE, Store};

/// A temp dir (canonical), removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "switchyard-reload-{}-{}-{tag}",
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

/// No processes at all.
struct NoProcs;

impl Platform for NoProcs {
    fn is_alive(&self, _: u32) -> bool {
        false
    }
    fn start_time(&self, _: u32) -> Option<ProcStart> {
        None
    }
    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        Some(Vec::new())
    }
    fn parent_pid(&self, _: u32) -> Option<u32> {
        None
    }
    fn arguments(&self, _: u32) -> Option<Vec<String>> {
        None
    }
    fn exe(&self, _: u32) -> Option<ProcPath> {
        None
    }
    fn cwd(&self, _: u32) -> Option<ProcPath> {
        None
    }
    fn open_files(&self, _: u32) -> Option<Vec<PathBuf>> {
        None
    }
}

/// One CLI transcript, run in `~/Projects/garden/sub`.
fn lay_out(home: &Path) {
    let dir = home.join(".claude/projects/-p");
    fs::create_dir_all(&dir).unwrap();
    let cwd = home.join("Projects/garden/sub");
    let line = serde_json::json!({
        "type": "user", "timestamp": "2026-10-01T12:00:00.000Z", "cwd": cwd,
        "message": {"role": "user", "content": "plant the beans"},
    });
    fs::write(dir.join("s-garden.jsonl"), format!("{line}\n")).unwrap();
}

fn paths(home: &Path) -> Paths {
    Paths {
        home: home.to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    }
}

/// Write the config file so the watch sees a change (a new mtime even on a coarse clock).
fn edit(file: &Path, text: &str) {
    std::thread::sleep(Duration::from_millis(15));
    fs::write(file, text).unwrap();
}

struct Rig {
    engine: Engine,
    t0: Instant,
    ms: u64,
    logged: Arc<Mutex<Vec<String>>>,
}

impl Rig {
    fn new(home: &Path, file: &Path, flips: &Flips, status: &ConfigStatus) -> Rig {
        Rig::with(home, file, flips, status, true)
    }

    /// `inline`: index scans run inside `tick`, else on the index thread (the app's way).
    fn with(home: &Path, file: &Path, flips: &Flips, status: &ConfigStatus, inline: bool) -> Rig {
        let mut watch = ConfigWatch::new(file.to_path_buf(), paths(home));
        // As the app's engine supervisor: the file's config, else the last good one.
        let (cfg, error) = status.starting_config(&mut watch);
        let mut engine = Engine::new(&cfg, NoProcs);
        engine.set_inline_index(inline);
        engine.set_machine("box");
        let logged = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&logged);
        engine.set_log(move |l| sink.lock().unwrap().push(l.to_owned()));
        engine.set_flips(flips.clone());
        engine.set_config_status(status.clone());
        engine.watch_config(watch, error);
        let t0 = Instant::now();
        engine.prime(t0);
        let mut rig = Rig {
            engine,
            t0,
            ms: 0,
            logged,
        };
        rig.tick(); // the full index
        if !inline {
            rig.until_indexed();
        }
        rig
    }

    /// Tick (one `INDEX_POLL` of engine time each, a few ms of real time) until no scan runs on
    /// the index thread; each tick must return at once.
    fn until_indexed(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let t = Instant::now();
            self.tick();
            assert!(t.elapsed() < Duration::from_millis(500), "a tick waited");
            if !self.engine.indexing() {
                return;
            }
            assert!(Instant::now() < deadline, "the scan never finished");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The next tick that polls the config file. True when the engine reported a change.
    fn tick(&mut self) -> bool {
        self.ms += INDEX_POLL.as_millis() as u64;
        self.engine.tick(self.t0 + Duration::from_millis(self.ms))
    }

    /// (project, class) of the one session.
    fn row(&self) -> (Option<String>, Class) {
        let snap = self.engine.snapshot();
        assert_eq!(snap.sessions.len(), 1, "{snap:?}");
        let s = &snap.sessions[0].session;
        assert_eq!(s.id, "s-garden");
        (s.project.clone(), s.class)
    }

    fn logged(&self, part: &str) -> usize {
        let lines = self.logged.lock().unwrap();
        lines.iter().filter(|l| l.contains(part)).count()
    }
}

#[test]
fn edits_reload_without_a_restart_and_a_bad_edit_keeps_the_previous_config() {
    let home = Home::new("reload");
    lay_out(&home.0);
    let file = home.0.join("data").join(CONFIG_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let status = ConfigStatus::default();
    let mut rig = Rig::new(&home.0, &file, &Flips::default(), &status);
    // No file: the defaults.
    assert_eq!(rig.row(), (Some("garden".into()), Class::Personal));
    assert!(!rig.tick(), "nothing changed");

    // work_repos: the class changes at the next tick, no restart, no provider rebuild.
    edit(&file, r#"{"work_repos": ["garden"]}"#);
    assert!(rig.tick());
    assert_eq!(rig.row(), (Some("garden".into()), Class::Work));
    assert_eq!(rig.logged("config file reloaded"), 1);
    assert_eq!(rig.logged("providers rebuilt"), 0);

    // A key the providers read: they are built again and the session read again.
    let root = home.0.join("Projects/garden");
    let text = format!(
        r#"{{"work_repos": ["sub"], "projects_root": {}}}"#,
        serde_json::to_string(&root).unwrap()
    );
    edit(&file, &text);
    assert!(rig.tick());
    assert_eq!(rig.row(), (Some("sub".into()), Class::Work));
    assert_eq!(rig.logged("providers rebuilt"), 1);

    // A bad edit: the previous config stays, the problems are reported once.
    let bad = r#"{"work_repos": "sub", "work_repo": []}"#;
    edit(&file, bad);
    assert!(
        !rig.tick(),
        "just written: read once more first (it may be mid-save)"
    );
    assert!(rig.tick(), "the error is a change");
    assert_eq!(rig.row(), (Some("sub".into()), Class::Work));
    let error = status.error().expect("an error");
    assert!(error.contains("`work_repos`: invalid type"), "{error}");
    assert!(error.contains("did you mean `work_repos`"), "{error}");
    assert!(
        rig.engine.errors().iter().any(|e| e.contains("config")),
        "{:?}",
        rig.engine.errors()
    );
    assert!(!rig.tick());
    edit(&file, bad); // saved again, same problems: not logged again
    assert!(!rig.tick());
    assert!(!rig.tick());
    assert_eq!(rig.logged("invalid type"), 1);

    // Fixed: applied, and the error cleared.
    edit(&file, r#"{"work_repos": []}"#);
    assert!(rig.tick());
    assert_eq!(rig.row(), (Some("garden".into()), Class::Personal));
    assert_eq!(status.error(), None);
    assert!(rig.engine.errors().is_empty(), "{:?}", rig.engine.errors());
    assert_eq!(rig.logged("config: ok again"), 1);
}

#[test]
fn a_provider_paths_write_rebuilds_nothing() {
    let home = Home::new("paths");
    lay_out(&home.0);
    let file = home.0.join("data").join(CONFIG_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"work_repos": ["garden"]}"#).unwrap();
    let mut rig = Rig::new(&home.0, &file, &Flips::default(), &ConfigStatus::default());
    assert_eq!(rig.row().1, Class::Work);
    std::thread::sleep(Duration::from_millis(15));
    // As the opener stores a found CLI.
    switchyard_core::model::store_provider_path(
        &file,
        switchyard_core::model::Provider::ClaudeCode,
        Path::new("/opt/bin/claude"),
    )
    .unwrap();
    assert!(!rig.tick(), "no row changed");
    // Resumes name the bare program; the opener looks the path up in the file at each open.
    let snap = rig.engine.snapshot();
    let resume = snap.sessions[0].resume.as_ref().expect("a resume command");
    assert_eq!(resume.argv[0], "claude");
    assert_eq!(rig.logged("config file reloaded"), 1);
    assert_eq!(rig.logged("providers rebuilt"), 0);
    assert!(!rig.tick());
    assert_eq!(rig.logged("config file reloaded"), 1, "read once, no loop");
}

#[test]
fn a_stored_flip_is_applied_and_survives_a_restart() {
    let home = Home::new("flip");
    lay_out(&home.0);
    let file = home.0.join("data").join(CONFIG_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"work_repos": ["garden"]}"#).unwrap();
    let db = home.0.join("data").join(DB_FILE);
    let flips = Flips::default();
    {
        let mut rig = Rig::new(&home.0, &file, &flips, &ConfigStatus::default());
        assert_eq!(rig.row().1, Class::Work);
        // As the api's override route: store, then hand the whole set over.
        let store = Store::open(&db).unwrap();
        store
            .set_class_override("garden", Some(Class::Personal), 1)
            .unwrap();
        flips.set(store.class_overrides().unwrap());
        assert!(rig.tick());
        assert_eq!(
            rig.row().1,
            Class::Personal,
            "the flip wins over work_repos"
        );
        // A config reload keeps the flip.
        edit(&file, r#"{"work_repos": ["garden", "toys"]}"#);
        rig.tick();
        assert_eq!(rig.logged("config file reloaded"), 1);
        assert_eq!(rig.engine.config().work_repos, ["garden", "toys"]);
        assert_eq!(rig.row().1, Class::Personal);
    }
    // A restart: the app reopens the store and hands its flips to a new engine.
    let store = Store::open(&db).unwrap();
    let flips = Flips::default();
    flips.set(store.class_overrides().unwrap());
    let mut rig = Rig::new(&home.0, &file, &flips, &ConfigStatus::default());
    assert_eq!(rig.row().1, Class::Personal);
    // Cleared: back to the base rule.
    store.set_class_override("garden", None, 2).unwrap();
    flips.set(store.class_overrides().unwrap());
    assert!(rig.tick());
    assert_eq!(rig.row().1, Class::Work);
}

#[test]
fn an_engine_started_again_over_a_bad_file_uses_the_last_good_config() {
    let home = Home::new("restart");
    lay_out(&home.0);
    let file = home.0.join("data").join(CONFIG_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"work_repos": ["garden"]}"#).unwrap();
    // The app's handle, kept across engine restarts.
    let status = ConfigStatus::default();
    {
        let mut rig = Rig::new(&home.0, &file, &Flips::default(), &status);
        assert_eq!(rig.row().1, Class::Work);
        edit(&file, r#"{"work_repos": "garden"}"#);
        rig.tick(); // put off once: just written
        assert!(rig.tick());
        assert!(status.error().is_some());
    } // The engine panicked through and is started again.
    let rig = Rig::new(&home.0, &file, &Flips::default(), &status);
    assert_eq!(
        rig.row().1,
        Class::Work,
        "the last good config, not the defaults"
    );
    let error = status.error().expect("still reported");
    assert!(error.contains("`work_repos`: invalid type"), "{error}");
    assert!(
        rig.engine.errors().iter().any(|e| e.contains("config")),
        "{:?}",
        rig.engine.errors()
    );
    // A cold start (a new app) over the same file: the last good copy beside it.
    let rig = Rig::new(&home.0, &file, &Flips::default(), &ConfigStatus::default());
    assert_eq!(rig.row().1, Class::Work);
    assert!(status.error().is_some());
    // No good copy (the file was bad from the start): the defaults.
    fs::remove_file(file.with_file_name(LAST_GOOD_FILE)).unwrap();
    let rig = Rig::new(&home.0, &file, &Flips::default(), &ConfigStatus::default());
    assert_eq!(rig.row().1, Class::Personal);
}

#[test]
fn a_provider_key_edit_scans_on_the_index_thread_and_swaps_the_providers_in() {
    let home = Home::new("thread");
    lay_out(&home.0);
    let file = home.0.join("data").join(CONFIG_FILE);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, r#"{"work_repos": ["sub"]}"#).unwrap();
    let status = ConfigStatus::default();
    let mut rig = Rig::with(&home.0, &file, &Flips::default(), &status, false);
    assert_eq!(rig.row(), (Some("garden".into()), Class::Personal));
    // projects_root moves into garden: the providers are built again, on the index thread,
    // and their scan (the real Claude Code reader's) names the project anew.
    let root = home.0.join("Projects/garden");
    let text = format!(
        r#"{{"work_repos": ["sub"], "projects_root": {}}}"#,
        serde_json::to_string(&root).unwrap()
    );
    edit(&file, &text);
    let t = Instant::now();
    rig.tick();
    assert!(
        t.elapsed() < Duration::from_millis(500),
        "the tick didn't wait"
    );
    assert!(
        rig.engine.indexing(),
        "the rebuild runs on the index thread"
    );
    rig.until_indexed();
    assert_eq!(rig.row(), (Some("sub".into()), Class::Work));
    assert_eq!(rig.logged("providers rebuilt"), 1);
    assert!(rig.engine.errors().is_empty(), "{:?}", rig.engine.errors());
}
