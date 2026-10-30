//! Runs the Claude reader fixtures (tests/fixtures/claude, see its README) through the Claude Code
//! provider: every `reader/` and `divergences/` case, and the `steps` of those that have them on
//! one incremental provider.
//!
//! Each case is laid out under a fresh temp home, as ccsession's `run_case` writes it, and read
//! with the provider's engine entry points (`index`, then `live`, `owner` with an empty process
//! table). The placeholders are resolved on this machine: `{{PID}}` and `{{PROC_START}}` from a
//! running child, `{{DEAD_PID}}` from a child that has been reaped, `{{PROC_START_OTHER}}` in this
//! platform's `procStart` format. Nothing here reads the real `~/.claude`.
//!
//! The same cases through the engine (`prime`, then a full index) give the `--once --json`
//! snapshots that `snapshot_rows_match_the_successor_schema` validates.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

use serde_json::{Map, Value};
use switchyard_core::engine::Engine;
use switchyard_core::model::{Config, LiveStatus, Paths, Session, SessionKind};
use switchyard_core::platform::{NativePlatform, Platform, ProcInfo, ProcPath, ProcStart, native};
use switchyard_core::providers::claude_code::pyjson::{self, Json};
use switchyard_core::providers::claude_code::{ClaudeCode, same_session};
use switchyard_core::providers::{Scan, SessionProvider, TailLimits};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude")
}

fn case_files(sub: &str) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(fixtures().join(sub))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    out.sort();
    out
}

/// A temp dir (canonical, as the generator's `realpath(home)`), removed on drop.
struct Home(PathBuf);

impl Home {
    fn new(tag: &str) -> Home {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "switchyard-claude-{}-{}-{tag}",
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

/// The placeholder values, from processes this test starts.
struct Procs {
    live: Child,
    dead_pid: u32,
    proc_start: String,
    proc_start_other: String,
}

impl Drop for Procs {
    fn drop(&mut self) {
        let _ = self.live.kill();
        let _ = self.live.wait();
    }
}

fn sleeper() -> Child {
    Command::new("sleep")
        .arg("600")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()
        .expect("spawn sleep")
}

impl Procs {
    fn start() -> Procs {
        let live = sleeper();
        let mut dead = Command::new("true").spawn().expect("spawn true");
        let dead_pid = dead.id();
        dead.wait().unwrap();
        let start = native()
            .start_time(live.id())
            .expect("start time of a live child");
        let (proc_start, proc_start_other) = if cfg!(target_os = "linux") {
            let t = start.ticks.expect("ticks");
            (t.to_string(), (t + 360_000).to_string())
        } else {
            let s = start.epoch_ms.expect("epoch ms").div_euclid(1000);
            (asctime(s), asctime(s - 3600))
        };
        Procs {
            live,
            dead_pid,
            proc_start,
            proc_start_other,
        }
    }

    /// ccsession's `fill` (plus the generator's `{{PROC_START_OTHER}}`) over the case text.
    fn fill(&self, text: &str, home: &Path) -> String {
        let home = serde_json::to_string(home.to_str().unwrap()).unwrap();
        text.replace("{{PROC_START_OTHER}}", &self.proc_start_other)
            .replace("\"{{PID}}\"", &self.live.id().to_string())
            .replace("\"{{DEAD_PID}}\"", &self.dead_pid.to_string())
            .replace("{{PROC_START}}", &self.proc_start)
            .replace("{{HOME}}", &home[1..home.len() - 1])
    }
}

/// Python's `time.asctime(time.gmtime(secs))`, e.g. `Thu Oct  8 04:17:36 2026`.
fn asctime(secs: i64) -> String {
    const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let days = secs.div_euclid(86_400);
    let tod = secs.rem_euclid(86_400);
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{} {} {:2} {:02}:{:02}:{:02} {}",
        DAYS[days.rem_euclid(7) as usize],
        MONTHS[(m - 1) as usize],
        d,
        tod / 3600,
        tod / 60 % 60,
        tod % 60,
        y
    )
}

/// `json.dumps(line) + "\n"` per item for an array, the string as is otherwise.
fn content_text(content: &Json) -> String {
    match content {
        Json::Arr(items) => items.iter().map(|i| pyjson::dumps(i) + "\n").collect(),
        Json::Str(s) => s.clone(),
        other => pyjson::dumps(other),
    }
}

/// ccsession's `run_case` layout: `dirs`, then `files` (array -> jsonl, string as is, object ->
/// one `json.dump` with no trailing newline).
fn lay_out(case: &Json, home: &Path) {
    if let Some(Json::Arr(dirs)) = case.get("dirs") {
        for d in dirs {
            fs::create_dir_all(home.join(d.as_str().unwrap())).unwrap();
        }
    }
    let Some(Json::Obj(files)) = case.get("files") else {
        panic!("case without files")
    };
    for (rel, content) in files {
        let path = home.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content_text(content)).unwrap();
    }
}

