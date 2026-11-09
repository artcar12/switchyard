//! A plugin as a provider, against a real Deno and `plugins/test/sy_test`. These tests build the
//! provider straight from a host and entry: the provider registry is left alone (it is global;
//! the tests that load plugins into it are in `tests/plugins.rs`, their own process).

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::model::{Config, Paths};
use crate::platform::{ProcPath, ProcStart};
use crate::plugins::testkit::{Tmp, control, deno, entry, host};

fn config(projects: &std::path::Path) -> Config {
    let mut c = Config::defaults(&Paths {
        home: "/home/u".into(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    c.projects_root = projects.to_path_buf();
    c.work_repos = vec!["work-repo".into()];
    c
}

const ID: ProviderId = ProviderId::from_static("sy_test");

fn provider(data: &Tmp, cfg: &mut Config) -> (PluginProvider, Arc<Host>) {
    let (h, _) = host(data.path());
    let e = entry("sy_test", data.path());
    cfg.plugin_mut(ID).settings = e.settings.clone();
    h.register(e);
    let e = h.entry("sy_test").unwrap();
    let mut p = PluginProvider::new(ID, Arc::clone(&h), e, cfg);
    p.load_wait = crate::plugins::host::INIT_DEADLINE;
    (p, h)
}

fn proc(pid: u32, ppid: u32, args: &[&str], exe: &str) -> ProcInfo {
    ProcInfo {
        pid,
        ppid,
        start: Some(ProcStart {
            epoch_ms: Some(1_000 + i64::from(pid)),
            ticks: None,
        }),
        args: args.iter().map(|a| (*a).to_owned()).collect(),
        exe: Some(ProcPath {
            path: PathBuf::from(exe),
            deleted: false,
        }),
        cwd: Some(ProcPath {
            path: PathBuf::from(format!("/work/{pid}")),
            deleted: false,
        }),
    }
}

#[test]
fn index_rows_get_the_hosts_defaults_project_class_and_resume() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-index");
    let projects = data.path().join("projects");
    let cwd = projects.join("work-repo/.claude/worktrees/x");
    data.write(
        "sessions/a.json",
        &json!({"id": "a", "title": "one", "cwd": cwd.display().to_string(), "turns": 3})
            .to_string(),
    );
    data.write("sessions/b.json", r#"{"id": "-b", "title": "dash"}"#);
    let mut cfg = config(&projects);
    let (mut p, h) = provider(&data, &mut cfg);
    let d = p.index(Scan::Full).unwrap();
    assert!(d.full);
    let a = d.sessions.iter().find(|s| s.id == "a").unwrap();
    assert_eq!(a.provider, ID);
    assert_eq!(
        a.project.as_deref(),
        Some("work-repo"),
        "worktrees fold into the repo"
    );
    assert_eq!(a.project_source, ProjectSource::Cwd);
    assert_eq!(a.class, crate::model::Class::Work);
    assert_eq!(a.turns, 3);
    assert_eq!(a.open_via, OpenTarget::Terminal);
    let r = p.resume_cmd(a).unwrap();
    assert_eq!(r.argv, ["sy-test-agent", "--resume", "a"]);
    assert_eq!(r.cwd, cwd);
    let b = d.sessions.iter().find(|s| s.id == "-b").unwrap();
    assert_eq!(
        p.resume_cmd(b),
        None,
        "an id that looks like an option never resumes"
    );

    // A user-set program path is argv[0]; it is the only program a resume runs.
    cfg.provider_paths
        .insert(ID, PathBuf::from("/opt/agent/bin/sy-test-agent"));
    let mut p2 = PluginProvider::new(ID, Arc::clone(&h), h.entry("sy_test").unwrap(), &cfg);
    p2.index(Scan::Full).unwrap();
    assert_eq!(
        p2.resume_cmd(a).unwrap().argv[0],
        "/opt/agent/bin/sy-test-agent"
    );
    h.shutdown();
}

/// SY-44.9: a row's resume arguments are the ones the plugin gave with the row now indexed, and a
/// live session's only while it is live. A Claude row first indexed as a CLI session, then as a
/// desktop one once its record appears, no longer resumes; nor does a desktop row a CLI process
/// once ran, after that process ends.
#[test]
fn a_row_resumes_only_as_its_current_row_or_live_session_says() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-resume");
    let row = |kind: &str| json!({"id": "a", "kind": kind, "cwd": "/work/a"}).to_string();
    data.write("sessions/a.json", &row("cli"));
    let mut cfg = config(&data.path().join("projects"));
    let (mut p, h) = provider(&data, &mut cfg);
    let a = p.index(Scan::Full).unwrap().sessions.remove(0);
    assert_eq!(
        p.resume_cmd(&a).unwrap().argv,
        ["sy-test-agent", "--resume", "a"]
    );
    assert_eq!(p.index_resume_cmd(&a), p.resume_cmd(&a));

    // The row again, now a desktop one, in an incremental pass: no resume.
    data.write("sessions/a.json", &row("code"));
    control(data.path(), json!({"only": ["a"]}));
    let d = p.index(Scan::Changed).unwrap();
    assert!(!d.full);
    let a = d.sessions.into_iter().next().unwrap();
    assert_eq!(a.kind, crate::model::SessionKind::Code);
    assert_eq!(p.resume_cmd(&a), None, "the CLI row's resume outlived it");
    assert_eq!(p.index_resume_cmd(&a), None);

    // A CLI process on it: the live session resumes while it's live; the indexed row doesn't.
    data.write(
        "live.json",
        r#"[{"id": "a", "status": "busy", "overlay": false, "kind": "cli"}]"#,
    );
    let live = p.live(&crate::platform::native(), &[]).unwrap();
    assert_eq!(
        p.resume_cmd(&live[0].session).unwrap().argv,
        ["sy-test-agent", "--resume", "a"]
    );
    assert_eq!(p.index_resume_cmd(&a), None);
    // A quiet pass doesn't change that; the process ending does.
    control(data.path(), json!({"only": []}));
    p.index(Scan::Changed).unwrap();
    assert!(p.resume_cmd(&live[0].session).is_some());
    data.write("live.json", "[]");
    assert!(p.live(&crate::platform::native(), &[]).unwrap().is_empty());
    assert_eq!(p.resume_cmd(&a), None, "a live resume outlived the process");
    h.shutdown();
}

#[test]
fn overlay_true_lays_live_over_the_row_and_false_replaces_it() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-overlay");
    data.write(
        "sessions/a.json",
        r#"{"id": "a", "title": "indexed", "archived": true, "summary": "record summary", "turns": 4, "last_prompt_at": 77}"#,
    );
    data.write(
        "sessions/b.json",
        r#"{"id": "b", "title": "indexed b", "archived": true, "summary": "record b", "turns": 9}"#,
    );
    data.write(
        "live.json",
        r#"[{"id": "a", "status": "busy", "waiting_for": "x"},
            {"id": "b", "status": "idle", "overlay": false, "title": "live b"}]"#,
    );
    let mut cfg = config(&data.path().join("projects"));
    let (mut p, h) = provider(&data, &mut cfg);
    p.index(Scan::Full).unwrap();
    let live = p.live(&crate::platform::native(), &[]).unwrap();
    let a = live.iter().find(|l| l.session.id == "a").unwrap();
    assert_eq!(a.status, LiveStatus::Busy);
    assert_eq!(a.session.title.as_deref(), Some("indexed"));
    assert!(a.session.archived);
    assert_eq!(a.session.summary.as_deref(), Some("record summary"));
    assert_eq!(a.session.turns, 4);
    assert_eq!(
        a.session.last_prompt_at,
        Some(77),
        "a plugin row sets what clears a hold"
    );
    assert_eq!(a.session.waiting_for.as_deref(), Some("x"));
    assert!(p.live_keeps_record(&a.session));

    let b = live.iter().find(|l| l.session.id == "b").unwrap();
    assert_eq!(b.session.title.as_deref(), Some("live b"));
    assert!(!b.session.archived, "record-only fields are cleared");
    assert_eq!(b.session.summary, None);
    assert_eq!(b.session.turns, 9, "the rest of the indexed row stays");
    assert!(
        !p.live_keeps_record(&b.session),
        "no record for a replaced row"
    );
    h.shutdown();
}

