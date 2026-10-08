//! Runs the Claude reader fixtures (tests/fixtures/claude, see its README) through the Claude Code
//! provider: every `reader/` case, the `steps` of `transcript-scan-stale` on one incremental
//! provider, and every `divergences/` case.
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
use switchyard_core::model::{Config, LiveStatus, Paths, Session};
use switchyard_core::platform::{NativePlatform, Platform, ProcInfo, ProcPath, ProcStart, native};
use switchyard_core::providers::claude_code::pyjson::{self, Json};
use switchyard_core::providers::claude_code::{ClaudeCode, same_session};
use switchyard_core::providers::{Scan, SessionProvider};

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

/// The one machine-dependent value: a clipped string with the case home in it. The expectation
/// was clipped with the generator's home, whose length differs from this one, so the cut falls
/// elsewhere. Same text up to the shorter cut, and this one clipped at the field's length.
fn same_clipped(key: &str, a: &Value, e: &Value, home: &str) -> bool {
    let (Some(a), Some(e)) = (a.as_str(), e.as_str()) else {
        return false;
    };
    let limit = match key {
        "title" => 120,
        "first_prompt" | "last_prompt" | "last_reply" => 280,
        _ => return false,
    };
    let (Some(a), Some(e)) = (a.strip_suffix('\u{2026}'), e.strip_suffix('\u{2026}')) else {
        return false;
    };
    a.contains(home) && a.chars().count() == limit - 1 && (a.starts_with(e) || e.starts_with(a))
}

/// Exact id sets, then each expected row on its own keys. Mismatches go to `errs`.
fn compare(
    what: &str,
    expected: Option<&Value>,
    actual: &BTreeMap<String, Value>,
    home: &Path,
    errs: &mut Vec<String>,
) {
    let home = home.to_str().unwrap();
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
                Some(av) if same_value(av, ev) || same_clipped(k, av, ev, home) => {}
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
    compare("live", expect.get("live"), &live_rows, &home.0, &mut errs);
    compare(
        "sessions",
        expect.get("sessions"),
        &sessions,
        &home.0,
        &mut errs,
    );
    errs
}

/// `transcript-scan-stale`'s steps on one incremental provider (the generator's `run_steps`).
fn run_steps(path: &Path, procs: &Procs) -> (usize, Vec<String>) {
    let home = Home::new("steps");
    let text = procs.fill(&fs::read_to_string(path).unwrap(), &home.0);
    let case = pyjson::loads(&text).expect("case parses");
    let value: Value = serde_json::from_str(&text).unwrap();
    lay_out(&case, &home.0);

    let mut p = ClaudeCode::new(&config(&value, &home.0));
    assert!(p.index(Scan::Changed).expect("prime").full);
    let Some(Json::Arr(steps)) = case.get("steps") else {
        return (0, Vec::new());
    };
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
        if delta.full || !delta.removed.is_empty() {
            errs.push(format!(
                "{what}: full {} removed {:?}",
                delta.full, delta.removed
            ));
        }
        let rows: BTreeMap<String, Value> = delta
            .sessions
            .iter()
            .map(|s| (s.id.clone(), row(&p, s, None)))
            .collect();
        compare(
            &what,
            sv["expect"].get("sessions"),
            &rows,
            &home.0,
            &mut errs,
        );
    }
    (steps.len(), errs)
}

fn run_folder(sub: &str) -> usize {
    let procs = Procs::start();
    let mut failed = Vec::new();
    let files = case_files(sub);
    for path in &files {
        let errs = run_case(path, &procs);
        if !errs.is_empty() {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            failed.push(format!("{name}:\n  {}", errs.join("\n  ")));
        }
    }
    println!(
        "{sub}: {} of {} cases pass",
        files.len() - failed.len(),
        files.len()
    );
    assert!(failed.is_empty(), "{}", failed.join("\n"));
    files.len()
}

#[test]
fn reader_cases_match_ccsession() {
    assert_eq!(run_folder("reader"), 24);
}

#[test]
fn divergence_cases_match_switchyard() {
    assert_eq!(run_folder("divergences"), 1);
}

#[test]
fn transcript_scan_steps_match_ccsession() {
    let procs = Procs::start();
    let path = fixtures().join("reader/transcript-scan-stale.json");
    let (n, errs) = run_steps(&path, &procs);
    println!("transcript-scan-stale: {n} steps");
    assert!(n > 0, "no steps");
    assert!(errs.is_empty(), "{}", errs.join("\n"));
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
    assert!(st.bad_lines >= 3, "{st:?}");
    assert_eq!(p.prose("s-bad").unwrap().len(), 1);
    assert!(p.prose("s-binary").unwrap().is_empty());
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
/// Switchyard adds are dropped (the schema's documented differences 2 and 3).
fn as_session_v1(row: &Value) -> Value {
    let mut v = row.clone();
    let o = v.as_object_mut().unwrap();
    let account_id = o.remove("account_id").unwrap();
    o.insert("account".into(), account_id);
    for k in ["provider", "machine", "class"] {
        o.remove(k);
    }
    v
}

/// `switchyard --once --json` and `--once --full` over every reader and divergence case: the
/// snapshot validates against the successor schema (crates/core/schema/snapshot.v1.json), and each
/// row, mapped back per its documented differences, against ccsession's Session v1.
#[test]
fn snapshot_rows_match_the_successor_schema() {
    let core = Path::new(env!("CARGO_MANIFEST_DIR"));
    let snapshot_schema = validator(&core.join("schema/snapshot.v1.json"), None);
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
        engine.index_now(Instant::now());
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
    assert_eq!(cases, 25);
    assert!(rows > 0 && live_rows > 0 && desktop > 0);

    // The schemas reject what they should (not vacuous through an unresolved $ref).
    let row = serde_json::json!({
        "id": "s", "provider": "claude_code", "machine": "host", "account": "cli",
        "instance": null, "account_id": null, "kind": "cli", "class": "personal",
        "project": null, "project_source": "none", "cwd": null, "branch": null, "title": null,
        "summary": null, "needs_user": null, "first_prompt": null, "last_prompt": null,
        "last_reply": null, "created": null, "last": null, "turns": 0, "archived": false,
        "dormant": false, "outcome": "ok", "error_kind": null, "api_status": null,
        "resets_at": null, "prs": [], "host_session_id": null, "entrypoint": null, "pid": null,
        "started": null, "status_since": null, "waiting_for": null, "status": null, "owner": null
    });
    let snap = |r: Value| serde_json::json!({ "at": 1, "live": [], "sessions": [r] });
    assert!(snapshot_schema.is_valid(&snap(row.clone())));
    for (key, bad) in [
        ("extra", Value::from(1)),
        ("kind", Value::from("code")),
        ("pid", Value::from(7)),
        ("account", Value::Null),
    ] {
        let mut r = row.clone();
        r[key] = bad;
        assert!(!snapshot_schema.is_valid(&snap(r)), "{key}");
    }
    let mut r = as_session_v1(&row);
    r["kind"] = Value::from("code");
    assert!(!v1_session.is_valid(&r));
}
