//! Golden answers per `/api` route (spec §5 phase 6): each request runs against a hand-built
//! snapshot and an in-memory store, and its status and body must match
//! `tests/fixtures/api/golden/<case>.json`. Every name and text in the snapshot is invented; the
//! drawer's prose comes from `tests/fixtures/api/transcript.jsonl`, also invented.
//!
//! After a deliberate change to an answer, rewrite the files and review the diff:
//!
//! ```text
//! SWITCHYARD_BLESS=1 cargo test -p switchyard-core --test api_golden
//! ```
//!
//! Search and facets have their own tickets and goldens.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Value, json};
use switchyard_core::api::{Ctx, api};
use switchyard_core::engine::{Row, Snapshot};
use switchyard_core::model::{
    Class, LiveStatus, MetaKind, Outcome, PanelFont, Pr, ProjectSource, Session, SessionKind,
    Settings, Skin, TileSize,
};
use switchyard_core::providers::ProseSource;
use switchyard_core::store::Store;

const MIN: i64 = 60_000;
/// "Now" for the sessions' times: 2026-03-01 10:00 UTC.
const T0: i64 = 1_772_359_200_000;
/// What every stored meta entry says it was changed at.
const UPDATED: i64 = T0 - 5 * MIN;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/api")
}

fn session(id: &str, project: Option<&str>, last_min_ago: i64) -> Session {
    Session {
        id: id.into(),
        provider: switchyard_core::providers::claude_code::ID,
        machine: "devbox".into(),
        account: "personal".into(),
        instance: None,
        account_id: None,
        kind: SessionKind::Cli,
        open_via: switchyard_core::model::OpenTarget::Terminal,
        archivable: false,
        dormant_eligible: false,
        instance_tag: None,
        account_tag: None,
        class: Class::Personal,
        tooling: false,
        project: project.map(str::to_owned),
        project_source: ProjectSource::Cwd,
        cwd: project.map(|p| format!("/home/dev/Projects/{p}")),
        branch: Some("main".into()),
        title: None,
        summary: None,
        needs_user: None,
        needs_action_text: None,
        first_prompt: None,
        last_prompt: None,
        last_reply: None,
        created: Some(T0 - (last_min_ago + 30) * MIN),
        last: Some(T0 - last_min_ago * MIN),
        last_message: Some(T0 - last_min_ago * MIN),
        last_prompt_at: None,
        turns: 4,
        archived: false,
        dormant: false,
        outcome: Outcome::Ok,
        error_kind: None,
        api_status: None,
        resets_at: None,
        prs: vec![],
        pr_finished: None,
        parent_id: None,
        host_session_id: None,
        entrypoint: Some("cli".into()),
        pid: None,
        started: None,
        status_since: None,
        waiting_for: None,
    }
}

fn row(s: Session, status: Option<LiveStatus>) -> Row {
    Row {
        session: s,
        status,
        owner: None,
        record: None,
        resume: None,
        prose: None,
    }
}

fn pr(number: u32, state: &str) -> Pr {
    Pr {
        number: Some(number),
        url: Some(format!(
            "https://example.invalid/garden-planner/pull/{number}"
        )),
        repo: Some("dev/garden-planner".into()),
        state: Some(state.into()),
        branch: Some(format!("feature-{number}")),
    }
}

fn running(mut s: Session, status: LiveStatus, since_min_ago: i64) -> Session {
    s.pid = Some(40_000);
    s.started = Some(T0 - (since_min_ago + 20) * MIN);
    s.status_since = Some(T0 - since_min_ago * MIN);
    if status == LiveStatus::Waiting {
        s.waiting_for = Some("permission".into());
    }
    s
}

