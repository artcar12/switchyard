//! Summary runs end to end (spec §5 phase 7): `PUT|POST /api/projects/{key}/summary` through the
//! api with a real store and a `Summaries` that runs fake provider programs, `/bin/sh` scripts
//! written to a temp dir. No real claude, opencode or agy is ever run.
//!
//! Per provider, `tests/fixtures/summaries/<provider>/` holds the reply the fake prints
//! (`reply.txt`, invented, in the shape that provider's CLI answers in), the prompt the run must
//! send on stdin (`prompt.txt`) and the summary it must store (`topic.json`, `updated` zeroed).
//! The sessions are invented too; the Claude ones' turns come from `transcript.jsonl`. After a
//! deliberate change to the prompt or the reply reading, rewrite the files and review the diff:
//!
//! ```text
//! SWITCHYARD_BLESS=1 cargo test -p switchyard-core --test summaries
//! ```

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use switchyard_core::api::{ApiResponse, Ctx, Host, api};
use switchyard_core::engine::{Row, Snapshot};
use switchyard_core::model::{
    Class, Config, Outcome, Paths, Pr, ProjectSource, ProviderId, Session, SessionKind, Topic,
};
use switchyard_core::open::SystemSpawner;
use switchyard_core::platform::{Platform as _, native};
use switchyard_core::providers::agy::Agy;
use switchyard_core::providers::claude_code::ClaudeCode;
use switchyard_core::providers::{ProseSource, Scan, SessionProvider};
use switchyard_core::store::Store;
use switchyard_core::summaries::{
    RUNS_DIR, Runner, Summaries, Template, agent_program, example_template,
};

const MIN: i64 = 60_000;
/// How long a run's program may take (`Runner::wait`). Starting a program on the Mac sometimes
/// stalls 3-5 s, in episodes of ~30 s (SY-36), and the fakes start several (`sh`, `mkdir`, `cat`,
/// `sleep`), so this is far longer than they take even then. Shorter than `DEADLINE`: a run whose
/// program hangs is stopped by its own limit, and the test reports that, before the test gives up.
const RUN_WAIT: Duration = Duration::from_secs(50);
/// How long the tests wait for anything a run does (a file the fake writes, the run's end)
/// before failing with what they were waiting for.
const DEADLINE: Duration = Duration::from_secs(60);
/// "Now" for the sessions' times: 2026-03-01 10:00 UTC.
const T0: i64 = 1_772_359_200_000;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/summaries")
}

