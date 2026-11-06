//! The P6 swap end to end (SY-44.7.2): the first-party plugins loaded the way the app loads them
//! (`plugins::active::load`) read their agents, with the Rust readers beside them as their shadow,
//! and `plugins.<id>.reader: "rust"` puts the Rust reader back (the rollback). The agy plugin and
//! the Rust agy reader are pointed at different folders here (the plugin at a staged fixture, the
//! Rust reader at an empty one), so which side's rows the engine serves shows in the rows.
//! `active` and the registry's readers are global, so these tests run here (their own process),
//! one at a time. They need Deno (`scripts/fetch-deno.sh`) and skip without it unless
//! `SWITCHYARD_REQUIRE_DENO=1`. Nothing here reads the real home, config or DB.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::json;
use switchyard_core::engine::Engine;
use switchyard_core::model::{Config, Paths, ReaderSide};
use switchyard_core::platform::{Platform, ProcInfo, ProcPath, ProcStart};
use switchyard_core::plugins::host::Host as PluginHost;
use switchyard_core::plugins::shadow_run::{Counts, counts_file};
use switchyard_core::plugins::testkit::{Tmp, deno, host, plugins_dir, stage_case};
use switchyard_core::plugins::trust::{PluginDirs, State};
use switchyard_core::plugins::{active, paired, serve, shadow_pair};
use switchyard_core::providers::{agy, claude_code, opencode, registry};
use switchyard_core::store::{SearchSync, Store};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// The fixture's one agy session.
const SESSION: &str = "556bfe30-006e-4e8c-aca8-3c06ee06f97e";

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