/// Three projects (two personal, one work), a session with no project, live sessions waiting,
/// busy and in error, and one live session with no index row yet.
fn snapshot(now: i64) -> Snapshot {
    let mut wait = running(
        session("s-wait", Some("garden-planner"), 1),
        LiveStatus::Waiting,
        3,
    );
    wait.title = Some("Add frost dates to the planting calendar".into());
    wait.kind = SessionKind::Code;
    wait.open_via = switchyard_core::model::OpenTarget::Native;
    wait.archivable = true;
    wait.dormant_eligible = true;
    wait.account = "main".into();
    wait.first_prompt = Some("Add frost dates to the planting calendar.".into());
    wait.last_prompt = Some("Yes, and keep the old dates as a fallback.".into());
    wait.prs = vec![pr(12, "open")];
    let mut wait_row = row(wait, Some(LiveStatus::Waiting));
    wait_row.prose = Some(ProseSource {
        provider: switchyard_core::providers::claude_code::ID,
        path: fixtures().join("transcript.jsonl"),
        id: "s-wait".into(),
        search: false,
    });

    let mut tidy = session("s-tidy", Some("garden-planner"), 90);
    tidy.title = Some("Tidy the README".into());
    tidy.summary = Some("Rewrote the setup section.".into());
    tidy.prs = vec![pr(12, "open"), pr(9, "merged")];
    tidy.provider = switchyard_core::providers::opencode::ID;
    tidy.entrypoint = None;
    let mut seeds = session("s-seeds", Some("garden-planner"), 2 * 1440);
    seeds.title = Some("Seed list import".into());
    // #9 again, recorded without its url: one PR.
    seeds.prs = vec![Pr {
        url: None,
        ..pr(9, "merged")
    }];
    seeds.archived = true;
    seeds.outcome = Outcome::Interrupted;

    let mut err = running(
        session("s-err", Some("trail-maps"), 5),
        LiveStatus::Error,
        18,
    );
    err.title = Some("Import the county trail dataset".into());
    err.class = Class::Work;
    err.account = "main".into();
    err.outcome = Outcome::Error;
    err.error_kind = Some("rate_limit".into());
    err.api_status = Some(429);
    err.resets_at = Some(T0 + 42 * MIN);
    let mut tiles = running(
        session("s-tiles", Some("trail-maps"), 0),
        LiveStatus::Busy,
        7,
    );
    tiles.title = Some("Render elevation tiles".into());
    tiles.class = Class::Work;
    tiles.branch = Some("tiles".into());

    let mut loose = session("s-loose", None, 300);
    loose.title = Some("Scratch questions".into());

    // Live, no transcript yet: no index row.
    let mut fresh = running(session("s-fresh", Some("bike-log"), 0), LiveStatus::Idle, 1);
    fresh.created = None;
    fresh.last = None;
    fresh.last_message = None;
    fresh.turns = 0;
    fresh.branch = None;

    // A session whose transcript is gone: no turns.
    let mut gone = row(session("s-gone", Some("bike-log"), 600), None);
    gone.prose = Some(ProseSource {
        provider: switchyard_core::providers::claude_code::ID,
        path: fixtures().join("no-such-transcript.jsonl"),
        id: "s-gone".into(),
        search: false,
    });
    // A session whose turns can't be read: its "transcript" is a directory.
    let mut loose = row(loose, None);
    loose.prose = Some(ProseSource {
        provider: switchyard_core::providers::claude_code::ID,
        path: fixtures(),
        id: "s-loose".into(),
        search: false,
    });

    let live_rows = vec![
        wait_row.clone(),
        row(err.clone(), Some(LiveStatus::Error)),
        row(tiles.clone(), Some(LiveStatus::Busy)),
        row(fresh, Some(LiveStatus::Idle)),
    ];
    // Newest `last` first, live rows in place of their index rows.
    let sessions = vec![
        row(tiles, Some(LiveStatus::Busy)),
        wait_row,
        row(err, Some(LiveStatus::Error)),
        row(tidy, None),
        loose,
        gone,
        row(seeds, None),
    ];
    Snapshot {
        at: now,
        live: live_rows,
        sessions: Arc::new(sessions.into_iter().map(Arc::new).collect()),
    }
}

fn store() -> Store {
    let store = Store::open_in_memory().unwrap();
    // Not the default: `animations` defaults by OS, and the answer must be the same on both.
    let settings = Settings {
        skin: Skin::Starship,
        overlay: false,
        animations: true,
        tile_size: TileSize::Large,
        text_size: 115,
        font: PanelFont::Serif,
        autostart: false,
        stale_after_s: 120,
        hide_idle_after_s: 3600,
    };
    store.put_settings(&settings).unwrap();
    let pin = |m: &mut switchyard_core::model::UserMeta| m.pinned = true;
    store
        .update_meta(MetaKind::Project, "garden-planner", UPDATED, pin)
        .unwrap();
    store
        .update_meta(MetaKind::Project, "trail-maps", UPDATED, |m| {
            m.done = true;
            m.tags = vec!["maps".into()];
            m.note = "Waiting on the county's data licence.".into();
        })
        .unwrap();
    store
        .update_meta(MetaKind::Session, "s-tidy", UPDATED, |m| {
            m.pinned = true;
            m.tags = vec!["docs".into()];
        })
        .unwrap();
    store
}

/// Times that depend on the clock, set to 0.
fn normalise(case: &str, mut body: Value) -> Value {
    if let Some(now) = body.get_mut("now") {
        *now = json!(0);
    }
    if case == "meta" {
        body["meta"]["updated"] = json!(0);
    }
    if case == "meta_hold" {
        body["meta"]["updated"] = json!(0);
        body["meta"]["held_at"] = json!(0);
    }
    body
}

fn check(case: &str, method: &str, path: &str, body: Option<Value>) {
    check_in(case, method, path, body, 0, store());
}

/// `check` against a snapshot whose last live read was `age` ms ago.
fn check_aged(case: &str, method: &str, path: &str, body: Option<Value>, age: i64) {
    check_in(case, method, path, body, age, store());
}

