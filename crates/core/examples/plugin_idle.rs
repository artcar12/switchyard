//! The P2 idle budget run (SY-44.3, spec §12): the real engine, as the app runs it (this
//! machine's config and agent data, today's cadence: live every 500 ms, each reader indexed on a
//! change under its folders or every 60 s, SY-44.11; `--no-watch` indexes every 2 s), with
//! the test plugin `sy_test` approved and loaded, and no window. `scripts/measure-plugin-idle.py`
//! starts it and takes the CPU time of this process and its Deno host over 60 s.
//!
//! `--no-plugin` runs the engine alone, for the baseline. `--shadow` (SY-44.4) runs the
//! first-party plugins as the app does in P4: each in shadow state, beside its Rust reader,
//! reading this machine's store at the engine's cadence (`plugins::shadow_run`), its counts in a
//! scratch file. `--plugin-alone` (SY-44.10) is the P6 projection: a first-party plugin is the
//! engine's provider in place of its Rust reader, with no shadow and no comparison. `--only <id>`
//! (SY-44.5) picks the plugin: with `--shadow`, the one shadow to run (default: every one); with
//! `--plugin-alone`, the ones to run alone, comma separated (default: agy; SY-44.12 runs
//! `claude_code,agy,opencode`). `--paired` (SY-44.7.2) is the app since the P6 swap: each
//! first-party plugin reads its agent with its Rust reader beside it as the shadow
//! (`plugins::paired`, `plugins::shadow_pair`); `--only` picks the agents read that way, the rest
//! read by their Rust readers. The other modes put every first-party agent back on its Rust reader
//! (`reader: "rust"`), so they measure what they did before the swap. Nothing is printed but
//! counts: the test
//! plugin reads a synthetic data dir, and the real agent data stays inside the engine and the
//! plugins.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use serde_json::json;
use switchyard_core::engine::{Engine, Row, WATCH_FILE, WatchStatus};
use switchyard_core::model::{
    CONFIG_FILE, Config, Paths, ProviderId, ReaderSide, app_data_dir, read_config,
};
use switchyard_core::platform::native;
use switchyard_core::plugins::host::{Host, INIT_DEADLINE, Runtime};
use switchyard_core::plugins::manifest::PluginManifest;
use switchyard_core::plugins::provider::PluginProvider;
use switchyard_core::plugins::testkit::{Tmp, test_plugin};
use switchyard_core::plugins::trust::{self, PluginDirs};
use switchyard_core::plugins::{active, shadow_pair, shadow_run};
use switchyard_core::providers::{FIRST_PARTY, SessionProvider, registry};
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
    let alone = std::env::args().any(|a| a == "--plugin-alone");
    let paired = std::env::args().any(|a| a == "--paired");
    // Every reader indexed every 2 s, as before SY-44.11 (index on change off).
    let no_watch = std::env::args().any(|a| a == "--no-watch");
    assert!(
        [shadow, alone, paired].iter().filter(|m| **m).count() <= 1,
        "--shadow, --plugin-alone and --paired measure different things"
    );
    let only: Option<String> = {
        let args: Vec<String> = std::env::args().collect();
        args.iter()
            .position(|a| a == "--only")
            .map(|i| args.get(i + 1).expect("--only takes a plugin id").clone())
    };
    let plugin = !shadow && !alone && !paired && !std::env::args().any(|a| a == "--no-plugin");
    let paths = Paths::from_env().expect("no HOME");
    let file = app_data_dir(&paths).join(CONFIG_FILE);
    let mut cfg: Config = read_config(&file, &paths).unwrap_or_else(|_| Config::defaults(&paths));
    for id in FIRST_PARTY {
        let picked = only
            .as_deref()
            .is_none_or(|o| o.split(',').any(|o| o == id.as_str()));
        let p = cfg.plugin_mut(id);
        p.reader = Some(if paired && picked {
            ReaderSide::Plugin
        } else {
            ReaderSide::Rust
        });
        p.shadow = None;
    }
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
        let host = Host::new(runtime(&tmp), Arc::new(native()), Arc::new(|_: &str| {}));
        let dirs = PluginDirs {
            first_party: None,
            third_party: Some(tmp.path().join("config/plugins")),
        };
        let a = active::load(&cfg, &approvals, dirs, host);
        let ready = a.installed.iter().filter(|i| i.ready()).count();
        eprintln!("plugins ready: {ready}");
        assert_eq!(ready, 1, "sy_test didn't load");
    }
    // The first-party plugins as the app loads them: each in shadow state, registered with the
    // host only (`--only` keeps one).
    let first_party = |only: Option<&str>| {
        let host = Host::new(runtime(&tmp), Arc::new(native()), Arc::new(|_: &str| {}));
        let dirs = PluginDirs {
            first_party: Some(test_plugin("../first-party")),
            third_party: None,
        };
        let a = active::load(&cfg, &[], dirs, host);
        let entries: Vec<_> = a
            .installed
            .iter()
            .filter(|i| i.beside_rust() && only.is_none_or(|o| i.id == o))
            .map(|i| a.host.entry(&i.id).expect("not registered"))
            .collect();
        assert!(
            !entries.is_empty(),
            "no first-party plugin in shadow state: {only:?}"
        );
        (a, entries)
    };
    let mut engine = if alone {
        let ids = only.as_deref().unwrap_or("agy");
        let (a, entries) = first_party(None);
        let mut providers: Vec<Box<dyn SessionProvider>> = Vec::new();
        for id in ids.split(',') {
            let entry = entries
                .iter()
                .find(|e| e.manifest.id.as_str() == id)
                .unwrap_or_else(|| panic!("no first-party plugin in shadow state: {id}"))
                .clone();
            eprintln!("plugin alone: {id}");
            let mut p = PluginProvider::new(entry.manifest.id, Arc::clone(&a.host), entry, &cfg);
            // Wait out the Worker's first load rather than fail the first live read.
            p.load_wait = INIT_DEADLINE * 2;
            providers.push(Box::new(p));
        }
        Engine::replacing_all(&cfg, native(), providers)
    } else if paired {
        // Loaded as the app loads them: the picked agents' plugins read (the registry's readers),
        // and each gets the reversed shadow's comparing thread, its counts in a scratch file.
        let (a, _) = first_party(None);
        for i in a.installed.iter().filter(|i| i.reader()) {
            let entry = a.host.entry(&i.id).expect("not registered");
            let id = entry.manifest.id;
            assert!(registry::plugin_reads(id), "{id}: the plugin can't run");
            let file = shadow_run::counts_file(tmp.path(), id);
            eprintln!("paired: {} (counts in {})", id.as_str(), file.display());
            shadow_pair::attach(
                shadow_pair::start(Arc::clone(&a.host), entry, file).expect("no shadow thread"),
            );
        }
        Engine::new(&cfg, native())
    } else {
        Engine::new(&cfg, native())
    };
    if shadow {
        let (a, entries) = first_party(only.as_deref());
        for entry in entries {
            let id = entry.manifest.id;
            let file = shadow_run::counts_file(tmp.path(), id);
            let tee = shadow_run::start(Arc::clone(&a.host), entry, &cfg, Arc::new(native()), file)
                .expect("no shadow thread");
            engine.set_shadow(tee);
            eprintln!("shadow: {}", id.as_str());
        }
    }
    let watch_file = tmp.path().join(WATCH_FILE);
    engine.set_watch_status(watch_file.clone());
    if no_watch {
        engine.set_watching(false);
    }
    let first = engine.prime(std::time::Instant::now());
    eprintln!(
        "primed: {} live, {} sessions, {} errors",
        first.live.len(),
        first.sessions.len(),
        engine.errors().len()
    );
    // Once, 10 s in (inside the settle time), counts by provider, so a run can show the agy and
    // opencode rows came through, and how each reader is indexed.
    let start = std::time::Instant::now();
    let mut told = false;
    let stop = AtomicBool::new(false);
    engine.run(&stop, |snap, _| {
        if told || start.elapsed() < std::time::Duration::from_secs(10) {
            return;
        }
        told = true;
        let of = |id: &str, rows: &mut dyn Iterator<Item = &Row>| {
            rows.filter(|r| r.session.provider.as_str() == id).count()
        };
        eprintln!(
            "after 10 s: {} live ({} agy, {} opencode), {} sessions ({} agy, {} opencode)",
            snap.live.len(),
            of("agy", &mut snap.live.iter()),
            of("opencode", &mut snap.live.iter()),
            snap.sessions.len(),
            of("agy", &mut snap.sessions.iter().map(|r| &**r)),
            of("opencode", &mut snap.sessions.iter().map(|r| &**r))
        );
        // How each reader is indexed (state and folder counts only; the reasons name paths).
        if let Some(w) = WatchStatus::read(&watch_file) {
            let line: Vec<String> = w
                .readers
                .iter()
                .map(|r| format!("{} {} {}", r.reader, r.state, r.folders))
                .collect();
            eprintln!("readers: {}", line.join(", "));
        }
    });
}

/// The plugin runtime, or stop: without Deno the host never starts, and every plugin case would
/// measure the engine alone and look cheap (a 2026-11-06 run did exactly that).
fn runtime(tmp: &Tmp) -> Result<Runtime, String> {
    match Runtime::find(tmp.path().join("rt")) {
        Ok(rt) => Ok(rt),
        Err(e) => panic!("plugin runtime: {e}"),
    }
}