/// The read config of `run_case`: claude dir and projects root under the home, the desktop data
/// dirs' root at `<home>/Library/Application Support`, the case's `config` on top.
fn config(case: &Value, home: &Path) -> Config {
    let mut cfg = Config::defaults(&Paths {
        home: home.to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    cfg.claude_dir = home.join(".claude");
    cfg.projects_root = home.join("Projects");
    cfg.claude_data_root = home.join("Library/Application Support");
    cfg.claude_data_dirs = None;
    if let Some(c) = case.get("config").and_then(Value::as_object) {
        for (k, v) in c {
            match k.as_str() {
                "app_dirs" => {
                    cfg.claude_data_dirs = v.as_array().map(|a| {
                        a.iter()
                            .map(|p| PathBuf::from(p.as_str().unwrap()))
                            .collect()
                    })
                }
                other => panic!("config key {other} not handled by the runner"),
            }
        }
    }
    cfg
}

/// A row in ccsession's public shape, as far as the fixtures look: the Session's fields, with
/// `account` the account-id folder, `owner` from `owner()` and `status` from the live row.
fn row(p: &ClaudeCode, s: &Session, status: Option<LiveStatus>) -> Value {
    let mut v = serde_json::to_value(s).unwrap();
    let o = v.as_object_mut().unwrap();
    o.insert(
        "account".into(),
        serde_json::to_value(&s.account_id).unwrap(),
    );
    let owner = p.owner(s, &[]).map(|ow| {
        serde_json::json!({
            "data_dir": ow.data_dir.map(|d| d.to_string_lossy().into_owned()),
            "pid": ow.pid,
        })
    });
    o.insert("owner".into(), owner.unwrap_or(Value::Null));
    o.insert("status".into(), serde_json::to_value(status).unwrap());
    v
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x == y || x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_value(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(k, a)| y.get(k).is_some_and(|b| same_value(a, b)))
        }
        _ => a == b,
    }
}

/// Exact id sets, then each expected row on its own keys. Mismatches go to `errs`.
fn compare(
    what: &str,
    expected: Option<&Value>,
    actual: &BTreeMap<String, Value>,
    errs: &mut Vec<String>,
) {
    let empty = Map::new();
    let expected = expected.and_then(Value::as_object).unwrap_or(&empty);
    let want: BTreeSet<&String> = expected.keys().collect();
    let got: BTreeSet<&String> = actual.keys().collect();
    if want != got {
        errs.push(format!("{what}: ids {got:?}, expected {want:?}"));
    }
    for (id, exp) in expected {
        let Some(act) = actual.get(id) else { continue };
        for (k, ev) in exp.as_object().unwrap() {
            match act.get(k) {
                Some(av) if same_value(av, ev) => {}
                av => errs.push(format!("{what}: {id}.{k} = {av:?}, expected {ev}")),
            }
        }
    }
}

/// A whole case through a fresh provider: `index`, then `live`; the session list is the index
/// rows with the live row in place of its index row when it is the same session.
fn run_case(path: &Path, procs: &Procs) -> Vec<String> {
    let home = Home::new("case");
    let text = procs.fill(&fs::read_to_string(path).unwrap(), &home.0);
    let case = pyjson::loads(&text).expect("case parses");
    let value: Value = serde_json::from_str(&text).unwrap();
    lay_out(&case, &home.0);

    let mut p = ClaudeCode::new(&config(&value, &home.0));
    let delta = p.index(Scan::Changed).expect("index");
    assert!(delta.full);
    let live = p.live(&native(), &[]).expect("live");

    let mut live_rows = BTreeMap::new();
    let mut live_by_id = BTreeMap::new();
    for l in &live {
        live_rows.insert(l.session.id.clone(), row(&p, &l.session, Some(l.status)));
        live_by_id.insert(l.session.id.clone(), l);
    }
    let mut sessions = BTreeMap::new();
    for s in &delta.sessions {
        let v = match live_by_id.get(&s.id) {
            Some(l) if same_session(s, &l.session) => row(&p, &l.session, Some(l.status)),
            _ => row(&p, s, None),
        };
        sessions.insert(s.id.clone(), v);
    }

    let mut errs = Vec::new();
    let expect = &value["expect"];
    compare("live", expect.get("live"), &live_rows, &mut errs);
    compare("sessions", expect.get("sessions"), &sessions, &mut errs);
    errs
}

/// A case's steps on one incremental provider (the generator's `run_steps`), if it has any.
fn run_steps(path: &Path, procs: &Procs) -> (usize, Vec<String>) {
    let home = Home::new("steps");
    let text = procs.fill(&fs::read_to_string(path).unwrap(), &home.0);
    let case = pyjson::loads(&text).expect("case parses");
    let Some(Json::Arr(steps)) = case.get("steps") else {
        return (0, Vec::new());
    };
    let value: Value = serde_json::from_str(&text).unwrap();
    lay_out(&case, &home.0);

    let mut p = ClaudeCode::new(&config(&value, &home.0));
    assert!(p.index(Scan::Changed).expect("prime").full);
    let mut errs = Vec::new();
    for (n, step) in steps.iter().enumerate() {
        let what = format!("step {n}");
        let rel = step.get("path").and_then(Json::as_str).unwrap();
        let file = home.0.join(rel);
        let before = fs::metadata(&file).unwrap().modified().unwrap();
        let content = content_text(step.get("content").unwrap());
        match step.get("do").and_then(Json::as_str).unwrap() {
            "append" => {
                let mut f = fs::OpenOptions::new().append(true).open(&file).unwrap();
                f.write_all(content.as_bytes()).unwrap();
            }
            "rewrite" => fs::write(&file, &content).unwrap(),
            "replace" => {
                let new = home.0.join(format!("{rel}.new"));
                fs::write(&new, &content).unwrap();
                fs::rename(&new, &file).unwrap();
            }
            other => panic!("unknown step {other}"),
        }
        if step.get("keep_mtime").is_some_and(Json::truthy) {
            let f = fs::OpenOptions::new().write(true).open(&file).unwrap();
            f.set_modified(before).unwrap();
        }
        let sv = &value["steps"][n];
        for (spath, want) in sv["stale"].as_object().unwrap() {
            let got = p.transcript_stale(&home.0.join(spath));
            if got != want.as_bool() {
                errs.push(format!("{what}: stale({spath}) = {got:?}, expected {want}"));
            }
        }
        let delta = p.index(Scan::Changed).expect("index");
        // ccsession's scan has no removals; a divergence case may expect some.
        let want_removed: Vec<&str> = sv["expect"]["removed"]
            .as_array()
            .map(|a| a.iter().map(|v| v.as_str().unwrap()).collect())
            .unwrap_or_default();
        if delta.full || delta.removed != want_removed {
            errs.push(format!(
                "{what}: full {} removed {:?}, expected {want_removed:?}",
                delta.full, delta.removed
            ));
        }
        let rows: BTreeMap<String, Value> = delta
            .sessions
            .iter()
            .map(|s| (s.id.clone(), row(&p, s, None)))
            .collect();
        compare(&what, sv["expect"].get("sessions"), &rows, &mut errs);
    }
    (steps.len(), errs)
}