/// `check_aged` over `store`.
fn check_in(case: &str, method: &str, path: &str, body: Option<Value>, age: i64, store: Store) {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let snap = snapshot(now - age);
    let ctx = Ctx::new(&snap).with_store(Some(&store));
    let res = api(&ctx, method, path, body.as_ref());
    let got = json!({
        "request": format!("{method} {path}"),
        "status": res.status,
        "body": normalise(case, res.body),
    });
    let file = fixtures().join("golden").join(format!("{case}.json"));
    if std::env::var_os("SWITCHYARD_BLESS").is_some() {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        let text = serde_json::to_string_pretty(&got).unwrap() + "\n";
        std::fs::write(&file, text).unwrap();
        return;
    }
    let want: Value = match std::fs::read_to_string(&file) {
        Ok(t) => serde_json::from_str(&t).unwrap(),
        Err(e) => panic!(
            "{}: {e}; write it with SWITCHYARD_BLESS=1 and review it",
            file.display()
        ),
    };
    assert!(
        got == want,
        "{case}: the answer differs from {}:\n{}",
        file.display(),
        serde_json::to_string_pretty(&got).unwrap()
    );
}

#[test]
fn live() {
    check("live", "GET", "/api/live", None);
}

#[test]
fn projects() {
    check("projects", "GET", "/api/projects", None);
    check("projects_work", "GET", "/api/projects?class=work", None);
    check(
        "projects_bad_class",
        "GET",
        "/api/projects?class=other",
        None,
    );
    // The live rows stale (no live read for ten minutes): no live counts.
    check_aged("projects_stale", "GET", "/api/projects", None, 10 * MIN);
}

#[test]
fn project_detail() {
    check("project", "GET", "/api/projects/garden-planner", None);
    check("project_live_only", "GET", "/api/projects/bike-log", None);
    check("project_unknown", "GET", "/api/projects/no%20such", None);
}

/// garden-planner (personal by its sessions) flipped to work in the store, the engine not yet
/// ticked: the answers show the flip and the class with it applied.
#[test]
fn a_flipped_project() {
    let flipped = || {
        let store = store();
        store
            .set_class_override("garden-planner", Some(Class::Work), UPDATED)
            .unwrap();
        store
    };
    let get = |case: &str, path: &str| check_in(case, "GET", path, None, 0, flipped());
    get("projects_flipped", "/api/projects?class=work");
    get("project_flipped", "/api/projects/garden-planner");
    get("session_flipped", "/api/sessions/s-tidy");
}

#[test]
fn sessions() {
    check(
        "sessions",
        "GET",
        "/api/sessions?project=garden-planner&limit=2",
        None,
    );
}

#[test]
fn session_detail() {
    check("session", "GET", "/api/sessions/s-wait", None);
    check("session_no_prose", "GET", "/api/sessions/s-tidy", None);
    check(
        "session_missing_transcript",
        "GET",
        "/api/sessions/s-gone",
        None,
    );
    check("session_unreadable", "GET", "/api/sessions/s-loose", None);
    check("session_unknown", "GET", "/api/sessions/s-nope", None);
    check(
        "session_provider",
        "GET",
        "/api/sessions/s-wait?provider=claude_code",
        None,
    );
    check(
        "session_other_provider",
        "GET",
        "/api/sessions/s-wait?provider=agy",
        None,
    );
    check(
        "session_without_prose",
        "GET",
        "/api/sessions/s-wait?provider=claude_code&prose=0",
        None,
    );
    check(
        "session_bad_provider",
        "GET",
        "/api/sessions/s-wait?provider=Not-An-Id",
        None,
    );
}

#[test]
fn settings() {
    check("settings", "GET", "/api/settings", None);
    let mut put = serde_json::to_value(Settings::default()).unwrap();
    put["animations"] = json!(false);
    put["skin"] = json!("dj_deck");
    put["stale_after_s"] = json!(300);
    check("settings_put", "PUT", "/api/settings", Some(put.clone()));
    put["hide_idle_after_s"] = json!(1);
    check("settings_put_invalid", "PUT", "/api/settings", Some(put));
}

#[test]
fn meta() {
    let body = json!({ "kind": "session", "ref": "s-tidy", "done": true });
    check("meta", "POST", "/api/meta", Some(body));
    let hold = json!({ "kind": "session", "ref": "s-tidy", "held": true, "hold_note": "the county's reply" });
    check("meta_hold", "POST", "/api/meta", Some(hold));
}

#[test]
fn actions_without_the_app() {
    check(
        "summary",
        "POST",
        "/api/projects/garden-planner/summary",
        None,
    );
    check("open", "POST", "/api/sessions/s-wait/open", None);
    let archive = json!({ "archived": true });
    check(
        "archive_not_desktop",
        "POST",
        "/api/sessions/s-tidy/archive",
        Some(archive),
    );
    check("config_open", "POST", "/api/config/open", None);
}