/// agy only: its plugin reads the staged fixture, its Rust reader an empty folder.
fn config(tmp: &Tmp) -> Config {
    let case = tmp.path().join("case");
    if !case.exists() {
        stage_case(
            &plugins_dir().join("test/fixtures/agy/waiting-permission"),
            &case,
        );
    }
    let empty = tmp.path().join("rust-agy");
    std::fs::create_dir_all(&empty).unwrap();
    let mut cfg = Config::defaults(&Paths {
        home: tmp.path().to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    cfg.projects_root = case.join("projects");
    cfg.agy_dir = empty;
    cfg.plugin_mut(agy::ID).settings.insert(
        "data_dir".into(),
        json!(case.join("data").display().to_string()),
    );
    cfg.plugin_mut(claude_code::ID).enabled = Some(false);
    cfg.plugin_mut(opencode::ID).enabled = Some(false);
    cfg
}

fn rollback(cfg: &Config) -> Config {
    let mut c = cfg.clone();
    c.plugin_mut(agy::ID).reader = Some(ReaderSide::Rust);
    c
}

fn load(cfg: &Config, h: &Arc<PluginHost>) -> State {
    let dirs = PluginDirs {
        first_party: Some(plugins_dir().join("first-party")),
        third_party: None,
    };
    let a = active::load(cfg, &[], dirs, Arc::clone(h));
    a.installed
        .iter()
        .find(|i| i.id == "agy")
        .expect("no agy plugin")
        .state
        .clone()
}

fn agy_manifest() -> &'static registry::Manifest {
    registry::manifest(agy::ID).unwrap()
}

/// The engine's agy session ids after it has indexed (the plugin's first load included).
fn indexed(engine: &mut Engine) -> Vec<String> {
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        engine.index_now(Instant::now()).unwrap();
        let ids: Vec<String> = engine
            .snapshot()
            .sessions
            .iter()
            .filter(|r| r.session.provider == agy::ID)
            .map(|r| r.session.id.clone())
            .collect();
        if !ids.is_empty() || Instant::now() > deadline {
            return ids;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn counts(file: &Path, settled: u64) -> Counts {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let c = Counts::read(file).unwrap_or_default();
        if c.index.settled >= settled || Instant::now() > deadline {
            return c;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn the_plugin_reads_and_the_rust_reader_shadows_it() {
    let _one = serial();
    if deno().is_none() {
        return;
    }
    let tmp = Tmp::new("reader-swap");
    let cfg = config(&tmp);
    let (h, _) = host(tmp.path());
    // A config from before P6 (no `reader` key): the plugin reads, and serves its capabilities.
    assert_eq!(load(&cfg, &h), State::Reader);
    assert!(registry::plugin_reads(agy::ID));
    assert!(paired::plugin_reads(agy_manifest(), &cfg));
    assert!(paired::build(agy_manifest(), &cfg).reads_through_plugin());
    assert!(serve::switched_on(&cfg, agy::ID));
    let entry = h.entry("agy").unwrap();
    let file = counts_file(&tmp.path().join("data"), agy::ID);
    shadow_pair::attach(shadow_pair::start(Arc::clone(&h), entry, file.clone()).unwrap());
    let mut engine = Engine::new(&cfg, NoProcs);
    engine.set_machine("box");
    // The plugin's row is served: the Rust reader, beside it, sees an empty folder.
    assert_eq!(indexed(&mut engine), [SESSION]);
    for _ in 0..3 {
        engine.index_now(Instant::now()).unwrap();
    }
    drop(engine);
    shadow_pair::detach(agy::ID);
    let c = counts(&file, 2);
    assert_eq!(c.reader, Some(ReaderSide::Plugin), "{c:?}");
    assert!(c.index.settled >= 2, "{c:?}");
    // The row only the plugin has, in every settled pass: the comparison runs.
    assert_eq!(c.index.only_plugin, c.index.settled, "{c:?}");
    assert_eq!(
        (c.index.only_rust, c.plugin_errors, c.panics),
        (0, 0, 0),
        "{c:?}"
    );
    assert!(c.summary().starts_with("DIFFERS"), "{}", c.summary());
    assert!(c.summary().contains("the Rust reader shadowing the plugin"));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(!text.contains(SESSION) && !text.contains(&*tmp.path().to_string_lossy()));
    h.shutdown();
}

#[test]
fn the_rollback_setting_puts_the_rust_reader_back() {
    let _one = serial();
    if deno().is_none() {
        return;
    }
    let tmp = Tmp::new("reader-rollback");
    let cfg = config(&tmp);
    let back = rollback(&cfg);
    let (h, _) = host(tmp.path());
    // Loaded under the rollback: the plugin shadows, the registry lists no reader, the Rust reader
    // is built, and the capability switch defaults off.
    assert_eq!(load(&back, &h), State::Shadow);
    assert!(!registry::plugin_reads(agy::ID));
    assert!(!paired::build(agy_manifest(), &back).reads_through_plugin());
    assert!(!serve::switched_on(&back, agy::ID));
    let mut engine = Engine::new(&back, NoProcs);
    engine.index_now(Instant::now()).unwrap();
    let agy_rows = |e: &Engine| {
        e.snapshot()
            .sessions
            .iter()
            .filter(|r| r.session.provider == agy::ID)
            .count()
    };
    assert_eq!(
        agy_rows(&engine),
        0,
        "the Rust reader reads its empty folder"
    );
    drop(engine);
    // Loaded with the plugin reading, then rolled back while the engine runs: the config alone
    // (before the app loads the plugins again) builds the Rust reader back for agy.
    assert_eq!(load(&cfg, &h), State::Reader);
    let mut engine = Engine::new(&cfg, NoProcs);
    assert_eq!(indexed(&mut engine), [SESSION]);
    engine.set_config(back.clone());
    let t0 = Instant::now();
    engine.set_inline_index(true);
    let mut gone = false;
    for i in 1..=20u64 {
        engine.tick(t0 + Duration::from_secs(3 * i));
        if agy_rows(&engine) == 0 {
            gone = true;
            break;
        }
    }
    assert!(gone, "the Rust reader didn't take over");
    // And forward again.
    engine.set_config(cfg.clone());
    let back_on = (21..=80u64).any(|i| {
        engine.tick(t0 + Duration::from_secs(3 * i));
        if agy_rows(&engine) == 0 {
            std::thread::sleep(Duration::from_millis(50));
        }
        agy_rows(&engine) == 1
    });
    assert!(back_on, "the plugin didn't read again");
    h.shutdown();
}

/// AC #5: the swap erases no row. A session the Rust reader finds and the plugin doesn't keeps
/// its search row while the plugin reads (the Rust reader beside it still finds it); a row
/// neither side finds goes, as before P6.
#[test]
fn a_session_only_the_rust_shadow_finds_keeps_its_search_row() {
    let _one = serial();
    if deno().is_none() {
        return;
    }
    let tmp = Tmp::new("reader-keeps");
    // The other way round from `config`: the Rust reader reads the fixture, the plugin an empty
    // folder.
    let mut cfg = config(&tmp);
    let empty = cfg.agy_dir.clone();
    cfg.agy_dir = tmp.path().join("case/data");
    cfg.plugin_mut(agy::ID)
        .settings
        .insert("data_dir".into(), json!(empty.display().to_string()));
    let (h, _) = host(tmp.path());
    let store = Store::open_in_memory().unwrap();
    let full: std::collections::BTreeSet<_> = [agy::ID].into();
    let mut sync = SearchSync::default();
    // Before the swap (the rollback is the same arrangement): the Rust reader's row is indexed.
    let back = rollback(&cfg);
    assert_eq!(load(&back, &h), State::Shadow);
    let mut engine = Engine::new(&back, NoProcs);
    assert_eq!(indexed(&mut engine), [SESSION]);
    let r = store
        .sync_search(&engine.snapshot().sessions, &full, &mut sync)
        .unwrap();
    assert_eq!(r.added, 1, "{r:?}");
    drop(engine);
    // The plugin reads and finds nothing; its full pass leaves the row, as the Rust reader beside
    // it still finds the session.
    assert_eq!(load(&cfg, &h), State::Reader);
    let mut engine = Engine::new(&cfg, NoProcs);
    for _ in 0..3 {
        engine.index_now(Instant::now()).unwrap();
    }
    assert!(
        engine
            .snapshot()
            .sessions
            .iter()
            .all(|r| r.session.provider != agy::ID),
        "the plugin reads an empty folder"
    );
    assert!(paired::rust_has(agy::ID, SESSION));
    let r = store
        .sync_search(&engine.snapshot().sessions, &full, &mut sync)
        .unwrap();
    assert_eq!(r.removed, 0, "{r:?}");
    // The engine gone (a restart): a snapshot from before it may still be synced, so the row
    // stays.
    drop(engine);
    assert!(paired::rust_has(agy::ID, SESSION));
    // With no Rust reader beside the plugin any more (an engine installed without a paired
    // slot for agy: here the shadow turned off), only the plugin's rows count and the row goes.
    let mut alone = cfg.clone();
    alone.plugin_mut(agy::ID).shadow = Some(false);
    alone.plugin_mut(agy::ID).reader = Some(ReaderSide::Plugin);
    drop(Engine::new(&alone, NoProcs));
    assert!(!paired::rust_has(agy::ID, SESSION));
    let r = store.sync_search(&[], &full, &mut sync).unwrap();
    assert_eq!(r.removed, 1, "{r:?}");
    h.shutdown();
}