/// Every case in `sub`, and the steps of those that have them: (cases, steps).
fn run_folder(sub: &str) -> (usize, usize) {
    let procs = Procs::start();
    let mut failed = Vec::new();
    let files = case_files(sub);
    let mut steps = 0;
    for path in &files {
        let mut errs = run_case(path, &procs);
        let (n, step_errs) = run_steps(path, &procs);
        steps += n;
        errs.extend(step_errs);
        if !errs.is_empty() {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            failed.push(format!("{name}:\n  {}", errs.join("\n  ")));
        }
    }
    println!(
        "{sub}: {} of {} cases pass ({steps} steps)",
        files.len() - failed.len(),
        files.len()
    );
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    (files.len(), steps)
}

#[test]
fn reader_cases_match_ccsession() {
    // transcript-scan-stale has 7 steps.
    assert_eq!(run_folder("reader"), (24, 7));
}

#[test]
fn divergence_cases_match_switchyard() {
    assert_eq!(run_folder("divergences"), (5, 1));
}

#[test]
fn asctime_matches_python() {
    // time.asctime(time.gmtime(1791433056)) == 'Thu Oct  8 04:17:36 2026'
    assert_eq!(asctime(1_791_433_056), "Thu Oct  8 04:17:36 2026");
    assert_eq!(asctime(0), "Thu Jan  1 00:00:00 1970");
}

/// Malformed and partial input is skipped and counted, never a panic.
#[test]
fn bad_input_is_skipped_and_counted() {
    let procs = Procs::start();
    let home = Home::new("bad");
    let h = &home.0;
    let rec = h.join("Library/Application Support/Claude/claude-code-sessions/a/o");
    let sessions = h.join(".claude/sessions");
    let projects = h.join(".claude/projects/-p");
    for d in [&rec, &sessions, &projects] {
        fs::create_dir_all(d).unwrap();
    }
    let pid = procs.live.id();
    fs::write(sessions.join("1.json"), "{not json").unwrap();
    fs::write(sessions.join("2.json"), "[1, 2]").unwrap();
    fs::write(sessions.join("3.json"), format!("{{\"pid\": {pid}")).unwrap();
    fs::write(
        sessions.join("4.json"),
        format!("{{\"pid\": {pid}, \"sessionId\": 7, \"cwd\": []}}"),
    )
    .unwrap();
    fs::write(rec.join("local_x.json"), "{\"cliSessionId\": ").unwrap();
    fs::write(rec.join("local_y.json"), "\"a string\"").unwrap();
    let good = "{\"type\": \"user\", \"timestamp\": \"2026-10-01T12:00:00.000Z\", \
                \"message\": {\"role\": \"user\", \"content\": \"hello\"}}\n";
    fs::write(
        projects.join("s-bad.jsonl"),
        format!(
            "{good}not json\n[1]\n{{\"type\": 5, \"message\": []}}\n\u{0}\u{1}\n{{\"type\": \"user\""
        ),
    )
    .unwrap();
    fs::write(
        projects.join("s-binary.jsonl"),
        [0xff_u8, 0xfe, b'\n', 0x80],
    )
    .unwrap();

    let mut p = ClaudeCode::new(&config(&Value::Null, h));
    let delta = p.index(Scan::Changed).unwrap();
    let live = p.live(&native(), &[]).unwrap();
    assert!(live.is_empty(), "{live:?}");
    let ids: Vec<&str> = delta.sessions.iter().map(|s| s.id.as_str()).collect();
    // s-binary has no turns and no record, so no row (ccsession's rule).
    assert_eq!(ids, ["s-bad"]);
    assert_eq!(delta.sessions[0].first_prompt.as_deref(), Some("hello"));
    let st = p.stats();
    assert_eq!(st.desktop_failures.len(), 2, "{st:?}");
    assert_eq!(st.live_failures.len(), 3, "{st:?}");
    assert_eq!(st.live_skipped, [sessions.join("4.json")], "{st:?}");
    assert!(st.bad_lines >= 3, "{st:?}");
    assert_eq!(p.prose("s-bad").unwrap().len(), 1);
    assert!(p.prose("s-binary").unwrap().is_empty());
}

const RECORDS: &str = "claude-code-sessions/0a1b2c3d-0000-4000-8000-000000000001/9e8d7c6b-0000-4000-8000-0000000000f1";

