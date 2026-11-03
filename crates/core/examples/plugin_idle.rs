//! The P2 idle budget run (SY-44.3, spec §12): the real engine, as the app runs it (this
//! machine's config and agent data, today's cadence: live every 500 ms, index every 2 s), with
//! the test plugin `sy_test` approved and loaded, and no window. `scripts/measure-plugin-idle.py`
//! starts it and takes the CPU time of this process and its Deno host over 60 s.
//!
//! `--no-plugin` runs the engine alone, for the baseline. `--shadow` (SY-44.4) runs the
//! first-party agy plugin as the app does in P3: in shadow state, beside the Rust agy reader,
//! reading this machine's agy store at the engine's cadence (`plugins::shadow_run`), its counts
//! in a scratch file. Nothing is printed but counts: the test plugin reads a synthetic data dir,
//! and the real agent data stays inside the engine and the shadow.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::json;
use switchyard_core::engine::Engine;
use switchyard_core::model::{CONFIG_FILE, Config, Paths, ProviderId, app_data_dir, read_config};
use switchyard_core::platform::native;
use switchyard_core::plugins::host::{Host, Runtime};
use switchyard_core::plugins::manifest::PluginManifest;
use switchyard_core::plugins::testkit::{Tmp, test_plugin};
use switchyard_core::plugins::trust::{self, PluginDirs};
use switchyard_core::plugins::{active, shadow_run};
use switchyard_core::store::PluginApproval;

const ID: ProviderId = ProviderId::from_static("sy_test");

fn copy_dir(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for e in std::fs::read_dir(from).unwrap().flatten() {
        std::fs::copy(e.path(), to.join(e.file_name())).unwrap();
    }
}

fn main() {
    let shadow = std::env::args().any(|a| a == "--shadow");
    let plugin = !shadow && !std::env::args().any(|a| a == "--no-plugin");
    let paths = Paths::from_env().expect("no HOME");
    let file = app_data_dir(&paths).join(CONFIG_FILE);
    let mut cfg: Config = read_config(&file, &paths).unwrap_or_else(|_| Config::defaults(&paths));
    let tmp = Tmp::new("idle");
    if plugin {
        // A few synthetic sessions and one live row, so each index and live call has work.
        let data = tmp.path().join("agent-data");
        for i in 0..20 {
            tmp.write(
                &format!("agent-data/sessions/s{i}.json"),
                &json!({"id": format!("s{i}"), "title": format!("synthetic {i}"), "turns": i})
                    .to_string(),
            );
        }
        tmp.write(
            "agent-data/live.json",
            r#"[{"id": "s0", "status": "idle"}]"#,
        );
        let dir = tmp.path().join("config/plugins/sy_test");
        copy_dir(&test_plugin("sy_test"), &dir);
        let dir = std::fs::canonicalize(&dir).unwrap();
        cfg.plugin_mut(ID)
            .settings
            .insert("data_dir".into(), json!(data.display().to_string()));
        let m = PluginManifest::read(&dir, false).unwrap();
        let hash = trust::permission_hash(&dir, &m).unwrap();
        let approvals = [(
            ID.as_str().to_owned(),
            PluginApproval {
                dir: dir.display().to_string(),
                hash,
                approved_at: 0,
            },
        )];
        let host = Host::new(
            Runtime::find(tmp.path().join("rt")),
            Arc::new(native()),
            Arc::new(|_: &str| {}),
        );
        let dirs = PluginDirs {
            first_party: None,
            third_party: Some(tmp.path().join("config/plugins")),
        };
        let a = active::load(&cfg, &approvals, dirs, host);
        let ready = a.installed.iter().filter(|i| i.ready()).count();
        eprintln!("plugins ready: {ready}");
        assert_eq!(ready, 1, "sy_test didn't load");
    }
    let mut engine = Engine::new(&cfg, native());
    if shadow {
        let host = Host::new(
            Runtime::find(tmp.path().join("rt")),
            Arc::new(native()),
            Arc::new(|_: &str| {}),
        );
        let dirs = PluginDirs {
            first_party: Some(test_plugin("../first-party")),
            third_party: None,
        };
        let a = active::load(&cfg, &[], dirs, host);
        let i = a
            .installed
            .iter()
            .find(|i| i.shadow())
            .expect("agy isn't in shadow state");
        let entry = a.host.entry(&i.id).expect("not registered");
        let file = shadow_run::counts_file(tmp.path(), entry.manifest.id);
        let tee = shadow_run::start(Arc::clone(&a.host), entry, &cfg, Arc::new(native()), file)
            .expect("no shadow thread");
        engine.set_shadow(tee);
        eprintln!("shadow: {}", i.id);
    }
    let first = engine.prime(std::time::Instant::now());
    eprintln!(
        "primed: {} live, {} sessions, {} errors",
        first.live.len(),
        first.sessions.len(),
        engine.errors().len()
    );
    let stop = AtomicBool::new(false);
    engine.run(&stop, |_, _| {});
}
