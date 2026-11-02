//! Plugins end to end (SY-44.3): a test plugin copied into a temp config dir's `plugins`
//! folder, found, approved through the store, loaded into the provider registry and read by the
//! engine. These tests change the global registry, so they run here (their own process), one at a
//! time. They need Deno (`scripts/fetch-deno.sh`) and skip without it unless
//! `SWITCHYARD_REQUIRE_DENO=1`. Nothing here reads the real home, config or DB.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::json;
use switchyard_core::engine::Engine;
use switchyard_core::model::{Config, Paths, ProviderId};
use switchyard_core::platform::{Platform, ProcInfo, ProcPath, ProcStart};
use switchyard_core::plugins::active;
use switchyard_core::plugins::testkit::{Tmp, control, deno, host, test_plugin};
use switchyard_core::plugins::trust::{PluginDirs, State};
use switchyard_core::providers::{FIRST_PARTY, registry};
use switchyard_core::store::Store;

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

const ID: ProviderId = ProviderId::from_static("sy_test");

/// No processes.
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

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap() {
        let e = e.unwrap();
        std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

struct World {
    tmp: Tmp,
    data: PathBuf,
    store: Store,
    cfg: Config,
}

impl World {
    fn new(tag: &str) -> World {
        let tmp = Tmp::new(tag);
        let data = tmp.path().join("agent-data");
        std::fs::create_dir_all(data.join("sessions")).unwrap();
        copy_dir(
            &test_plugin("sy_test"),
            &tmp.path().join("config/plugins/sy_test"),
        );
        let store = Store::open(&tmp.path().join("switchyard.db")).unwrap();
        let mut cfg = Config::defaults(&Paths {
            home: tmp.path().to_path_buf(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        // Only the plugin: no first-party provider reads anything.
        for id in FIRST_PARTY {
            cfg.plugin_mut(id).enabled = Some(false);
        }
        cfg.plugin_mut(ID)
            .settings
            .insert("data_dir".into(), json!(data.display().to_string()));
        World {
            tmp,
            data,
            store,
            cfg,
        }
    }

    fn dirs(&self) -> PluginDirs {
        PluginDirs {
            first_party: None,
            third_party: Some(self.tmp.path().join("config/plugins")),
        }
    }

    fn plugin_dir(&self) -> PathBuf {
        std::fs::canonicalize(self.tmp.path().join("config/plugins/sy_test")).unwrap()
    }

    fn load(&self, h: &Arc<switchyard_core::plugins::host::Host>) -> Arc<active::Active> {
        active::load(
            &self.cfg,
            &self.store.plugin_approvals().unwrap(),
            self.dirs(),
            Arc::clone(h),
        )
    }

    fn approve(&self, a: &active::Active) {
        let i = a.installed.iter().find(|i| i.id == "sy_test").unwrap();
        self.store
            .approve_plugin(
                &i.id,
                &i.dir.to_string_lossy(),
                i.hash.as_deref().unwrap(),
                0,
            )
            .unwrap();
    }

    fn state(&self, a: &active::Active) -> State {
        a.installed
            .iter()
            .find(|i| i.id == "sy_test")
            .unwrap()
            .state
            .clone()
    }
}

fn ids(engine: &Engine) -> Vec<String> {
    let mut v: Vec<String> = engine
        .snapshot()
        .sessions
        .iter()
        .map(|r| r.session.id.clone())
        .collect();
    v.sort();
    v
}

fn tick_until(engine: &mut Engine, what: &str, ok: impl Fn(&Engine) -> bool) {
    let start = Instant::now();
    let mut now = Instant::now();
    while !ok(engine) {
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "timed out waiting for {what}"
        );
        now += Duration::from_secs(3);
        engine.tick(now);
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_third_party_plugin_is_off_until_approved_and_again_after_it_changes() {
    let _g = serial();
    let w = World::new("trust");
    let (h, _) = host(w.tmp.path());
    let a = w.load(&h);
    assert_eq!(w.state(&a), State::NeedsApproval);
    assert!(
        registry::manifest(ID).is_none(),
        "not in the registry before approval"
    );
    assert!(h.entry("sy_test").is_none(), "not registered with the host");

    w.approve(&a);
    let a = w.load(&h);
    assert_eq!(w.state(&a), State::Ready);
    assert!(registry::manifest(ID).is_some_and(|m| m.is_plugin()));

    // A user-set program path is config, not hashed: still loaded.
    let mut w2 = w;
    w2.cfg.plugin_mut(ID).program_path = Some(PathBuf::from("/opt/x/sy-test-agent"));
    let a = w2.load(&h);
    assert_eq!(w2.state(&a), State::Ready);

    // Any file in the folder changing needs a new approval.
    std::fs::write(w2.plugin_dir().join("extra.ts"), "export {};\n").unwrap();
    let a = w2.load(&h);
    assert_eq!(w2.state(&a), State::Changed);
    assert!(registry::manifest(ID).is_none());
    assert!(h.entry("sy_test").is_none());

    // Turned off in the config: off even when approved.
    w2.approve(&a);
    w2.cfg.plugin_mut(ID).enabled = Some(false);
    let a = w2.load(&h);
    assert_eq!(w2.state(&a), State::Disabled);
    registry::set_plugins(Vec::new());
    h.shutdown();
}

#[test]
fn first_party_ids_and_shared_ids_are_conflicts() {
    let _g = serial();
    let w = World::new("conflict");
    let base = w.tmp.path().join("config/plugins");
    // A copy claiming agy's id, and a second folder claiming sy_test's.
    for (folder, id) in [("fake_agy", "agy"), ("sy_test_copy", "sy_test")] {
        copy_dir(&test_plugin("sy_test"), &base.join(folder));
        let m = base.join(folder).join("switchyard-plugin.json");
        let text = std::fs::read_to_string(&m)
            .unwrap()
            .replace("\"sy_test\"", &format!("\"{id}\""));
        std::fs::write(&m, text).unwrap();
    }
    let (h, _) = host(w.tmp.path());
    let a = w.load(&h);
    let states: Vec<(String, bool)> = a
        .installed
        .iter()
        .map(|i| (i.id.clone(), matches!(i.state, State::Conflict(_))))
        .collect();
    assert_eq!(states.iter().filter(|(_, c)| *c).count(), 3, "{states:?}");
    assert!(registry::plugin_keys().is_empty());
    registry::set_plugins(Vec::new());
}

#[test]
fn the_engine_shows_an_approved_plugin_and_keeps_its_rows_while_it_crashes() {
    let _g = serial();
    if deno().is_none() {
        return;
    }
    let w = World::new("engine");
    std::fs::write(
        w.data.join("sessions/s1.json"),
        r#"{"id": "s1", "title": "one"}"#,
    )
    .unwrap();
    std::fs::write(
        w.data.join("live.json"),
        r#"[{"id": "s1", "status": "busy"}]"#,
    )
    .unwrap();
    let (h, _) = host(w.tmp.path());
    let a = w.load(&h);
    w.approve(&a);
    let mut engine = Engine::new(&w.cfg, NoProcs);
    engine.set_inline_index(true);
    engine.prime(Instant::now());
    assert!(ids(&engine).is_empty(), "nothing before approval");
    assert_eq!(h.starts(), 0, "no Deno while no plugin is on");

    w.load(&h);
    tick_until(&mut engine, "the plugin's row", |e| ids(e) == ["s1"]);
    tick_until(&mut engine, "its live status", |e| {
        e.snapshot().live.iter().any(|r| r.session.id == "s1")
    });
    let row = engine.snapshot().sessions[0].clone();
    assert_eq!(row.session.provider, ID);
    assert_eq!(
        row.resume.as_ref().map(|r| r.argv.clone()),
        None,
        "no cwd: no resume"
    );

    // It crashes on every call now: its indexed row stays.
    control(&w.data, json!({"mode": "crash"}));
    let mut now = Instant::now();
    for _ in 0..5 {
        now += Duration::from_secs(3);
        engine.tick(now);
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(ids(&engine), ["s1"], "its last good rows stay");
    assert!(h.restarts("sy_test") >= 1);

    // Back to normal: it loads again after its backoff and is current again.
    control(&w.data, json!({"mode": "ok"}));
    std::fs::write(
        w.data.join("sessions/s2.json"),
        r#"{"id": "s2", "title": "two"}"#,
    )
    .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    tick_until(&mut engine, "the new row", |e| ids(e) == ["s1", "s2"]);

    // Revoked: its rows are hidden, the host forgets it.
    w.store.revoke_plugin("sy_test").unwrap();
    w.load(&h);
    tick_until(&mut engine, "the rows to go", |e| ids(e).is_empty());
    registry::set_plugins(Vec::new());
    h.shutdown();
}