fn user_line(text: &str, cwd: &Path) -> String {
    format!(
        "{{\"type\": \"user\", \"timestamp\": \"2026-10-01T12:00:00.000Z\", \"cwd\": {}, \
         \"message\": {{\"role\": \"user\", \"content\": {}}}}}\n",
        serde_json::to_string(cwd.to_str().unwrap()).unwrap(),
        serde_json::to_string(text).unwrap()
    )
}

fn record(cli: &str, title: &str, cwd: &Path) -> String {
    serde_json::json!({"sessionId": format!("local_{cli}"), "cliSessionId": cli,
                       "cwd": cwd, "title": title})
    .to_string()
}

fn ids(delta: &switchyard_core::providers::IndexDelta) -> Vec<&str> {
    delta.sessions.iter().map(|s| s.id.as_str()).collect()
}

/// SY-39: opening a session (the app starts a new process, writing a live file whose status times
/// are now, and stamps the record's `lastFocusedAt`; no transcript entry) leaves `last_message`
/// where it was, though the live row's `status_since` is the open; a prompt moves it, and so does
/// the reply.
#[test]
fn last_message_moves_on_messages_not_on_opening() {
    const T0: i64 = 1_790_856_000_000; // 2026-10-01T12:00:00Z
    let procs = Procs::start();
    let home = Home::new("open");
    let h = &home.0;
    let garden = h.join("Projects/garden");
    let recs = h.join("Library/Application Support/Claude").join(RECORDS);
    let tx = h.join(".claude/projects/-garden");
    let live_dir = h.join(".claude/sessions");
    for d in [&garden, &recs, &tx, &live_dir] {
        fs::create_dir_all(d).unwrap();
    }
    let rec = |focused: i64| {
        serde_json::json!({"sessionId": "local_s-old", "cliSessionId": "s-old", "cwd": garden,
                           "title": "An old session", "createdAt": T0,
                           "lastActivityAt": T0 + 20_000, "lastFocusedAt": focused})
        .to_string()
    };
    let line = |kind: &str, at: &str, content: Value| {
        format!(
            "{}\n",
            serde_json::json!({"type": kind, "timestamp": format!("2026-10-01T{at}.000Z"),
                               "cwd": garden, "message": {"role": kind, "content": content}})
        )
    };
    let append = |text: &str| {
        let mut f = fs::OpenOptions::new()
            .append(true)
            .open(tx.join("s-old.jsonl"))
            .unwrap();
        f.write_all(text.as_bytes()).unwrap();
    };
    fs::write(recs.join("local_s-old.json"), rec(T0 + 20_000)).unwrap();
    fs::write(
        tx.join("s-old.jsonl"),
        line("user", "12:00:00", "a question".into())
            + &line(
                "assistant",
                "12:00:10",
                serde_json::json!([{"type": "text", "text": "an answer"}]),
            )
            + &format!(
                "{}\n",
                serde_json::json!({"type": "system", "timestamp": "2026-10-01T12:00:20.000Z"})
            ),
    )
    .unwrap();

    let mut p = ClaudeCode::new(&config(&Value::Null, h));
    let first = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&first), ["s-old"]);
    let s = &first.sessions[0];
    assert_eq!(s.last_message, Some(T0 + 10_000));
    assert_eq!(s.last, Some(T0 + 20_000));
    assert!(s.dormant);
    assert!(p.live(&native(), &[]).unwrap().is_empty());

    // Open it, later: a new process and a focus stamp, no transcript entry.
    let opened = T0 + 20 * 60_000;
    fs::write(recs.join("local_s-old.json"), rec(opened)).unwrap();
    fs::write(
        live_dir.join("1.json"),
        serde_json::json!({"pid": procs.live.id(), "sessionId": "s-old", "cwd": garden,
                           "status": "idle", "entrypoint": "claude-desktop",
                           "kind": "interactive", "hostSessionId": "local_s-old",
                           "startedAt": opened, "statusUpdatedAt": opened, "updatedAt": opened})
        .to_string(),
    )
    .unwrap();
    let reindexed = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&reindexed), ["s-old"], "the record changed");
    assert_eq!(reindexed.sessions[0].last_message, Some(T0 + 10_000));
    let live = p.live(&native(), &[]).unwrap();
    assert_eq!(live.len(), 1, "{live:?}");
    assert_eq!(live[0].status, LiveStatus::Idle);
    assert_eq!(live[0].session.status_since, Some(opened));
    assert_eq!(live[0].session.last_message, Some(T0 + 10_000));
    assert_eq!(live[0].session.last_used(), Some(T0 + 10_000));
    // Opening it sends no prompt either (SY-42: a hold stays).
    let prompt_before = live[0].session.last_prompt_at;
    assert!(prompt_before.is_some_and(|at| at < opened));

    // A prompt sent after the open moves it past the open.
    append(&line("user", "12:30:00", "another question".into()));
    let prompted = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&prompted), ["s-old"]);
    assert_eq!(prompted.sessions[0].last_message, Some(T0 + 1_800_000));
    assert!(T0 + 1_800_000 > opened);
    let live = p.live(&native(), &[]).unwrap();
    assert_eq!(live[0].session.last_message, Some(T0 + 1_800_000));
    assert_eq!(prompted.sessions[0].last_prompt_at, Some(T0 + 1_800_000));
    assert_eq!(live[0].session.last_prompt_at, Some(T0 + 1_800_000));

    // And so does the reply.
    append(&line(
        "assistant",
        "12:30:08",
        serde_json::json!([{"type": "text", "text": "another answer"}]),
    ));
    let replied = p.index(Scan::Changed).unwrap();
    assert_eq!(replied.sessions[0].last_message, Some(T0 + 1_808_000));
    let live = p.live(&native(), &[]).unwrap();
    assert_eq!(live[0].session.last_message, Some(T0 + 1_808_000));
    // A reply is no prompt.
    assert_eq!(live[0].session.last_prompt_at, Some(T0 + 1_800_000));
}