/// A temp dir (canonical), removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "switchyard-summaries-{}-{}-{tag}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Home(fs::canonicalize(&dir).unwrap())
    }

    fn summary_dir(&self) -> PathBuf {
        self.0.join("summaries")
    }

    fn runs_dir(&self) -> PathBuf {
        self.summary_dir().join(RUNS_DIR)
    }

    fn capture(&self, name: &str) -> PathBuf {
        self.0.join("capture").join(name)
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// How a fake provider behaves.
#[derive(Default)]
struct Fake {
    /// Its reply (stdout).
    reply: PathBuf,
    exit: i32,
    /// Wait for `capture/<name>/go` to exist before answering (giving up after 1200 sleeps, at
    /// least `DEADLINE`, so a fake left by a failed test ends by itself; a run's own limit,
    /// `RUN_WAIT`, stops it before then).
    gate: bool,
    /// Shell lines run before answering.
    extra: String,
}

/// Write the fake program `<home>/bin/<name>`: it records its argv, its physical cwd and its
/// stdin under `capture/<name>/`, then answers.
fn fake(home: &Home, name: &str, f: Fake) -> PathBuf {
    let bin = home.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let cap = home.capture(name);
    let gate = if f.gate {
        "n=0; while [ ! -e \"$cap/go\" ] && [ $n -lt 1200 ]; do sleep 0.05; n=$((n+1)); done\n"
    } else {
        ""
    };
    let script = format!(
        "#!/bin/sh\n\
         cap='{cap}'\n\
         mkdir -p \"$cap\"\n\
         printf '%s\\n' \"$@\" > \"$cap/argv\"\n\
         pwd -P > \"$cap/cwd\"\n\
         printf '%s' \"$PATH\" > \"$cap/path\"\n\
         cat > \"$cap/stdin\"\n\
         {extra}\n\
         {gate}\
         cat '{reply}'\n\
         exit {exit}\n",
        cap = cap.display(),
        extra = f.extra,
        reply = f.reply.display(),
        exit = f.exit,
    );
    let path = bin.join(name);
    fs::write(&path, script).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}

fn session(id: &str, provider: ProviderId, project: &str, last_min_ago: i64) -> Session {
    Session {
        id: id.into(),
        provider,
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
        project: Some(project.into()),
        project_source: ProjectSource::Cwd,
        cwd: Some(format!("/home/dev/Projects/{project}")),
        branch: Some("main".into()),
        title: None,
        summary: None,
        needs_user: None,
        needs_action_text: None,
        first_prompt: None,
        last_prompt: None,
        last_reply: None,
        created: Some(T0 - (last_min_ago + 90) * MIN),
        last: Some(T0 - last_min_ago * MIN),
        last_message: None,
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

/// The invented project `lighthouse` (three sessions of `provider`) and `shed`.
fn snapshot(provider: ProviderId) -> Snapshot {
    let row = |s: Session| {
        let prose = (s.provider == switchyard_core::providers::claude_code::ID
            && s.id == "s-beacon")
            .then(|| ProseSource {
                provider: switchyard_core::providers::claude_code::ID,
                path: fixtures().join("transcript.jsonl"),
                id: s.id.clone(),
                search: false,
            });
        Arc::new(Row {
            session: s,
            status: None,
            owner: None,
            record: None,
            resume: None,
            prose,
        })
    };
    let mut beacon = session("s-beacon", provider, "lighthouse", 20);
    beacon.title = Some("Fix the beacon timer drift".into());
    beacon.branch = Some("timer-drift".into());
    beacon.first_prompt = Some("The beacon timer drifts by a second each night.".into());
    beacon.last_prompt = Some("Fix it and add a test that runs a simulated week.".into());
    beacon.last_reply = Some("Done: ticks are planned from the first start.".into());
    let mut log = session("s-log", provider, "lighthouse", 120);
    log.title = Some("Export the keeper's log".into());
    log.branch = Some("log-export".into());
    log.outcome = Outcome::Interrupted;
    log.prs = vec![Pr {
        number: Some(7),
        url: None,
        repo: Some("harbour/lighthouse".into()),
        state: Some("open".into()),
        branch: Some("log-export".into()),
    }];
    let mut map = session("s-map", provider, "lighthouse", 24 * 60);
    map.title = Some("Map the reef\nlights".into());
    let shed = session("s-shed", provider, "shed", 30);
    Snapshot {
        at: T0,
        live: vec![],
        sessions: Arc::new(vec![row(beacon), row(log), row(map), row(shed)]),
    }
}

/// A store, a `Summaries` running the fakes in `<home>/bin`, and the snapshot to answer from.
struct App {
    home: Home,
    store: Arc<Store>,
    summaries: Summaries,
    done: Mutex<Receiver<String>>,
    snapshot: Snapshot,
}

struct AppHost<'a>(&'a Summaries);

impl Host for AppHost<'_> {
    fn summaries(&self) -> Option<&Summaries> {
        Some(self.0)
    }
}

fn paths(home: &Path) -> Paths {
    Paths {
        home: home.to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    }
}

/// The config every run reads: the defaults (every provider's built-in template) with the
/// summary dir under the home, and `edit` on top.
fn config_of(home: &Path, edit: &dyn Fn(&mut Config)) -> Config {
    let mut cfg = Config::defaults(&paths(home));
    cfg.summary_dir = home.join("summaries");
    cfg.claude_dir = home.join(".claude");
    cfg.projects_root = home.join("Projects");
    cfg.claude_data_root = home.join("Library/Application Support");
    edit(&mut cfg);
    cfg
}

/// Summaries by `provider` only: its example template (Claude Code's is its default; opencode
/// and agy are off unless the file sets one), every other provider off.
fn only(c: &mut Config, provider: ProviderId) {
    for p in switchyard_core::providers::FIRST_PARTY {
        let t = if p == provider {
            example_template(p)
        } else {
            ""
        };
        c.summary_templates.insert(p, t.to_owned());
    }
}

/// An app whose runs use `provider` (`only`), with `edit` on top of its config.
fn app(
    provider: ProviderId,
    wait: Duration,
    edit: impl Fn(&mut Config) + Send + Sync + 'static,
) -> App {
    let home = Home::new(provider.as_str());
    let store = Arc::new(Store::open_in_memory().unwrap());
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let h = home.0.clone();
    let bin = home.0.join("bin");
    let saving = Arc::clone(&store);
    let summaries = Summaries::new(Runner {
        spawner: Box::new(SystemSpawner),
        config: Box::new(move || {
            Ok(config_of(&h, &|c| {
                only(c, provider);
                edit(c)
            }))
        }),
        // As Open finds an agent: here, only in the home's bin dir.
        resolve: Box::new(move |_, word| {
            let p = bin.join(word);
            if p.is_file() {
                Ok(p)
            } else {
                Err(format!("{word} wasn't found"))
            }
        }),
        save: Box::new(move |key, topic| saving.put_topic(key, topic).map_err(|e| e.kind())),
        done: Box::new(move |key| {
            let _ = tx.lock().unwrap().send(key.to_owned());
        }),
        log: Box::new(|_| {}),
        wait,
    });
    App {
        home,
        store,
        summaries,
        done: Mutex::new(rx),
        snapshot: snapshot(provider),
    }
}

impl App {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> ApiResponse {
        let host = AppHost(&self.summaries);
        let ctx = Ctx::new(&self.snapshot)
            .with_store(Some(&self.store))
            .with_host(&host);
        api(&ctx, method, path, body.as_ref())
    }

    fn enable(&self, key: &str) {
        let r = self.call(
            "PUT",
            &format!("/api/projects/{key}/summary"),
            Some(json!({ "enabled": true })),
        );
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["enabled"], true);
    }

    fn rerun(&self, key: &str) -> ApiResponse {
        self.call("POST", &format!("/api/projects/{key}/summary"), None)
    }

    /// The next run's end, waiting up to `DEADLINE`.
    fn wait(&self) -> String {
        let ended = self.done.lock().unwrap().recv_timeout(DEADLINE);
        ended.unwrap_or_else(|e| {
            panic!(
                "no summary run ended (its done callback) within {} s: {e}",
                DEADLINE.as_secs()
            )
        })
    }

    /// Wait up to `DEADLINE` for `file`, which the fake writes while `key`'s run is going, and
    /// fail naming `what` it is and how the run stands.
    fn wait_for_file(&self, key: &str, file: &Path, what: &str) {
        let deadline = Instant::now() + DEADLINE;
        while !file.exists() {
            if Instant::now() >= deadline {
                panic!(
                    "the fake never wrote {what} ({}) within {} s; {key}'s summary: {}",
                    file.display(),
                    DEADLINE.as_secs(),
                    self.project(key)["summary"]
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn project(&self, key: &str) -> Value {
        let r = self.call("GET", &format!("/api/projects/{key}"), None);
        assert_eq!(r.status, 200, "{}", r.body);
        r.body
    }
}

fn code(r: &ApiResponse) -> (u16, &str) {
    (r.status, r.body["code"].as_str().unwrap_or(""))
}

/// `actual` matches the fixture `file` (or, blessing, becomes it).
fn golden(file: &Path, actual: &str) {
    if std::env::var_os("SWITCHYARD_BLESS").is_some() {
        fs::write(file, actual).unwrap();
        return;
    }
    let want = fs::read_to_string(file)
        .unwrap_or_else(|e| panic!("{}: {e} (bless to write it)", file.display()));
    assert!(
        want == actual,
        "{} differs:\n--- want\n{want}\n--- got\n{actual}",
        file.display()
    );
}

fn program(p: ProviderId) -> &'static str {
    agent_program(p)
}

#[test]
fn each_providers_run_sends_the_fixture_prompt_and_stores_the_fixture_reply() {
    for provider in switchyard_core::providers::FIRST_PARTY {
        let dir = fixtures().join(provider.as_str());
        let a = app(provider, RUN_WAIT, |_| {});
        let name = program(provider);
        fake(
            &a.home,
            name,
            Fake {
                reply: dir.join("reply.txt"),
                gate: true,
                ..Fake::default()
            },
        );
        // Off until turned on.
        let p = a.project("lighthouse");
        assert_eq!(p["summary"]["enabled"], false);
        assert_eq!(p["project"]["topic"], Value::Null);
        assert_eq!(code(&a.rerun("lighthouse")), (409, "not_enabled"));
        a.enable("lighthouse");

        // Started: answered at once, running, and a second click starts nothing.
        let r = a.rerun("lighthouse");
        assert_eq!(r.status, 200, "{}", r.body);
        assert_eq!(r.body["running"], true);
        assert!(r.body["started"].as_i64().is_some());
        assert_eq!(code(&a.rerun("lighthouse")), (409, "already_running"));
        assert_eq!(a.project("lighthouse")["summary"]["running"], true);
        // Let the fake answer once it has its stdin.
        let cap = a.home.capture(name);
        a.wait_for_file("lighthouse", &cap.join("stdin"), "its stdin");
        fs::write(cap.join("go"), "").unwrap();
        assert_eq!(a.wait(), "lighthouse");

        // What it was given: the template's arguments, a private dir under summary_dir (gone
        // now), the prompt on stdin.
        let argv = fs::read_to_string(cap.join("argv")).unwrap();
        // One line per argument (`--tools ""` gives an empty one).
        let t = Template::parse(example_template(provider)).unwrap();
        let want = t.fill(Path::new("/unused"), Path::new("/unused"));
        let want: Vec<&str> = want.iter().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(argv.lines().collect::<Vec<_>>(), want, "{provider:?}");
        let cwd = PathBuf::from(fs::read_to_string(cap.join("cwd")).unwrap().trim());
        assert_eq!(cwd.parent(), Some(a.home.runs_dir().as_path()));
        assert!(!cwd.exists(), "the private dir is removed");
        assert_eq!(fs::read_dir(a.home.runs_dir()).unwrap().count(), 0);
        // Its own dir first on PATH (an npm CLI's `env node`).
        let path = fs::read_to_string(cap.join("path")).unwrap();
        let bin = a.home.0.join("bin");
        assert_eq!(std::env::split_paths(&path).next(), Some(bin));
        let stdin = fs::read_to_string(cap.join("stdin")).unwrap();
        golden(&dir.join("prompt.txt"), &stdin);

        // What was stored, and how the project page and the live view show it.
        let p = a.project("lighthouse");
        assert_eq!(p["summary"]["running"], false);
        assert_eq!(p["summary"]["failure"], Value::Null);
        let mut topic: Topic = serde_json::from_value(p["project"]["topic"].clone()).unwrap();
        assert!(topic.updated > T0);
        topic.updated = 0;
        golden(
            &dir.join("topic.json"),
            &(serde_json::to_string_pretty(&topic).unwrap() + "\n"),
        );
        let list = a.call("GET", "/api/projects", None).body;
        let listed = list["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["key"] == "lighthouse")
            .unwrap();
        assert_eq!(listed["topic"]["summary"], p["project"]["topic"]["summary"]);
        let live = a.call("GET", "/api/live", None).body;
        let items = live["open_items"].as_array().unwrap();
        assert_eq!(items.len(), topic.open_items.len(), "{provider:?}");
        assert!(items.iter().all(|i| i["project_key"] == "lighthouse"));
    }
}

#[test]
fn a_rerun_replaces_the_summary_and_a_failure_keeps_it() {
    let a = app(switchyard_core::providers::opencode::ID, RUN_WAIT, |_| {});
    let reply = a.home.0.join("reply.txt");
    fake(
        &a.home,
        "opencode",
        Fake {
            reply: reply.clone(),
            ..Fake::default()
        },
    );
    a.enable("lighthouse");
    for text in ["First take.", "Second take."] {
        fs::write(&reply, text).unwrap();
        assert_eq!(a.rerun("lighthouse").status, 200);
        a.wait();
        assert_eq!(a.project("lighthouse")["project"]["topic"]["summary"], text);
    }
    // A failing run: its code shows, the last summary stays.
    fake(
        &a.home,
        "opencode",
        Fake {
            reply: reply.clone(),
            exit: 3,
            extra: "echo 'not signed in' >&2".into(),
            ..Fake::default()
        },
    );
    assert_eq!(a.rerun("lighthouse").status, 200);
    a.wait();
    let p = a.project("lighthouse");
    assert_eq!(p["summary"]["failure"]["code"], "exit_nonzero");
    assert_eq!(
        p["summary"]["failure"]["error"],
        "opencode exited 3: not signed in"
    );
    assert_eq!(p["project"]["topic"]["summary"], "Second take.");
    // Turned off: runs are refused, the summary stays.
    let r = a.call(
        "PUT",
        "/api/projects/lighthouse/summary",
        Some(json!({ "enabled": false })),
    );
    assert_eq!(r.body["enabled"], false);
    assert_eq!(code(&a.rerun("lighthouse")), (409, "not_enabled"));
    assert_eq!(
        a.project("lighthouse")["project"]["topic"]["summary"],
        "Second take."
    );
    // Summaries off: its open items leave the live view.
    assert_eq!(
        a.call("GET", "/api/live", None).body["open_items"],
        json!([])
    );
}

#[test]
fn failures_come_back_with_codes() {
    // No template for any provider.
    let a = app(switchyard_core::providers::agy::ID, RUN_WAIT, |c| {
        for p in switchyard_core::providers::FIRST_PARTY {
            c.summary_templates.insert(p, String::new());
        }
    });
    a.enable("lighthouse");
    assert_eq!(code(&a.rerun("lighthouse")), (409, "no_template"));
    assert_eq!(
        a.project("lighthouse")["summary"]["failure"]["code"],
        "no_template"
    );

    // The program isn't there.
    let a = app(switchyard_core::providers::agy::ID, RUN_WAIT, |_| {});
    a.enable("lighthouse");
    assert_eq!(a.rerun("lighthouse").status, 200);
    a.wait();
    assert_eq!(
        a.project("lighthouse")["summary"]["failure"]["code"],
        "binary_missing"
    );

    // Too slow: stopped.
    let a = app(
        switchyard_core::providers::agy::ID,
        Duration::from_millis(500),
        |_| {},
    );
    fake(
        &a.home,
        "agy",
        Fake {
            reply: fixtures().join("agy/reply.txt"),
            extra: "sleep 10".into(),
            ..Fake::default()
        },
    );
    a.enable("lighthouse");
    assert_eq!(a.rerun("lighthouse").status, 200);
    a.wait();
    assert_eq!(
        a.project("lighthouse")["summary"]["failure"]["code"],
        "timeout"
    );
    assert_eq!(fs::read_dir(a.home.runs_dir()).unwrap().count(), 0);

    // A reply that isn't the object asked for.
    let a = app(switchyard_core::providers::agy::ID, RUN_WAIT, |_| {});
    let bad = a.home.0.join("bad.txt");
    fs::write(&bad, "{\"summary\": [\"not text\"").unwrap();
    fake(
        &a.home,
        "agy",
        Fake {
            reply: bad,
            ..Fake::default()
        },
    );
    a.enable("lighthouse");
    assert_eq!(a.rerun("lighthouse").status, 200);
    a.wait();
    assert_eq!(
        a.project("lighthouse")["summary"]["failure"]["code"],
        "unparsable_reply"
    );

    // Unknown project; no app; no store.
    assert_eq!(code(&a.rerun("nowhere")), (404, "not_found"));
    let snap = snapshot(switchyard_core::providers::agy::ID);
    let no_app = Ctx::new(&snap).with_store(Some(&a.store));
    let r = api(&no_app, "POST", "/api/projects/lighthouse/summary", None);
    assert_eq!(code(&r), (501, "summaries_unavailable"));
    let r = api(
        &Ctx::new(&snap),
        "POST",
        "/api/projects/lighthouse/summary",
        None,
    );
    assert_eq!(code(&r), (503, "no_store"));
    let r = a.call(
        "PUT",
        "/api/projects/lighthouse/summary",
        Some(json!({ "on": true })),
    );
    assert_eq!(code(&r), (400, "bad_request"));
}

/// A summary run's own session (spec §2: never a user session): the fake claude writes a
/// transcript and a live file in Claude's store with the private dir as their cwd, as
/// `claude -p` would. The Claude provider doesn't list it; with the summary dir elsewhere, it
/// would. (agy below; opencode in `tests/opencode_provider.rs`, beside its store fixtures.)
#[test]
fn a_runs_own_session_is_never_a_user_session() {
    let a = app(
        switchyard_core::providers::claude_code::ID,
        RUN_WAIT,
        |_| {},
    );
    let h = &a.home.0;
    let projects = h.join(".claude/projects");
    // A user session in the project.
    let user_dir = projects.join("-lighthouse");
    fs::create_dir_all(&user_dir).unwrap();
    let repo = h.join("Projects/lighthouse");
    fs::create_dir_all(&repo).unwrap();
    fs::write(
        user_dir.join("s-user.jsonl"),
        json!({"type": "user", "sessionId": "s-user", "cwd": repo,
               "timestamp": "2026-03-01T09:00:00.000Z",
               "message": {"role": "user", "content": "Tune the lamp."}})
        .to_string()
            + "\n",
    )
    .unwrap();
    // The run's: its transcript and a live file whose process (this test, the fake's parent)
    // is running.
    let extra = format!(
        "mkdir -p '{p}/-run' '{s}'\n\
         printf '{{\"type\": \"user\", \"sessionId\": \"s-run\", \"cwd\": \"%s\", \
         \"timestamp\": \"2026-03-01T10:00:00.000Z\", \"message\": {{\"role\": \"user\", \
         \"content\": \"Summarise.\"}}}}\\n' \"$(pwd)\" > '{p}/-run/s-run.jsonl'\n\
         printf '{{\"pid\": %s, \"sessionId\": \"s-run\", \"cwd\": \"%s\", \"status\": \"busy\", \
         \"entrypoint\": \"sdk-cli\", \"kind\": \"interactive\", \"startedAt\": 1772359200000, \
         \"statusUpdatedAt\": 1772359200000}}' \"$PPID\" \"$(pwd)\" > '{s}/9.json'",
        p = projects.display(),
        s = h.join(".claude/sessions").display(),
    );
    fake(
        &a.home,
        "claude",
        Fake {
            reply: fixtures().join("claude_code/reply.txt"),
            extra,
            ..Fake::default()
        },
    );
    a.enable("lighthouse");
    assert_eq!(a.rerun("lighthouse").status, 200);
    a.wait();
    assert!(projects.join("-run/s-run.jsonl").is_file());

    let cfg = config_of(h, &|_| {});
    let mut claude = ClaudeCode::new(&cfg);
    let delta = claude.index(Scan::Changed).unwrap();
    let ids: Vec<&str> = delta.sessions.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s-user"]);
    let live = claude.live(&native(), &[]).unwrap();
    assert!(live.iter().all(|l| l.session.id != "s-run"), "{live:?}");

    // The same store read with the summary dir elsewhere: the run would show up.
    let elsewhere = config_of(h, &|c| {
        c.summary_dir = PathBuf::from("/nonexistent/summaries")
    });
    let mut claude = ClaudeCode::new(&elsewhere);
    let delta = claude.index(Scan::Changed).unwrap();
    assert!(delta.sessions.iter().any(|s| s.id == "s-run"));
    let live = claude.live(&native(), &[]).unwrap();
    assert!(live.iter().any(|l| l.session.id == "s-run"));
}

/// The same for agy: the fake `agy` holds its conversation's presence lock open from the run's
/// dir, as `agy -p` would, and the conversation's summaries row gets the dir the fake reports as
/// its workspace (written by the test while the fake waits: it can't write SQLite itself). Neither
/// the index nor live lists it; with the summary dir elsewhere, both would.
#[test]
fn an_agy_runs_own_session_is_never_a_user_session() {
    const ID: &str = "0b7e3c2a-1f4d-4e6a-9c8b-2d5f6a7e8c90";
    let a = app(switchyard_core::providers::agy::ID, RUN_WAIT, |_| {});
    let cfg = config_of(&a.home.0, &|_| {});
    let agy = cfg.agy_dir.clone();
    fs::create_dir_all(agy.join("presence")).unwrap();
    fs::create_dir_all(agy.join("conversations")).unwrap();
    let db = agy.join("conversation_summaries.db");
    let ddl = fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/agy/idle-final/conversation_summaries.sql"),
    )
    .unwrap();
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch(&ddl).unwrap();
    conn.execute("DELETE FROM conversation_summaries", [])
        .unwrap();
    let cap = a.home.capture("agy");
    let extra = format!(
        "exec 9>'{lock}'\n\
         echo $$ > \"$cap/pid.tmp\" && mv \"$cap/pid.tmp\" \"$cap/pid\"",
        lock = agy.join(format!("presence/{ID}.lock")).display(),
    );
    fake(
        &a.home,
        "agy",
        Fake {
            reply: fixtures().join("agy/reply.txt"),
            gate: true,
            extra,
            ..Fake::default()
        },
    );
    a.enable("lighthouse");
    assert_eq!(a.rerun("lighthouse").status, 200);
    a.wait_for_file("lighthouse", &cap.join("pid"), "its pid");
    let pid: u32 = fs::read_to_string(cap.join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let run_dir = PathBuf::from(fs::read_to_string(cap.join("cwd")).unwrap().trim());
    assert!(run_dir.starts_with(a.home.runs_dir()));
    conn.execute(
        "INSERT INTO conversation_summaries (conversation_id, title, last_modified_time, \
         workspace_uris, last_user_input_time, app_data_dir, status) VALUES (?1, 'T', \
         '2026-03-01 10:00:00.0+00:00', ?2, '0001-01-01 00:00:00+00:00', 'antigravity-cli', \
         'CASCADE_RUN_STATUS_RUNNING')",
        rusqlite::params![ID, format!("[\"file://{}\"]", run_dir.display())],
    )
    .unwrap();
    drop(conn);
    // The fake's process row as agy's would read: its argv replaced (it runs as `sh`), its own
    // cwd (the table reads cwd only for agent names).
    let row = || {
        let mut r = native()
            .process_table()
            .unwrap()
            .into_iter()
            .find(|r| r.pid == pid)
            .expect("the fake's row");
        r.args = ["agy", "-p", "--mode", "plan", "--sandbox"]
            .iter()
            .map(|a| a.to_string())
            .collect();
        r.cwd = native().cwd(pid);
        assert_eq!(
            r.cwd.as_ref().map(|c| c.path.clone()),
            Some(run_dir.clone())
        );
        r
    };
    let mut p = Agy::new(&cfg);
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.sessions.is_empty(), "{:?}", d.sessions);
    assert!(p.live(&native(), &[row()]).unwrap().is_empty());

    // The same store and process with the summary dir elsewhere: the run would show up.
    let elsewhere = config_of(&a.home.0, &|c| {
        c.summary_dir = PathBuf::from("/nonexistent/summaries")
    });
    let mut other = Agy::new(&elsewhere);
    let d = other.index(Scan::Changed).unwrap();
    assert!(d.sessions.iter().any(|s| s.id == ID), "{:?}", d.sessions);
    let live = other.live(&native(), &[row()]).unwrap();
    assert!(live.iter().any(|l| l.session.id == ID), "{live:?}");

    fs::write(cap.join("go"), "").unwrap();
    assert_eq!(a.wait(), "lighthouse");
    assert!(!run_dir.exists());
    assert!(a.project("lighthouse")["summary"]["failure"].is_null());
    let d = Agy::new(&cfg).index(Scan::Changed).unwrap();
    assert!(d.sessions.is_empty(), "{:?}", d.sessions);
}