#[test]
fn live_gets_only_matched_processes_and_their_ancestors() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-procs");
    let mut cfg = config(&data.path().join("projects"));
    let (p, h) = provider(&data, &mut cfg);
    let table = vec![
        proc(1, 0, &["/sbin/launchd"], "/sbin/launchd"),
        proc(10, 1, &["/bin/zsh", "-l"], "/bin/zsh"),
        // The agent, named by argv[0].
        proc(
            20,
            10,
            &["sy-test-agent", "--secret-flag"],
            "/usr/local/bin/sy-test-agent",
        ),
        // A node script that retitled itself to the agent's name.
        proc(30, 10, &["sy-test-agent", "chat"], "/usr/local/bin/node"),
        // Another node script: not this plugin's.
        proc(
            40,
            10,
            &["node", "/home/u/other.js", "--token", "synthetic"],
            "/usr/local/bin/node",
        ),
        proc(50, 1, &["unrelated", "--private"], "/usr/bin/unrelated"),
    ];
    let view = process_view(&p.entry, &crate::platform::native(), &table, &[]);
    let pids: Vec<u64> = view.iter().map(|v| v["pid"].as_u64().unwrap()).collect();
    assert_eq!(pids, [20, 30, 10, 1], "{view:?}");
    let text = serde_json::to_string(&view).unwrap();
    for leaked in [
        "other.js",
        "synthetic",
        "--private",
        "-l",
        "/work/10",
        "/work/40",
    ] {
        assert!(
            !text.contains(leaked),
            "{leaked} reached the plugin: {text}"
        );
    }
    let shell = view.iter().find(|v| v["pid"] == 10).unwrap();
    assert_eq!(shell["matched"], false);
    assert_eq!(shell.get("argv"), None);
    assert_eq!(shell.get("cwd"), None);
    assert_eq!(view[0]["argv"], json!(["sy-test-agent", "--secret-flag"]));
    assert_eq!(view[0]["cwd"], "/work/20");
    h.shutdown();
}