/// The desktop data root follows the OS: `~/Library/Application Support` on the Mac, and on Linux
/// `$XDG_CONFIG_HOME`, else `~/.config`. Records there are found without `app_dirs`.
#[test]
fn records_under_the_os_default_data_root() {
    for xdg in [false, true] {
        let home = Home::new("xdg");
        let h = &home.0;
        let paths = Paths {
            home: h.clone(),
            claude_config_dir: None,
            xdg_config_home: xdg.then(|| h.join("xdg")),
            xdg_data_home: None,
        };
        let cfg = Config::defaults(&paths);
        let root = match (cfg!(target_os = "linux"), xdg) {
            (true, true) => h.join("xdg"),
            (true, false) => h.join(".config"),
            (false, _) => h.join("Library/Application Support"),
        };
        assert_eq!(cfg.claude_data_root, root);
        assert_eq!(cfg.claude_data_dirs, None);
        let garden = h.join("Projects/garden");
        fs::create_dir_all(&garden).unwrap();
        for (instance, cli) in [("Claude", "s-one"), ("Claude-work", "s-two")] {
            let dir = root.join(instance).join(RECORDS);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join(format!("local_{cli}.json")),
                record(cli, instance, &garden),
            )
            .unwrap();
        }
        let tx = h.join(".claude/projects/-p");
        fs::create_dir_all(&tx).unwrap();
        fs::write(tx.join("s-one.jsonl"), user_line("hello", &garden)).unwrap();

        let mut p = ClaudeCode::new(&cfg);
        let delta = p.index(Scan::Changed).unwrap();
        assert_eq!(ids(&delta), ["s-one", "s-two"]);
        for (s, instance) in delta.sessions.iter().zip(["Claude", "Claude-work"]) {
            assert_eq!(s.kind, SessionKind::Code);
            assert_eq!(s.instance.as_deref(), Some(instance));
            assert_eq!(s.project.as_deref(), Some("garden"));
            let owner = p.owner(s, &[]).unwrap();
            assert_eq!(owner.data_dir, Some(root.join(instance)));
            assert_eq!(owner.pid, None);
        }
        assert_eq!(delta.sessions[0].turns, 1);
    }
}

/// The incremental index: unchanged records come from the cache, a record without a transcript
/// isn't rebuilt while its signature holds, a changed one is, and removals are reported.
#[test]
fn incremental_index_caches_skips_and_removes() {
    let home = Home::new("incr");
    let h = &home.0;
    let garden = h.join("Projects/garden");
    fs::create_dir_all(&garden).unwrap();
    let recs = h.join("Library/Application Support/Claude").join(RECORDS);
    fs::create_dir_all(&recs).unwrap();
    let tx = h.join(".claude/projects/-p");
    fs::create_dir_all(&tx).unwrap();
    fs::write(
        recs.join("local_s-rec.json"),
        record("s-rec", "Record only", &garden),
    )
    .unwrap();
    fs::write(
        recs.join("local_s-tx.json"),
        record("s-tx", "With transcript", &garden),
    )
    .unwrap();
    fs::write(tx.join("s-tx.jsonl"), user_line("hi", &garden)).unwrap();
    fs::write(tx.join("s-cli.jsonl"), user_line("terminal", &garden)).unwrap();

    let mut p = ClaudeCode::new(&config(&Value::Null, h));
    let first = p.index(Scan::Changed).unwrap();
    assert!(first.full);
    assert_eq!(ids(&first), ["s-cli", "s-rec", "s-tx"]);
    assert_eq!(p.stats().desktop_parsed, 2);

    // Nothing changed: both records are cache hits, nothing is rebuilt.
    let again = p.index(Scan::Changed).unwrap();
    assert!(!again.full);
    assert!(
        again.sessions.is_empty() && again.removed.is_empty(),
        "{again:?}"
    );
    assert_eq!(p.stats().desktop_parsed, 0);
    assert_eq!(p.stats().desktop, 2);

    // A changed record without a transcript is read and rebuilt; the other stays cached.
    fs::write(
        recs.join("local_s-rec.json"),
        record("s-rec", "Renamed record", &garden),
    )
    .unwrap();
    let renamed = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&renamed), ["s-rec"]);
    assert_eq!(renamed.sessions[0].title.as_deref(), Some("Renamed record"));
    assert_eq!(p.stats().desktop_parsed, 1);

    // Gone: the record alone, and a transcript.
    fs::remove_file(recs.join("local_s-rec.json")).unwrap();
    fs::remove_file(tx.join("s-cli.jsonl")).unwrap();
    let gone = p.index(Scan::Changed).unwrap();
    assert!(gone.sessions.is_empty(), "{gone:?}");
    assert_eq!(gone.removed, ["s-cli", "s-rec"]);

    // A record whose transcript goes keeps a row from the record alone.
    fs::remove_file(tx.join("s-tx.jsonl")).unwrap();
    let bare = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&bare), ["s-tx"]);
    assert!(bare.removed.is_empty());
    assert_eq!(bare.sessions[0].turns, 0);
    assert_eq!(bare.sessions[0].kind, SessionKind::Code);
}

/// Restores a path's mode when dropped.
struct Mode(PathBuf, u32);

