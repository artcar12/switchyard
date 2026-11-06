//! The plugin-served path end to end (SY-44.7.1, P6 prep): the first-party plugins loaded as
//! shadows the way the app loads them (`plugins::active::load`), and `plugins.<id>.
//! capabilities_from_plugin` deciding, per call, whether a plugin or the Rust provider answers.
//! `active` is global, so these tests run here (their own process), one at a time. They need Deno
//! (`scripts/fetch-deno.sh`) and skip without it unless `SWITCHYARD_REQUIRE_DENO=1`. Nothing here
//! reads the real home, config or DB.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::json;
use switchyard_core::api::{Ctx, Host, OpenResponse, OpenVia, api};
use switchyard_core::engine::{Row, Snapshot};
use switchyard_core::model::{Config, Paths, Session};
use switchyard_core::open::OpenError;
use switchyard_core::plugins::host::{Ctx as PluginCtx, Host as PluginHost, Runtime};
use switchyard_core::plugins::testkit::{Tmp, deno, host, plugins_dir};
use switchyard_core::plugins::trust::PluginDirs;
use switchyard_core::plugins::{active, serve};
use switchyard_core::providers::{ResumeCmd, agy};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn serial() -> MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

const ID: &str = "0e4a43d6-3c51-4a35-9a59-5d2fbd2a8f61";

fn config(tmp: &Tmp, on: bool) -> Config {
    let mut cfg = Config::defaults(&Paths {
        home: tmp.path().to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    let data = tmp.path().join("agy");
    std::fs::create_dir_all(&data).unwrap();
    let p = cfg.plugin_mut(agy::ID);
    p.settings
        .insert("data_dir".into(), json!(data.display().to_string()));
    p.capabilities_from_plugin = Some(on);
    cfg
}

fn load(cfg: &Config, h: &Arc<PluginHost>) {
    let dirs = PluginDirs {
        first_party: Some(plugins_dir().join("first-party")),
        third_party: None,
    };
    let a = active::load(cfg, &[], dirs, Arc::clone(h));
    assert!(a.installed.iter().any(|i| i.id == "agy" && i.beside_rust()));
}

/// An agy row whose own (Rust) resume command is marked, so the tests tell the two apart.
fn row() -> Row {
    let mut s: Session = serde_json::from_value(json!({
        "id": ID, "provider": "agy", "machine": "m", "account": "personal", "kind": "cli",
        "open_via": "terminal", "class": "personal", "tooling": false, "cwd": "/work/demo",
        "turns": 1, "archived": false, "dormant": false, "outcome": "ok", "prs": [],
        "project_source": "none", "instance": null, "account_id": null, "project": null,
        "branch": null, "title": null, "summary": null, "needs_user": null,
        "needs_action_text": null, "first_prompt": null, "last_prompt": null,
        "last_reply": null, "created": null, "last": null, "last_message": null,
        "error_kind": null, "api_status": null, "resets_at": null, "pr_finished": null,
        "host_session_id": null, "entrypoint": null, "pid": null, "started": null,
        "status_since": null, "waiting_for": null
    }))
    .unwrap();
    s.cwd = Some("/work/demo".into());
    Row {
        session: s,
        status: None,
        owner: None,
        record: None,
        resume: Some(ResumeCmd {
            cwd: PathBuf::from("/work/demo"),
            argv: vec!["rust-side".into()],
        }),
        prose: None,
    }
}

/// The app's side for the api: the config, and the row Open was handed.
struct Recorder {
    cfg: Config,
    opened: Mutex<Vec<Option<ResumeCmd>>>,
}

impl Host for Recorder {
    fn open(&self, row: &Row) -> Result<OpenResponse, OpenError> {
        self.opened.lock().unwrap().push(row.resume.clone());
        Ok(OpenResponse {
            ok: true,
            via: OpenVia::Terminal,
            instance: None,
            launched: None,
            pending: None,
        })
    }

    fn class_config(&self) -> Option<Config> {
        Some(self.cfg.clone())
    }
}

fn opened_with(cfg: &Config) -> Option<ResumeCmd> {
    let snap = Snapshot {
        at: 1,
        live: vec![],
        sessions: Arc::new(vec![Arc::new(row())]),
    };
    let rec = Recorder {
        cfg: cfg.clone(),
        opened: Mutex::new(Vec::new()),
    };
    let r = api(
        &Ctx::new(&snap).with_host(&rec),
        "POST",
        &format!("/api/sessions/agy:{ID}/open"),
        None,
    );
    assert_eq!(r.status, 200, "{:?}", r.body);
    let mut got = rec.opened.lock().unwrap();
    assert_eq!(got.len(), 1);
    got.pop().unwrap()
}

#[test]
fn the_switch_decides_who_answers_and_open_uses_it() {
    let _one = serial();
    if deno().is_none() {
        return;
    }
    let tmp = Tmp::new("serve-switch");
    let (on, off) = (config(&tmp, true), config(&tmp, false));
    let (h, _) = host(tmp.path());
    load(&on, &h);
    // Loaded up front: a served call waits only briefly for it, and falls back after.
    h.load_for("agy", PluginCtx::Serve, std::time::Duration::from_secs(120))
        .unwrap();
    let rust = row().resume;
    // Off: the Rust provider's answers, and no plugin is asked.
    assert!(serve::serving(&off, agy::ID).is_none());
    assert_eq!(serve::resume(&off, &row()), rust);
    assert!(serve::summary(&off, agy::ID).is_none());
    assert_eq!(opened_with(&off), rust);
    // On: the plugin's.
    assert!(serve::serving(&on, agy::ID).is_some());
    let plugin = Some(ResumeCmd {
        cwd: PathBuf::from("/work/demo"),
        argv: vec!["agy".into(), format!("--conversation={ID}")],
    });
    assert_eq!(serve::resume(&on, &row()), plugin);
    assert_eq!(opened_with(&on), plugin);
    let (template, _) = serve::summary(&on, agy::ID).unwrap();
    assert!(template.starts_with("agy --mode plan"), "{template}");
    // A native link only for a row that opens natively, and agy has none.
    assert!(serve::native_link(&on, &row()).is_none());
    h.shutdown();
}

#[test]
fn a_plugin_call_that_fails_falls_back_to_the_rust_provider() {
    let _one = serial();
    let tmp = Tmp::new("serve-fallback");
    let on = config(&tmp, true);
    let lines = Arc::new(Mutex::new(Vec::<String>::new()));
    let keep = Arc::clone(&lines);
    // A host with no runtime: every call fails.
    let h = PluginHost::new(
        Err::<Runtime, _>("no deno here".into()),
        Arc::new(switchyard_core::platform::native()),
        Arc::new(move |l: &str| keep.lock().unwrap().push(l.to_owned())),
    );
    load(&on, &h);
    assert!(serve::serving(&on, agy::ID).is_some());
    assert_eq!(serve::resume(&on, &row()), row().resume);
    assert_eq!(opened_with(&on), row().resume);
    let lines = lines.lock().unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("agy: resume from the plugin failed, served by the Rust provider")),
        "{lines:?}"
    );
    // No session text in the log: the row's id and cwd never show.
    assert!(
        lines
            .iter()
            .all(|l| !l.contains(ID) && !l.contains("/work/demo"))
    );
}