#[test]
fn a_failing_plugin_is_a_provider_error_and_its_cursor_comes_back() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-fail");
    let mut cfg = config(&data.path().join("projects"));
    let (mut p, h) = provider(&data, &mut cfg);
    p.index(Scan::Full).unwrap();
    assert_eq!(p.cursor, Some(json!(1)));
    control(data.path(), json!({"mode": "error"}));
    assert!(p.index(Scan::Changed).is_err());
    assert_eq!(p.cursor, Some(json!(1)), "a failed scan keeps the cursor");
    assert!(p.live(&crate::platform::native(), &[]).is_err());
    control(data.path(), json!({"mode": "ok"}));
    p.index(Scan::Changed).unwrap();
    assert_eq!(p.cursor, Some(json!(2)));
    h.shutdown();
}

#[test]
fn prose_comes_from_the_plugin() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-prose");
    data.write(
        "prose/a.jsonl",
        "{\"role\":\"user\",\"text\":\"q\",\"at\":5}\n{\"role\":\"assistant\",\"text\":\"r\"}\n",
    );
    let mut cfg = config(&data.path().join("projects"));
    let (p, h) = provider(&data, &mut cfg);
    let e = p.prose("a").unwrap();
    assert_eq!(e.len(), 2);
    assert_eq!(e[0].role, ProseRole::User);
    assert_eq!(e[0].at, Some(5));
    h.shutdown();
}

#[test]
fn live_never_waits_out_a_load_and_a_bad_row_is_skipped() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-loadwait");
    data.write(
        "live.json",
        r#"[{"id": "a", "status": "idle"}, {"id": "b", "status": "sideways"}, {"title": "no id", "status": "idle"}]"#,
    );
    let mut cfg = config(&data.path().join("projects"));
    let (mut p, h) = provider(&data, &mut cfg);
    p.load_wait = std::time::Duration::from_millis(1);
    let t = std::time::Instant::now();
    let e = p.live(&crate::platform::native(), &[]).unwrap_err();
    assert!(e.to_string().contains("still loading"), "{e}");
    assert!(
        t.elapsed() < std::time::Duration::from_millis(500),
        "{:?}",
        t.elapsed()
    );
    // The load goes on without the caller; a later tick finds it done.
    let until = std::time::Instant::now() + crate::plugins::host::INIT_DEADLINE;
    let live = loop {
        match p.live(&crate::platform::native(), &[]) {
            Ok(l) => break l,
            Err(_) if std::time::Instant::now() < until => {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            Err(e) => panic!("{e}"),
        }
    };
    let ids: Vec<&str> = live.iter().map(|l| l.session.id.as_str()).collect();
    assert_eq!(ids, ["a"]);
    assert_eq!(p.index_faults().len(), 2, "{:?}", p.index_faults());
    h.shutdown();
}

#[test]
fn the_same_owner_question_without_a_pid_is_asked_once() {
    if deno().is_none() {
        return;
    }
    let data = Tmp::new("prov-owner");
    data.write(
        "sessions/a.json",
        r#"{"id": "a", "title": "one", "owner": {"data_dir": "/d/one"}}"#,
    );
    let mut cfg = config(&data.path().join("projects"));
    let (mut p, h) = provider(&data, &mut cfg);
    let d = p.index(Scan::Full).unwrap();
    let a = d.sessions.iter().find(|s| s.id == "a").unwrap().clone();
    // sy_test answers with its count of `owner` calls as the pid.
    let pid = |o: Vec<Option<Owner>>| o[0].as_ref().and_then(|o| o.pid);
    let table = vec![proc(
        20,
        1,
        &["sy-test-agent"],
        "/usr/local/bin/sy-test-agent",
    )];
    assert_eq!(pid(p.owners(&[&a], &table)), Some(1));
    assert_eq!(pid(p.owners(&[&a], &table)), Some(1), "asked again");
    assert_eq!(
        p.owners(&[&a], &table)[0].as_ref().unwrap().data_dir,
        Some(PathBuf::from("/d/one"))
    );
    // A process the view doesn't hold (not matched, no matched child) changes nothing.
    let mut busier = table.clone();
    busier.push(proc(50, 1, &["unrelated"], "/usr/bin/unrelated"));
    assert_eq!(pid(p.owners(&[&a], &busier)), Some(1));
    // Another view is another question.
    let other = vec![proc(
        21,
        1,
        &["sy-test-agent"],
        "/usr/local/bin/sy-test-agent",
    )];
    assert_eq!(pid(p.owners(&[&a], &other)), Some(2));
    assert_eq!(
        pid(p.owners(&[&a], &table)),
        Some(1),
        "an earlier one is kept"
    );
    // A session with a pid is asked each time: its chain is read from the process table.
    let mut live = a.clone();
    live.pid = Some(20);
    assert_eq!(pid(p.owners(&[&live], &table)), Some(3));
    assert_eq!(pid(p.owners(&[&live], &table)), Some(4));
    h.shutdown();
}