impl Mode {
    fn set(path: &Path, mode: u32) -> Mode {
        use std::os::unix::fs::PermissionsExt;
        let old = fs::metadata(path).unwrap().permissions().mode();
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
        Mode(path.to_path_buf(), old)
    }
}

impl Drop for Mode {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(self.1));
    }
}

/// A dir that can't be listed, or a transcript or record that can't be read, keeps the rows and
/// scan state it had: nothing is removed or rebuilt, and the failure is counted. Once readable
/// again, nothing has to be read from scratch.
#[test]
fn unreadable_dirs_and_files_keep_their_rows() {
    let home = Home::new("perm");
    let h = &home.0;
    let garden = h.join("Projects/garden");
    fs::create_dir_all(&garden).unwrap();
    let recs = h.join("Library/Application Support/Claude").join(RECORDS);
    fs::create_dir_all(&recs).unwrap();
    let tx = h.join(".claude/projects/-p");
    let tx2 = h.join(".claude/projects/-q");
    fs::create_dir_all(&tx).unwrap();
    fs::create_dir_all(&tx2).unwrap();
    fs::write(
        recs.join("local_s-desk.json"),
        record("s-desk", "Desk", &garden),
    )
    .unwrap();
    fs::write(tx.join("s-desk.jsonl"), user_line("one", &garden)).unwrap();
    fs::write(tx.join("s-cli.jsonl"), user_line("two", &garden)).unwrap();
    fs::write(tx2.join("s-other.jsonl"), user_line("three", &garden)).unwrap();

    let mut p = ClaudeCode::new(&config(&Value::Null, h));
    assert_eq!(
        ids(&p.index(Scan::Changed).unwrap()),
        ["s-cli", "s-desk", "s-other"]
    );
    {
        let _m = Mode::set(&tx, 0o000);
        if fs::read_dir(&tx).is_ok() {
            println!("running as root: permission checks skipped");
            return;
        }
        let d = p.index(Scan::Changed).unwrap();
        assert!(d.sessions.is_empty() && d.removed.is_empty(), "{d:?}");
        assert!(p.stats().unreadable.contains(&tx), "{:?}", p.stats());
        // The scan state is still there (it can't be stat'ed right now).
        drop(_m);
        assert_eq!(p.transcript_stale(&tx.join("s-cli.jsonl")), Some(false));
    }
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.sessions.is_empty() && d.removed.is_empty(), "{d:?}");
    assert!(p.stats().unreadable.is_empty());

    // A transcript that changed but can't be read: kept as it was, read once it can be.
    fs::write(
        tx.join("s-cli.jsonl"),
        user_line("two", &garden) + &user_line("more", &garden),
    )
    .unwrap();
    {
        let _m = Mode::set(&tx.join("s-cli.jsonl"), 0o000);
        let d = p.index(Scan::Changed).unwrap();
        assert!(d.sessions.is_empty() && d.removed.is_empty(), "{d:?}");
        assert_eq!(p.stats().unreadable, [tx.join("s-cli.jsonl")]);
    }
    let d = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&d), ["s-cli"]);
    assert_eq!(d.sessions[0].turns, 2);

    // A records dir that can't be listed: the desktop row stays a desktop row.
    {
        let _m = Mode::set(&recs, 0o000);
        let d = p.index(Scan::Changed).unwrap();
        assert!(d.sessions.is_empty() && d.removed.is_empty(), "{d:?}");
        assert!(p.stats().unreadable.contains(&recs), "{:?}", p.stats());
    }
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.sessions.is_empty() && d.removed.is_empty(), "{d:?}");
}

/// A desktop record or live file caught half written is read as its last good content: the
/// desktop row isn't rebuilt as a CLI one, the live row doesn't drop out, and the failure is
/// counted.
#[test]
fn half_written_files_keep_their_last_good_content() {
    let procs = Procs::start();
    let home = Home::new("half");
    let h = &home.0;
    let garden = h.join("Projects/garden");
    fs::create_dir_all(&garden).unwrap();
    let recs = h.join("Library/Application Support/Claude").join(RECORDS);
    fs::create_dir_all(&recs).unwrap();
    let tx = h.join(".claude/projects/-p");
    fs::create_dir_all(&tx).unwrap();
    let sessions = h.join(".claude/sessions");
    fs::create_dir_all(&sessions).unwrap();
    let rec = recs.join("local_s-desk.json");
    fs::write(&rec, record("s-desk", "Desk", &garden)).unwrap();
    fs::write(tx.join("s-desk.jsonl"), user_line("one", &garden)).unwrap();
    let live_file = sessions.join("1.json");
    let live = serde_json::json!({"pid": procs.live.id(), "sessionId": "s-desk",
        "hostSessionId": "local_s-desk", "cwd": garden, "status": "busy",
        "startedAt": 1_790_856_000_000_i64})
    .to_string();
    fs::write(&live_file, &live).unwrap();

    let mut p = ClaudeCode::new(&config(&Value::Null, h));
    let first = p.index(Scan::Changed).unwrap();
    assert_eq!(first.sessions[0].kind, SessionKind::Code);
    assert_eq!(p.live(&native(), &[]).unwrap().len(), 1);

    fs::write(&rec, &record("s-desk", "Desk 2", &garden)[..20]).unwrap();
    fs::write(&live_file, &live[..20]).unwrap();
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.sessions.is_empty() && d.removed.is_empty(), "{d:?}");
    assert_eq!(p.stats().desktop_failures, std::slice::from_ref(&rec));
    let l = p.live(&native(), &[]).unwrap();
    assert_eq!(l.len(), 1);
    assert_eq!(l[0].session.kind, SessionKind::Code);
    assert_eq!(l[0].status, LiveStatus::Busy);
    assert_eq!(p.stats().live_failures, std::slice::from_ref(&live_file));

    // Written in full: read again.
    fs::write(&rec, record("s-desk", "Desk 2", &garden)).unwrap();
    let d = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&d), ["s-desk"]);
    assert_eq!(d.sessions[0].title.as_deref(), Some("Desk 2"));
    assert!(p.stats().desktop_failures.is_empty());
    // Gone: the live row goes too.
    fs::remove_file(&live_file).unwrap();
    assert!(p.live(&native(), &[]).unwrap().is_empty());
    assert!(p.stats().live_failures.is_empty());
}

/// `prose` reads line by line with Python's universal newlines (`\r\n` and a lone `\r` end a
/// line too).
#[test]
fn prose_splits_universal_newlines() {
    let home = Home::new("prose");
    let h = &home.0;
    let tx = h.join(".claude/projects/-p");
    fs::create_dir_all(&tx).unwrap();
    let garden = h.join("Projects/garden");
    let a = user_line("first", &garden);
    let b = user_line("second", &garden);
    let c = user_line("third", &garden);
    let text = format!("{}\r\n{}\r{}", a.trim_end(), b.trim_end(), c.trim_end());
    fs::write(tx.join("s-p.jsonl"), text + "\n").unwrap();
    let mut p = ClaudeCode::new(&config(&Value::Null, h));
    let indexed = p.index(Scan::Changed).unwrap().sessions;
    let prose: Vec<String> = p
        .prose("s-p")
        .unwrap()
        .into_iter()
        .map(|e| e.text)
        .collect();
    assert_eq!(prose, ["first", "second", "third"]);
    // The detached source reads the same turns, and only the newest within its limits.
    let source = p.prose_source(&indexed[0]).unwrap();
    let all = source
        .read_tail(TailLimits {
            turns: usize::MAX,
            turn_chars: usize::MAX - 1,
            line_bytes: usize::MAX,
        })
        .unwrap();
    assert_eq!((all.entries, all.total), (p.prose("s-p").unwrap(), 3));
    let two = TailLimits {
        turns: 2,
        turn_chars: 3,
        line_bytes: 1 << 20,
    };
    let tail = source.read_tail(two).unwrap();
    let texts: Vec<&str> = tail.entries.iter().map(|e| e.text.as_str()).collect();
    assert_eq!((texts, tail.total), (vec!["seco", "thir"], 3));
}

/// A FIFO where a transcript, live file or desktop record should be is skipped, not read (a read
/// would block until something writes to it).
#[test]
fn fifos_are_skipped_not_read() {
    let procs = Procs::start();
    let home = Home::new("fifo");
    let h = home.0.clone();
    let rec = h.join("Library/Application Support/Claude/claude-code-sessions/a/o");
    let sessions = h.join(".claude/sessions");
    let projects = h.join(".claude/projects/-p");
    for d in [&rec, &sessions, &projects] {
        fs::create_dir_all(d).unwrap();
    }
    let good = "{\"type\": \"user\", \"timestamp\": \"2026-10-01T12:00:00.000Z\", \
                \"message\": {\"role\": \"user\", \"content\": \"hello\"}}\n";
    fs::write(projects.join("s-good.jsonl"), good).unwrap();
    for f in [
        projects.join("s-fifo.jsonl"),
        sessions.join(format!("{}.json", procs.live.id())),
        rec.join("local_f.json"),
    ] {
        let ok = Command::new("mkfifo").arg(&f).status().unwrap().success();
        assert!(ok, "mkfifo");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut p = ClaudeCode::new(&config(&Value::Null, &h));
        let delta = p.index(Scan::Changed).unwrap();
        let live = p.live(&native(), &[]).unwrap();
        let prose = p.prose("s-fifo").unwrap();
        let ids: Vec<String> = delta.sessions.iter().map(|s| s.id.clone()).collect();
        tx.send((ids, live.len(), prose.len())).unwrap();
    });
    let got = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .expect("a read blocked on a FIFO");
    assert_eq!(got, (vec!["s-good".to_owned()], 0, 0));
}

/// The native platform with an empty process table: owners resolve to no running instance, so
/// nothing on this machine leaks into the rows.
struct NoProcs(NativePlatform);

impl Platform for NoProcs {
    fn is_alive(&self, pid: u32) -> bool {
        self.0.is_alive(pid)
    }
    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        self.0.start_time(pid)
    }
    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        Some(Vec::new())
    }
    fn parent_pid(&self, pid: u32) -> Option<u32> {
        self.0.parent_pid(pid)
    }
    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        self.0.arguments(pid)
    }
    fn exe(&self, pid: u32) -> Option<ProcPath> {
        self.0.exe(pid)
    }
    fn cwd(&self, pid: u32) -> Option<ProcPath> {
        self.0.cwd(pid)
    }
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        self.0.open_files(pid)
    }
}

fn validator(path: &Path, root: Option<&str>) -> jsonschema::Validator {
    let mut schema: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    if let Some(r) = root {
        schema["$ref"] = Value::String(format!("#/$defs/{r}"));
    }
    jsonschema::validator_for(&schema).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn schema_errors(v: &jsonschema::Validator, instance: &Value, what: &str, errs: &mut Vec<String>) {
    for e in v.iter_errors(instance) {
        errs.push(format!("{what} at {}: {e}", e.instance_path()));
    }
}

/// A snapshot row in Session v1's shape: `account` is the account-id folder there, and the keys
/// Switchyard adds are dropped (the schema's documented differences 2, 3 and 7).
fn as_session_v1(row: &Value) -> Value {
    let mut v = row.clone();
    let o = v.as_object_mut().unwrap();
    let account_id = o.remove("account_id").unwrap();
    o.insert("account".into(), account_id);
    for k in [
        "provider",
        "machine",
        "class",
        "needs_action_text",
        "open_via",
        "archivable",
        "dormant_eligible",
        "instance_tag",
        "account_tag",
        "parent_id",
    ] {
        o.remove(k);
    }
    v
}

/// `switchyard --once --json` and `--once --full` over every reader and divergence case: the
/// snapshot validates against the successor schema (crates/core/schema/snapshot.v2.json), and each
/// row, mapped back per its documented differences, against ccsession's Session v1.
#[test]
fn snapshot_rows_match_the_successor_schema() {
    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let snapshot_schema = validator(&core.join("schema/snapshot.v2.json"), None);
    let v1 = fixtures().join("schema/session.v1.json");
    let v1_session = validator(&v1, None);
    let v1_live = validator(&v1, Some("live"));

    let procs = Procs::start();
    let mut errs = Vec::new();
    let (mut cases, mut rows, mut live_rows, mut desktop) = (0, 0, 0, 0);
    for path in case_files("reader")
        .into_iter()
        .chain(case_files("divergences"))
    {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let home = Home::new("schema");
        let text = procs.fill(&fs::read_to_string(&path).unwrap(), &home.0);
        let value: Value = serde_json::from_str(&text).unwrap();
        lay_out(&pyjson::loads(&text).unwrap(), &home.0);

        let mut engine = Engine::new(&config(&value, &home.0), NoProcs(native()));
        engine.set_inline_index(true);
        let primed = serde_json::to_value(&*engine.prime(Instant::now())).unwrap();
        engine.index_now(Instant::now()).unwrap();
        let full = serde_json::to_value(&*engine.snapshot()).unwrap();
        assert!(engine.errors().is_empty(), "{name}: {:?}", engine.errors());

        for (step, snap) in [("once", &primed), ("full", &full)] {
            let what = format!("{name} --{step}");
            schema_errors(&snapshot_schema, snap, &what, &mut errs);
            let live = snap["live"].as_array().unwrap();
            let envelope = serde_json::json!({
                "machine": "host",
                "now": snap["at"],
                "sessions": live.iter().map(as_session_v1).collect::<Vec<_>>(),
            });
            schema_errors(&v1_live, &envelope, &format!("{what} v1 live"), &mut errs);
            for r in snap["sessions"].as_array().unwrap() {
                schema_errors(
                    &v1_session,
                    &as_session_v1(r),
                    &format!("{what} v1"),
                    &mut errs,
                );
            }
        }
        let sessions = full["sessions"].as_array().unwrap();
        cases += 1;
        rows += sessions.len();
        live_rows += full["live"].as_array().unwrap().len();
        desktop += sessions.iter().filter(|r| r["kind"] != "cli").count();
    }
    println!("schema: {cases} cases, {rows} rows ({live_rows} live, {desktop} desktop)");
    assert!(errs.is_empty(), "{}", errs.join("\n"));
    assert_eq!(cases, 29);
    assert!(rows > 0 && live_rows > 0 && desktop > 0);

    // The schemas reject what they should (not vacuous through an unresolved $ref).
    let row = serde_json::json!({
        "id": "s", "provider": "claude_code", "machine": "host", "account": "cli",
        "instance": null, "account_id": null, "kind": "cli", "class": "personal", "tooling": false,
        "project": null, "project_source": "none", "cwd": null, "branch": null, "title": null,
        "summary": null, "needs_user": null, "needs_action_text": null, "first_prompt": null, "last_prompt": null,
        "last_reply": null, "created": null, "last": null, "last_message": null, "turns": 0,
        "archived": false, "dormant": false, "outcome": "ok", "error_kind": null, "api_status": null,
        "resets_at": null, "prs": [], "pr_finished": null, "host_session_id": null, "entrypoint": null, "pid": null,
        "started": null, "status_since": null, "waiting_for": null, "status": null, "owner": null
    });
    // v2's keys (one json! call can't hold them all).
    let mut row = row;
    for (k, v) in [
        ("open_via", Value::from("terminal")),
        ("archivable", Value::from(false)),
        ("dormant_eligible", Value::from(false)),
        ("instance_tag", Value::Null),
        ("account_tag", Value::Null),
        ("parent_id", Value::Null),
    ] {
        row.as_object_mut().unwrap().insert(k.into(), v);
    }
    let snap = |r: Value| serde_json::json!({ "at": 1, "live": [], "sessions": [r] });
    assert!(snapshot_schema.is_valid(&snap(row.clone())));
    for (key, bad) in [
        ("extra", Value::from(1)),
        ("open_via", Value::from("desktop")),
        ("provider", Value::from("Not-An-Id")),
        ("kind", Value::from("code")),
        ("pid", Value::from(7)),
        ("account", Value::Null),
        ("needs_action_text", Value::from("")),
        ("parent_id", Value::from("")),
        ("last_message", Value::from("soon")),
    ] {
        let mut r = row.clone();
        r[key] = bad;
        assert!(!snapshot_schema.is_valid(&snap(r)), "{key}");
    }
    let mut r = as_session_v1(&row);
    r["kind"] = Value::from("code");
    assert!(!v1_session.is_valid(&r));
}
