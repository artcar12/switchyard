//! The opencode provider against phase 0 R1's fixtures (tests/fixtures/opencode, copied from
//! `spikes/r1-formats/fixtures/opencode`, scrubbed throwaway sessions; format in R1 opencode.md
//! §7). Each `X.sql` is a store (real DDL, rows with `{{CWD}}`, `{{CWD_REL}}`, `{{HOME}}`,
//! `{{HOME_REL}}`, `{{USER}}` placeholders); each `X.expected.json` lists cases: the owning
//! process's start (or null), `now`, optional `opencode.log` lines, and the expected status.
//!
//! - `status_rules_match_r1`: every case through `opencode::status`, as R1's reference does.
//! - `extra_rules`: shapes R1 lists as fixture gaps (§8), built from the fixtures by SQL.
//! - `live_rows_from_real_processes`: every live case through the provider's `live()`, against a
//!   store file on disk and a real `sleep` child standing in for the opencode process (its argv as
//!   the process table row reports it is replaced by opencode's; pid, start time and cwd are the
//!   child's own). The store's times are shifted so the case's process start is the child's.
//! - process matching, summary-run exclusion (also end to end: a summary run of a fake opencode),
//!   the read-only open, and the engine.

use std::collections::HashMap;
use std::fs;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::Instant;

use rusqlite::Connection;
use serde_json::Value;
use switchyard_core::engine::Engine;
use switchyard_core::model::{Config, LiveStatus, Outcome, Paths};
use switchyard_core::platform::{NativePlatform, Platform, ProcInfo, ProcPath, ProcStart, native};
use switchyard_core::providers::opencode::{self, LogTail, Opencode};
use switchyard_core::providers::{self, Scan, SessionProvider, TailLimits};

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode")
}

/// The fixture names (`X` of `X.expected.json`).
fn names() -> Vec<String> {
    let mut out: Vec<String> = fs::read_dir(fixtures())
        .unwrap()
        .filter_map(|e| {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            name.strip_suffix(".expected.json").map(str::to_owned)
        })
        .collect();
    out.sort();
    out
}

fn expected(name: &str) -> Value {
    let p = fixtures().join(format!("{name}.expected.json"));
    serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap()
}

/// The fixture's SQL with its placeholders filled.
fn sql(name: &str, cwd: &str, home: &str) -> String {
    let text = fs::read_to_string(fixtures().join(format!("{name}.sql"))).unwrap();
    text.replace("{{CWD_REL}}", cwd.trim_start_matches('/'))
        .replace("{{CWD}}", cwd)
        .replace("{{HOME_REL}}", home.trim_start_matches('/'))
        .replace("{{HOME}}", home)
        .replace("{{USER}}", "dev")
}

fn memory(name: &str) -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&sql(name, "/tmp/oc-fixture", "/home/dev"))
        .unwrap();
    conn
}

fn log_lines(case: &Value) -> Vec<String> {
    case.get("log")
        .and_then(Value::as_array)
        .map(|l| l.iter().map(|v| v.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default()
}

/// Every key of `want` is in `got` with the same value.
fn matches(got: &Value, want: &Value) -> bool {
    want.as_object()
        .unwrap()
        .iter()
        .all(|(k, v)| got.get(k) == Some(v))
}

#[test]
fn status_rules_match_r1() {
    let mut ran = 0;
    let mut bad = Vec::new();
    for name in names() {
        let exp = expected(&name);
        let conn = memory(&name);
        let sid = exp["session"].as_str().unwrap();
        for case in exp["cases"].as_array().unwrap() {
            let start = case["process"].get("start_ms").and_then(Value::as_i64);
            let now = case
                .get("now_ms")
                .unwrap_or(&exp["now_ms"])
                .as_i64()
                .unwrap();
            let lines = log_lines(case);
            let mut log = LogTail::lines(lines.iter().map(String::as_str));
            let got = opencode::status(&conn, sid, start, now, &mut log)
                .unwrap()
                .unwrap()
                .to_json();
            ran += 1;
            if !matches(&got, &case["expect"]) {
                bad.push(format!(
                    "{name} | {} | got {got} | want {}",
                    case["name"], case["expect"]
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert_eq!(ran, 31, "case count");
}

/// The last message of `sid`.
fn last_msg(conn: &Connection, sid: &str) -> (String, i64) {
    conn.query_row(
        "SELECT id, time_created FROM message WHERE session_id = ?1 \
         ORDER BY time_created DESC, id DESC LIMIT 1",
        [sid],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .unwrap()
}

fn verdict(conn: &Connection, sid: &str, start: Option<i64>, now: i64) -> Value {
    opencode::status(conn, sid, start, now, &mut LogTail::default())
        .unwrap()
        .unwrap()
        .to_json()
}

#[test]
fn extra_rules() {
    // Archived (R1 §2 `time_archived`).
    let conn = memory("subagent-idle");
    let sid = "ses_ee82371d3ffec3lvOngDfAeHEq";
    conn.execute("UPDATE session SET time_archived = 1 WHERE id = ?1", [sid])
        .unwrap();
    assert_eq!(verdict(&conn, sid, Some(0), 1)["status"], "archived");

    // Compaction running: busy, whatever the parts say.
    let conn = memory("waiting-permission");
    let sid = "ses_ee8332ecbffeu076APcF1p0Qhk";
    let (_, created) = last_msg(&conn, sid);
    conn.execute(
        "UPDATE session SET time_compacting = 1 WHERE id = ?1",
        [sid],
    )
    .unwrap();
    assert_eq!(
        verdict(&conn, sid, Some(created), created + 60_000)["status"],
        "busy"
    );

    // finish = tool-calls, nothing rejected: busy inside the loop gap, then idle (stopped).
    let conn = memory("bash-executing");
    let sid = "ses_ee7fff2b7ffec3KUxgT7CMk3D0";
    let (mid, created) = last_msg(&conn, sid);
    let done = created + 10_000;
    conn.execute(
        "UPDATE message SET data = json_set(data, '$.time.completed', ?2, '$.finish', \
         'tool-calls') WHERE id = ?1",
        rusqlite::params![mid, done],
    )
    .unwrap();
    conn.execute(
        "UPDATE part SET data = json_set(data, '$.state.status', 'completed') \
         WHERE message_id = ?1 AND json_extract(data, '$.type') = 'tool'",
        [&mid],
    )
    .unwrap();
    assert_eq!(
        verdict(&conn, sid, Some(created), done + 1_000)["status"],
        "busy"
    );
    let late = verdict(&conn, sid, Some(created), done + 6_000);
    assert_eq!(
        (&late["status"], &late["outcome"]),
        (&"idle".into(), &"stopped".into())
    );
    assert_eq!(
        verdict(&conn, sid, None, done + 1_000)["outcome"],
        "stopped"
    );

    // A sub-agent waiting for permission makes its parent wait (R1 §4 step 3.4).
    let conn = memory("subagent-idle");
    let parent = "ses_ee82371d3ffec3lvOngDfAeHEq";
    let child = "ses_ee82335e5ffeRnKNOXpYdS0yPZ";
    let (pmid, pcreated) = last_msg(&conn, parent);
    let (cmid, ccreated) = last_msg(&conn, child);
    for mid in [&pmid, &cmid] {
        conn.execute(
            "UPDATE message SET data = json_remove(data, '$.time.completed', '$.finish') \
             WHERE id = ?1",
            [mid],
        )
        .unwrap();
    }
    let t = pcreated + 5_000;
    let part = format!(
        r#"{{"type":"tool","tool":"bash","callID":"call_x","state":{{"status":"running","input":{{"command":"true"}},"time":{{"start":{t}}}}}}}"#
    );
    conn.execute(
        "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
         VALUES ('prt_zzzzzzzzzzzzzzzzzzzzzzzzzz', ?1, ?2, ?3, ?3, ?4)",
        rusqlite::params![cmid, child, t, part],
    )
    .unwrap();
    let v = verdict(&conn, parent, Some(ccreated.min(pcreated)), t + 3_000);
    assert_eq!(
        (&v["status"], &v["waiting_for"]),
        (&"waiting".into(), &"permission".into())
    );
    // Not live: the dead turn is idle.
    assert_eq!(
        verdict(&conn, parent, None, t + 3_000)["outcome"],
        "interrupted"
    );

    // plan_exit asks like question.
    let conn = memory("question-waiting");
    let sid = "ses_ee7fff2b7ffec3KUxgT7CMk3D0";
    conn.execute(
        "UPDATE part SET data = json_set(data, '$.tool', 'plan_exit') \
         WHERE json_extract(data, '$.tool') = 'question'",
        [],
    )
    .unwrap();
    let exp = expected("question-waiting");
    let case = &exp["cases"][0];
    let v = verdict(
        &conn,
        sid,
        case["process"]["start_ms"].as_i64(),
        exp["now_ms"].as_i64().unwrap(),
    );
    assert_eq!(v["waiting_for"], "question");
}

// ---------------------------------------------------------------- real processes

/// A temp dir, removed on drop.
struct Tmp(PathBuf);

impl Tmp {
    fn new(tag: &str) -> Tmp {
        let dir = std::env::temp_dir().join(format!("switchyard-oc-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Tmp(dir)
    }
}

impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// A `sleep 60` child in `cwd` run as `opencode` (argv[0]), so the process table reads its cwd
/// (`platform::AGENT_NAMES`); killed and reaped on drop.
struct Sleeper(Child);

impl Sleeper {
    fn spawn(cwd: &Path) -> Sleeper {
        let child = Command::new("sleep")
            .arg0("opencode")
            .arg("60")
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        // Wait for the exec to finish, so the table shows `sleep`'s own row.
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while native()
            .arguments(child.id())
            .and_then(|a| a.last().cloned())
            .as_deref()
            != Some("60")
            && Instant::now() < deadline
        {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        Sleeper(child)
    }

    fn pid(&self) -> u32 {
        self.0.id()
    }

    /// The child's process-table row, with opencode's argv in place of its own.
    fn row(&self, args: &[&str]) -> ProcInfo {
        let mut row = native()
            .process_table()
            .unwrap()
            .into_iter()
            .find(|r| r.pid == self.pid())
            .expect("child row");
        row.args = args.iter().map(|a| a.to_string()).collect();
        row
    }
}

impl Drop for Sleeper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The native platform with each pid's start time read once: Linux's epoch estimate is
/// recomputed from `btime` on every read and can move by a second, which would move the cases
/// set 0.5 s from the stale guard's edge.
struct Steady {
    native: NativePlatform,
    starts: Mutex<HashMap<u32, Option<ProcStart>>>,
    /// Rows `process_table` reports with other argv (the engine test).
    argv: HashMap<u32, Vec<String>>,
}

impl Steady {
    fn new() -> Steady {
        Steady {
            native: native(),
            starts: Mutex::new(HashMap::new()),
            argv: HashMap::new(),
        }
    }
}

impl Platform for Steady {
    fn is_alive(&self, pid: u32) -> bool {
        self.native.is_alive(pid)
    }
    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        *self
            .starts
            .lock()
            .unwrap()
            .entry(pid)
            .or_insert_with(|| self.native.start_time(pid))
    }
    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        let mut t = self.native.process_table()?;
        for r in &mut t {
            if let Some(a) = self.argv.get(&r.pid) {
                r.args.clone_from(a);
            }
        }
        Some(t)
    }
    fn parent_pid(&self, pid: u32) -> Option<u32> {
        self.native.parent_pid(pid)
    }
    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        self.native.arguments(pid)
    }
    fn exe(&self, pid: u32) -> Option<ProcPath> {
        self.native.exe(pid)
    }
    fn cwd(&self, pid: u32) -> Option<ProcPath> {
        self.native.cwd(pid)
    }
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        self.native.open_files(pid)
    }
}

/// A home with an opencode store, a project dir and a summary dir.
struct Home {
    tmp: Tmp,
    cfg: Config,
    /// The project dir as the store writes it (not canonical on macOS: `/var` → `/private/var`).
    cwd: PathBuf,
    /// The writer, holding `-wal` open as opencode does.
    writer: Option<Connection>,
}

impl Home {
    fn new(tag: &str) -> Home {
        let tmp = Tmp::new(tag);
        let mut cfg = Config::defaults(&Paths {
            home: tmp.0.clone(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        cfg.summary_dir = tmp.0.join("summaries");
        let cwd = tmp.0.join("Projects/oc-proj");
        fs::create_dir_all(&cwd).unwrap();
        fs::create_dir_all(&cfg.summary_dir).unwrap();
        fs::create_dir_all(cfg.opencode_dir.join("log")).unwrap();
        Home {
            tmp,
            cfg,
            cwd,
            writer: None,
        }
    }

    fn db(&self) -> PathBuf {
        self.cfg.opencode_dir.join(opencode::DB_FILE)
    }

    /// Write fixture `name` as the store, every time shifted by `shift` ms, in WAL mode with the
    /// writer kept open.
    fn store(&mut self, name: &str, shift: i64) {
        self.writer = None;
        for suffix in ["", "-wal", "-shm"] {
            let mut p = self.db().into_os_string();
            p.push(suffix);
            let _ = fs::remove_file(p);
        }
        let conn = Connection::open(self.db()).unwrap();
        conn.pragma_update(None, "journal_mode", "wal").unwrap();
        let home = self.tmp.0.to_string_lossy().into_owned();
        conn.execute_batch(&sql(name, &self.cwd.to_string_lossy(), &home))
            .unwrap();
        shift_times(&conn, shift);
        self.writer = Some(conn);
    }

    fn log(&self, lines: &[String], shift: i64) {
        let text: String = lines.iter().map(|l| shift_line(l, shift) + "\n").collect();
        fs::write(self.cfg.opencode_dir.join(opencode::LOG_FILE), text).unwrap();
    }
}

fn shift_times(conn: &Connection, shift: i64) {
    for (table, cols) in [
        (
            "session",
            &[
                "time_created",
                "time_updated",
                "time_compacting",
                "time_archived",
            ][..],
        ),
        ("message", &["time_created", "time_updated"][..]),
        ("part", &["time_created", "time_updated"][..]),
    ] {
        for c in cols {
            conn.execute(&format!("UPDATE {table} SET {c} = {c} + ?1"), [shift])
                .unwrap();
        }
    }
    for (table, path) in [
        ("message", "$.time.created"),
        ("message", "$.time.completed"),
        ("part", "$.state.time.start"),
        ("part", "$.state.time.end"),
        ("part", "$.time.start"),
        ("part", "$.time.end"),
    ] {
        conn.execute(
            &format!(
                "UPDATE {table} SET data = json_set(data, '{path}', \
                 json_extract(data, '{path}') + ?1) \
                 WHERE json_type(data, '{path}') IN ('integer', 'real')"
            ),
            [shift],
        )
        .unwrap();
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// `timestamp=<ISO ms>` moved by `shift` ms.
fn shift_line(line: &str, shift: i64) -> String {
    let (head, rest) = line.split_once(' ').unwrap();
    let ts = head.strip_prefix("timestamp=").unwrap();
    let n = |a: usize, b: usize| ts[a..b].parse::<i64>().unwrap();
    let ms = (days_from_civil(n(0, 4), n(5, 7), n(8, 10)) * 86_400
        + n(11, 13) * 3600
        + n(14, 16) * 60
        + n(17, 19))
        * 1000
        + n(20, 23)
        + shift;
    let (days, rem) = (ms.div_euclid(86_400_000), ms.rem_euclid(86_400_000));
    let (y, m, d) = civil_from_days(days);
    format!(
        "timestamp={y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z {rest}",
        rem / 3_600_000,
        rem / 60_000 % 60,
        rem / 1000 % 60,
        rem % 1000
    )
}

#[test]
fn log_lines_shift() {
    assert_eq!(
        shift_line(
            "timestamp=2026-10-07T20:16:02.497Z x=1",
            3_600_000 * 24 + 503
        ),
        "timestamp=2026-10-08T20:16:03.000Z x=1"
    );
}

fn status_of(name: &str) -> LiveStatus {
    match name {
        "waiting" => LiveStatus::Waiting,
        "busy" => LiveStatus::Busy,
        "idle" | "archived" => LiveStatus::Idle,
        "error" => LiveStatus::Error,
        other => panic!("status {other}"),
    }
}

#[test]
fn live_rows_from_real_processes() {
    let mut home = Home::new("live");
    let kid = Sleeper::spawn(&home.cwd);
    let platform = Steady::new();
    let start = platform
        .start_time(kid.pid())
        .and_then(|s| s.epoch_ms)
        .unwrap();
    let mut ran = 0;
    let mut bad = Vec::new();
    for name in names() {
        let exp = expected(&name);
        let sid = exp["session"].as_str().unwrap();
        for case in exp["cases"].as_array().unwrap() {
            let what = format!("{name} | {}", case["name"]);
            let Some(case_start) = case["process"].get("start_ms").and_then(Value::as_i64) else {
                continue;
            };
            let shift = start - case_start;
            let now = case
                .get("now_ms")
                .unwrap_or(&exp["now_ms"])
                .as_i64()
                .unwrap()
                + shift;
            home.store(&name, shift);
            home.log(&log_lines(case), shift);
            let mut p = Opencode::new(&home.cfg);
            p.index(Scan::Changed).unwrap();
            let row = kid.row(&["opencode", "-s", sid]);
            let live = p.live_at(&platform, &[row], now).unwrap();
            ran += 1;
            let want = &case["expect"];
            let [l] = &live[..] else {
                bad.push(format!("{what}: {} live rows", live.len()));
                continue;
            };
            let s = &l.session;
            let ok = s.id == sid
                && s.provider == switchyard_core::providers::opencode::ID
                && s.pid == Some(kid.pid())
                && s.started == Some(start)
                && s.status_since.is_some_and(|t| t <= now)
                && l.status == status_of(want["status"].as_str().unwrap())
                && s.waiting_for.as_deref() == want.get("waiting_for").and_then(Value::as_str)
                && (l.status != LiveStatus::Error
                    || (s.api_status == want["detail"]["statusCode"].as_u64().map(|c| c as u16)
                        && s.error_kind.as_deref() == want["detail"]["name"].as_str()));
            if !ok {
                bad.push(format!("{what}: got {:?} {:?} | want {want}", l.status, s));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert_eq!(ran, 19, "live case count");
}

/// The index rows: one per top-level session, with the not-live outcome.
#[test]
fn index_rows_follow_the_store() {
    let mut home = Home::new("index");
    let mut bad = Vec::new();
    for name in names() {
        let exp = expected(&name);
        let sid = exp["session"].as_str().unwrap();
        home.store(&name, 0);
        let mut p = Opencode::new(&home.cfg);
        let d = p.index(Scan::Changed).unwrap();
        assert!(d.full);
        let Some(s) = d.sessions.iter().find(|s| s.id == sid) else {
            bad.push(format!("{name}: no row"));
            continue;
        };
        let dead = exp["cases"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["process"].is_null())
            .unwrap();
        let want = match dead["expect"].get("outcome").and_then(Value::as_str) {
            Some("error") => Outcome::Error,
            Some("interrupted") => Outcome::Interrupted,
            _ => s.outcome,
        };
        // The user-shell sessions hold only a user-typed `!cmd`: a synthetic marker, no prose.
        let shell_only = name.starts_with("user-shell");
        let cwd = home.cwd.to_string_lossy();
        if s.outcome != want
            || s.cwd.as_deref() != Some(&*cwd)
            || s.project.as_deref() != Some("oc-proj")
            || s.first_prompt.is_none() != shell_only
            || s.turns == 0
            || s.pid.is_some()
        {
            bad.push(format!("{name}: {s:?}"));
        }
        // Last message: when the newest message finished (its completion, else its creation).
        let (newest, began): (i64, i64) = home
            .writer
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT max(coalesce(nullif(json_extract(data, '$.time.completed'), 0), \
                     json_extract(data, '$.time.created'), time_created)), \
                 max(coalesce(json_extract(data, '$.time.created'), time_created)) \
                 FROM message WHERE session_id = ?1",
                [sid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        if s.last_message != Some(newest) {
            bad.push(format!(
                "{name}: last_message {:?}, expected {newest}",
                s.last_message
            ));
        }
        // Last prompt: the newest user message with text of its own (SY-42's hold clear); a
        // user-typed `!cmd` (synthetic text only) is none.
        let prompt: Option<i64> = home
            .writer
            .as_ref()
            .unwrap()
            .query_row(
                "SELECT max(coalesce(json_extract(m.data, '$.time.created'), m.time_created)) \
                 FROM message m WHERE m.session_id = ?1 AND json_extract(m.data, '$.role') = 'user' \
                 AND EXISTS (SELECT 1 FROM part p WHERE p.message_id = m.id \
                   AND json_extract(p.data, '$.type') = 'text' \
                   AND trim(json_extract(p.data, '$.text')) <> '' \
                   AND NOT coalesce(json_extract(p.data, '$.synthetic'), 0))",
                [sid],
                |r| r.get(0),
            )
            .unwrap();
        if s.last_prompt_at != prompt || prompt.is_none() != shell_only {
            bad.push(format!(
                "{name}: last_prompt_at {:?}, expected {prompt:?}",
                s.last_prompt_at
            ));
        }
        // A finished reply: its end, not its start (the user shell ran 20 s).
        if name == "user-shell-done" && newest - began < 20_000 {
            bad.push(format!("{name}: reply end {newest}, began {began}"));
        }
        // Sub-agent sessions are not rows.
        if d.sessions.len() != 1 {
            bad.push(format!("{name}: {} rows", d.sessions.len()));
        }
        // Nothing changed: nothing read.
        let again = p.index(Scan::Changed).unwrap();
        assert!(!again.full && again.sessions.is_empty() && again.removed.is_empty());
        assert_eq!(
            p.prose(sid).unwrap().is_empty(),
            shell_only,
            "{name}: prose"
        );
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));

    // A change moves the cursor; a deleted session is removed. A rename moves the row's
    // `time_updated` (`last`) but not the last message.
    home.store("waiting-permission", 0);
    let mut p = Opencode::new(&home.cfg);
    let before = p.index(Scan::Changed).unwrap().sessions[0].clone();
    let sid = "ses_ee8332ecbffeu076APcF1p0Qhk";
    let w = home.writer.as_ref().unwrap();
    w.execute(
        "UPDATE session SET title = 'Renamed', time_updated = time_updated + 3600000 \
         WHERE id = ?1",
        [sid],
    )
    .unwrap();
    w.execute(
        "UPDATE event_sequence SET seq = seq + 1 WHERE aggregate_id = ?1",
        [sid],
    )
    .unwrap();
    let d = p.index(Scan::Changed).unwrap();
    assert_eq!(d.sessions.len(), 1);
    assert_eq!(d.sessions[0].title.as_deref(), Some("Renamed"));
    assert_eq!(d.sessions[0].last, before.last.map(|t| t + 3_600_000));
    assert!(before.last_message.is_some());
    assert_eq!(d.sessions[0].last_message, before.last_message);
    // The newest message completing moves the last message to its end; a completion of 0 is
    // none, and the message counts from its creation again.
    let (msg, created): (String, i64) = w
        .query_row(
            "SELECT id, coalesce(json_extract(data, '$.time.created'), time_created) \
             FROM message WHERE session_id = ?1 ORDER BY time_created DESC, id DESC LIMIT 1",
            [sid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let mut complete = |at: i64| {
        w.execute(
            "UPDATE message SET data = json_set(data, '$.time.completed', ?2) WHERE id = ?1",
            rusqlite::params![msg, at],
        )
        .unwrap();
        w.execute(
            "UPDATE event_sequence SET seq = seq + 1 WHERE aggregate_id = ?1",
            [sid],
        )
        .unwrap();
        p.index(Scan::Changed).unwrap().sessions[0].last_message
    };
    let end = before.last_message.unwrap().max(created) + 600_000;
    assert_eq!(complete(end), Some(end));
    assert_eq!(complete(0), Some(before.last_message.unwrap().max(created)));
    // A user message opencode writes itself (a compaction's or a `!cmd` run's: synthetic text
    // only) is no prompt; one the user typed is.
    let prompt0 = before.last_prompt_at.expect("a prompt");
    let mut user_message = |n: u32, at: i64, synthetic: bool| {
        let mid = format!("msg_test{n}");
        let data = serde_json::json!({"role": "user", "time": {"created": at}}).to_string();
        w.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) \
             VALUES (?1, ?2, ?3, ?3, ?4)",
            rusqlite::params![mid, sid, at, data],
        )
        .unwrap();
        let part = serde_json::json!({"type": "text", "text": "Continue", "synthetic": synthetic});
        w.execute(
            "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
             VALUES (?1, ?2, ?3, ?4, ?4, ?5)",
            rusqlite::params![format!("prt_test{n}"), mid, sid, at, part.to_string()],
        )
        .unwrap();
        w.execute(
            "UPDATE event_sequence SET seq = seq + 1 WHERE aggregate_id = ?1",
            [sid],
        )
        .unwrap();
        p.index(Scan::Changed).unwrap().sessions[0].last_prompt_at
    };
    assert_eq!(user_message(1, end + 1_000, true), Some(prompt0));
    assert_eq!(user_message(2, end + 2_000, false), Some(end + 2_000));
    w.execute("DELETE FROM session WHERE id = ?1", [sid])
        .unwrap();
    let d = p.index(Scan::Changed).unwrap();
    assert_eq!(d.removed, [sid.to_owned()]);
    assert!(d.sessions.is_empty());
}

#[test]
fn processes_match_by_argv_and_cwd_and_skip_the_rest() {
    let mut home = Home::new("match");
    let kid = Sleeper::spawn(&home.cwd);
    let platform = Steady::new();
    let start = platform
        .start_time(kid.pid())
        .and_then(|s| s.epoch_ms)
        .unwrap();
    let exp = expected("waiting-permission");
    let case = &exp["cases"][0];
    let shift = start - case["process"]["start_ms"].as_i64().unwrap();
    let now = exp["now_ms"].as_i64().unwrap() + shift;
    home.store("waiting-permission", shift);
    let mut p = Opencode::new(&home.cfg);
    let live = |p: &mut Opencode, args: &[&str]| {
        let rows = p.live_at(&platform, &[kid.row(args)], now).unwrap();
        rows.iter().map(|l| l.status).collect::<Vec<_>>()
    };
    // By cwd (the store's path isn't canonical on macOS; the process's is), before any index.
    assert_eq!(live(&mut p, &["opencode"]), [LiveStatus::Waiting]);
    assert_eq!(
        live(&mut p, &["/opt/x/opencode.exe", "--print-logs"]),
        [LiveStatus::Waiting]
    );
    // A positional project dir, relative to the cwd.
    assert_eq!(live(&mut p, &["opencode", "."]), [LiveStatus::Waiting]);
    assert!(live(&mut p, &["opencode", "/nonexistent"]).is_empty());
    // Not session processes.
    for args in [
        &["opencode", "serve"][..],
        &["opencode", "--port", "4096", "web"],
        &["opencode", "mcp", "list"],
        &["opencode", "session", "list"],
        &["python3", "/x/opencode-mcp-server"],
        &["uv", "run", "opencode-mcp-server"],
        &["sleep", "60"],
    ] {
        assert!(live(&mut p, args).is_empty(), "{args:?}");
    }
    // A process that is gone (or another process under its pid) shows nothing.
    let mut stale = kid.row(&["opencode"]);
    stale.start = Some(ProcStart {
        epoch_ms: Some(1),
        ticks: Some(1),
    });
    assert!(p.live_at(&platform, &[stale], now).unwrap().is_empty());
}

#[test]
fn summary_runs_are_left_out() {
    let mut home = Home::new("summary");
    let summary = home.cfg.summary_dir.clone();
    // The api-error fixture is an `opencode run` session; put it in the summary dir.
    home.cwd = summary.join("run-1");
    fs::create_dir_all(&home.cwd).unwrap();
    let kid = Sleeper::spawn(&home.cwd);
    let platform = Steady::new();
    let start = platform
        .start_time(kid.pid())
        .and_then(|s| s.epoch_ms)
        .unwrap();
    let exp = expected("api-error");
    let sid = exp["session"].as_str().unwrap();
    let shift = start - exp["cases"][0]["process"]["start_ms"].as_i64().unwrap();
    home.store("api-error", shift);
    let mut p = Opencode::new(&home.cfg);
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.full && d.sessions.is_empty(), "{:?}", d.sessions);
    let now = exp["now_ms"].as_i64().unwrap() + shift;
    for args in [
        &["opencode", "run", "summarise"][..],
        &["opencode", "-s", sid],
        &["opencode"],
    ] {
        let live = p.live_at(&platform, &[kid.row(args)], now).unwrap();
        assert!(live.is_empty(), "{args:?}");
    }
    // The same session outside the summary dir is a row.
    home.writer
        .as_ref()
        .unwrap()
        .execute(
            "UPDATE session SET directory = ?1",
            [home.tmp.0.join("Projects/elsewhere").to_string_lossy()],
        )
        .unwrap();
    let d = Opencode::new(&home.cfg).index(Scan::Changed).unwrap();
    assert_eq!(d.sessions.len(), 1);
}

/// A summary run's own session, end to end (spec §2: never a user session). `Summaries` runs a
/// fake `opencode` (a `/bin/sh` script; the real one is never run) with opencode's example
/// template; while it waits, the store gets a session in the dir the fake reports as its cwd,
/// as `opencode run` would write it (the fake can't write SQLite itself). Neither the index nor
/// live lists it, during the run or after; with the summary dir elsewhere, both would.
#[test]
fn a_summary_runs_own_session_is_never_a_user_session() {
    use std::sync::mpsc;
    use switchyard_core::model::Class;
    use switchyard_core::open::SystemSpawner;
    use switchyard_core::summaries::{Job, Runner, Source, Summaries, example_template};

    let mut home = Home::new("e2e");
    let cap = home.tmp.0.join("capture");
    let bin = home.tmp.0.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let fake = bin.join("opencode");
    fs::write(
        &fake,
        format!(
            "#!/bin/sh\n\
             cap='{cap}'\n\
             mkdir -p \"$cap\"\n\
             cat > /dev/null\n\
             pwd -P > \"$cap/cwd.tmp\" && mv \"$cap/cwd.tmp\" \"$cap/cwd\"\n\
             echo $$ > \"$cap/pid.tmp\" && mv \"$cap/pid.tmp\" \"$cap/pid\"\n\
             n=0; while [ ! -e \"$cap/go\" ] && [ $n -lt 400 ]; do sleep 0.05; n=$((n+1)); done\n\
             printf 'Plain words.'\n",
            cap = cap.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();

    let mut cfg = home.cfg.clone();
    for p in [
        switchyard_core::providers::claude_code::ID,
        switchyard_core::providers::agy::ID,
    ] {
        cfg.summary_templates.insert(p, String::new());
    }
    cfg.summary_templates.insert(
        switchyard_core::providers::opencode::ID,
        example_template(switchyard_core::providers::opencode::ID).into(),
    );
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let found = fake.clone();
    let summaries = Summaries::new(Runner {
        spawner: Box::new(SystemSpawner),
        config: Box::new(move || Ok(cfg.clone())),
        resolve: Box::new(move |_, word| {
            assert_eq!(word, "opencode");
            Ok(found.clone())
        }),
        save: Box::new(|_, _| Ok(())),
        done: Box::new(move |key| {
            let _ = tx.lock().unwrap().send(key.to_owned());
        }),
        log: Box::new(|_| {}),
        wait: std::time::Duration::from_secs(30),
    });
    let mut session = sample();
    session.id = "ses_user".into();
    summaries
        .start(Job {
            key: "oc-proj".into(),
            class: Class::Personal,
            sources: vec![Source {
                session,
                prose: None,
            }],
        })
        .unwrap();
    let deadline = Instant::now() + std::time::Duration::from_secs(10);
    while !cap.join("pid").is_file() && Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let pid: u32 = fs::read_to_string(cap.join("pid"))
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let run_dir = PathBuf::from(fs::read_to_string(cap.join("cwd")).unwrap().trim());
    assert!(run_dir.starts_with(fs::canonicalize(&home.cfg.summary_dir).unwrap()));

    // The run's session, in the run's dir, its process start the fake's.
    let platform = Steady::new();
    let start = platform.start_time(pid).and_then(|s| s.epoch_ms).unwrap();
    let exp = expected("api-error");
    let sid = exp["session"].as_str().unwrap();
    let shift = start - exp["cases"][0]["process"]["start_ms"].as_i64().unwrap();
    let now = exp["now_ms"].as_i64().unwrap() + shift;
    home.cwd = run_dir.clone();
    home.store("api-error", shift);
    let row = |args: &[&str]| {
        let mut r = native()
            .process_table()
            .unwrap()
            .into_iter()
            .find(|r| r.pid == pid)
            .expect("the fake's row");
        // The table reads cwd only for agent names, and the fake runs as `sh`: its own cwd.
        r.cwd = native().cwd(pid);
        assert_eq!(
            r.cwd.as_ref().map(|c| c.path.clone()),
            Some(run_dir.clone())
        );
        r.args = args.iter().map(|a| a.to_string()).collect();
        r
    };
    let argvs: [&[&str]; 3] = [
        &["opencode", "run", "--pure"],
        &["opencode", "-s", sid],
        &["opencode"],
    ];
    let mut p = Opencode::new(&home.cfg);
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.sessions.is_empty(), "{:?}", d.sessions);
    for args in argvs {
        assert!(
            p.live_at(&platform, &[row(args)], now).unwrap().is_empty(),
            "{args:?}"
        );
    }
    // The same store and process with the summary dir elsewhere: the run would show up.
    let mut elsewhere = home.cfg.clone();
    elsewhere.summary_dir = PathBuf::from("/nonexistent/summaries");
    let mut other = Opencode::new(&elsewhere);
    assert_eq!(other.index(Scan::Changed).unwrap().sessions.len(), 1);
    let live = other
        .live_at(&platform, &[row(&["opencode", "-s", sid])], now)
        .unwrap();
    assert_eq!(live.len(), 1);

    // The run ends; its dir is gone, and the session is still not a user's.
    fs::write(cap.join("go"), "").unwrap();
    assert_eq!(
        rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap(),
        "oc-proj"
    );
    assert_eq!(summaries.status("oc-proj"), (None, None));
    assert!(!run_dir.exists());
    let d = Opencode::new(&home.cfg).index(Scan::Changed).unwrap();
    assert!(d.sessions.is_empty(), "{:?}", d.sessions);
}

/// Whether the store's files are as they were (no `-wal`/`-shm` made, nothing written).
fn files(db: &Path) -> Vec<(String, Option<(u64, std::time::SystemTime)>)> {
    ["", "-wal", "-shm"]
        .iter()
        .map(|suffix| {
            let mut p = db.as_os_str().to_owned();
            p.push(suffix);
            let md = fs::metadata(&p).ok();
            (
                suffix.to_string(),
                md.map(|m| (m.len(), m.modified().unwrap())),
            )
        })
        .collect()
}

#[test]
fn the_store_is_read_only_with_or_without_wal() {
    let mut home = Home::new("ro");
    let kid = Sleeper::spawn(&home.cwd);
    let platform = Steady::new();
    let start = platform
        .start_time(kid.pid())
        .and_then(|s| s.epoch_ms)
        .unwrap();
    let exp = expected("bash-executing");
    let sid = exp["session"].as_str().unwrap();
    let shift = start - exp["cases"][0]["process"]["start_ms"].as_i64().unwrap();
    let now = exp["now_ms"].as_i64().unwrap() + shift;
    home.store("bash-executing", shift);
    // The rows are in -wal only, and -shm's wal-index is stale (as opencode leaves it when it
    // exits without a checkpoint): read from -wal, and -shm left as it is (a plain `mode=ro`
    // reader rebuilds the index into it).
    // SQLite shares one wal-index per file within a process, so the writer must be gone (as
    // opencode is, in another process): copy the three files while it is open, then close it.
    let with = |p: &Path, suffix: &str| {
        let mut s = p.as_os_str().to_owned();
        s.push(suffix);
        PathBuf::from(s)
    };
    let crashed = home.tmp.0.join("crashed.db");
    for suffix in ["", "-wal", "-shm"] {
        fs::copy(with(&home.db(), suffix), with(&crashed, suffix)).unwrap();
    }
    home.writer = None;
    for suffix in ["", "-wal", "-shm"] {
        fs::rename(with(&crashed, suffix), with(&home.db(), suffix)).unwrap();
    }
    let shm = with(&home.db(), "-shm");
    let zeros = vec![0u8; usize::try_from(fs::metadata(&shm).unwrap().len()).unwrap()];
    fs::write(&shm, &zeros).unwrap();
    let mut p = Opencode::new(&home.cfg);
    assert_eq!(p.index(Scan::Changed).unwrap().sessions.len(), 1);
    let live = p
        .live_at(&platform, &[kid.row(&["opencode", "-s", sid])], now)
        .unwrap();
    assert_eq!(live.len(), 1);
    assert!(fs::read(&shm).unwrap() == zeros, "-shm written");
    drop(p);
    home.writer = Some(Connection::open(home.db()).unwrap());
    // Checkpointed and closed: opencode gone, its -wal removed (agy's case; opencode keeps it).
    home.writer
        .as_ref()
        .unwrap()
        .pragma_update(None, "wal_checkpoint", "TRUNCATE")
        .unwrap();
    home.writer = None;
    let before = files(&home.db());
    assert_eq!(before[1].1, None, "-wal left");
    let mut p = Opencode::new(&home.cfg);
    assert!(p.live_needs_procs());
    let indexed = p.index(Scan::Changed).unwrap().sessions;
    assert_eq!(indexed.len(), 1);
    let live = p
        .live_at(&platform, &[kid.row(&["opencode", "-s", sid])], now)
        .unwrap();
    assert_eq!(live.len(), 1);
    assert!(!p.prose(sid).unwrap().is_empty());
    let source = p.prose_source(&indexed[0]).unwrap();
    let prose = p.prose(sid).unwrap();
    let all = source
        .read_tail(TailLimits {
            turns: usize::MAX,
            turn_chars: usize::MAX - 1,
            line_bytes: usize::MAX,
        })
        .unwrap();
    assert_eq!((&all.entries, all.total), (&prose, prose.len()));
    let one = TailLimits {
        turns: 1,
        turn_chars: 4_000,
        line_bytes: 1 << 20,
    };
    let tail = source.read_tail(one).unwrap();
    assert_eq!(
        (&tail.entries[..], tail.total),
        (&prose[prose.len() - 1..], prose.len())
    );
    // Parts are cut in the store: the texts as `prose` has them, cut to 4 characters.
    let short = TailLimits {
        turns: usize::MAX,
        turn_chars: 3,
        line_bytes: 1 << 20,
    };
    let cut: Vec<String> = prose
        .iter()
        .map(|e| e.text.chars().take(4).collect())
        .collect();
    let tail = source.read_tail(short).unwrap();
    let got: Vec<String> = tail.entries.iter().map(|e| e.text.clone()).collect();
    assert_eq!((got, tail.total), (cut, prose.len()));
    assert_eq!(files(&home.db()), before, "the store's files changed");

    // opencode back: the WAL is read in place.
    let w = Connection::open(home.db()).unwrap();
    w.pragma_update(None, "journal_mode", "wal").unwrap();
    w.execute("UPDATE session SET title = 'Back' WHERE id = ?1", [sid])
        .unwrap();
    w.execute("UPDATE event_sequence SET seq = seq + 1", [])
        .unwrap();
    let d = p.index(Scan::Changed).unwrap();
    assert_eq!(d.sessions[0].title.as_deref(), Some("Back"));
    drop(w);
}

#[test]
fn not_installed_costs_nothing() {
    let home = Home::new("none");
    let kid = Sleeper::spawn(&home.cwd);
    let mut p = Opencode::new(&home.cfg);
    assert!(!p.live_needs_procs());
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.full && d.sessions.is_empty());
    assert!(!p.index(Scan::Changed).unwrap().full);
    let live = p.live_at(&native(), &[kid.row(&["opencode"])], 0).unwrap();
    assert!(live.is_empty());
    assert!(p.prose("ses_x").unwrap().is_empty());
    let made: Vec<_> = fs::read_dir(&home.cfg.opencode_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(made, ["log"], "nothing created in opencode's dir");
}

#[test]
fn resume_argv_is_opencode_s_id() {
    let home = Home::new("resume");
    let mut cfg = home.cfg.clone();
    let p = Opencode::new(&cfg);
    let mut row = switchyard_core::model::Session {
        id: "ses_abc".into(),
        provider: switchyard_core::providers::opencode::ID,
        ..sample()
    };
    assert_eq!(
        p.resume_argv(&row),
        Some(vec!["opencode".into(), "-s".into(), "ses_abc".into()])
    );
    let cmd = p.resume_cmd(&row).unwrap();
    assert_eq!(cmd.cwd, PathBuf::from("/w/p"));
    cfg.provider_paths.insert(
        switchyard_core::providers::opencode::ID,
        "/opt/bin/opencode".into(),
    );
    assert_eq!(
        Opencode::new(&cfg).resume_argv(&row).unwrap()[0],
        "/opt/bin/opencode"
    );
    row.id = "--help".into();
    assert_eq!(p.resume_argv(&row), None);
    row.id = "ses_abc".into();
    row.provider = switchyard_core::providers::claude_code::ID;
    assert_eq!(p.resume_argv(&row), None);
}

fn sample() -> switchyard_core::model::Session {
    use switchyard_core::model::{Class, ProjectSource, SessionKind};
    switchyard_core::model::Session {
        id: String::new(),
        provider: switchyard_core::providers::opencode::ID,
        machine: String::new(),
        account: "cli".into(),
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
        project: None,
        project_source: ProjectSource::None,
        cwd: Some("/w/p".into()),
        branch: None,
        title: None,
        summary: None,
        needs_user: None,
        needs_action_text: None,
        first_prompt: None,
        last_prompt: None,
        last_reply: None,
        created: None,
        last: None,
        last_message: None,
        last_prompt_at: None,
        turns: 0,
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
        entrypoint: None,
        pid: None,
        started: None,
        status_since: None,
        waiting_for: None,
    }
}

/// Registered with the engine, next to Claude Code: an opencode TUI shows up live and in the
/// session list.
#[test]
fn the_engine_shows_opencode_sessions() {
    let mut home = Home::new("engine");
    let kid = Sleeper::spawn(&home.cwd);
    let mut platform = Steady::new();
    platform.argv.insert(kid.pid(), vec!["opencode".into()]);
    let start = platform
        .start_time(kid.pid())
        .and_then(|s| s.epoch_ms)
        .unwrap();
    // The bash-executing rows, moved so the turn began just after the process started: busy now.
    let exp = expected("bash-executing");
    let sid = exp["session"].as_str().unwrap().to_owned();
    home.store(
        "bash-executing",
        start - exp["cases"][0]["process"]["start_ms"].as_i64().unwrap(),
    );
    let all = providers::all(&home.cfg);
    assert!(
        all.iter()
            .any(|p| p.provider() == switchyard_core::providers::opencode::ID
                && p.live_needs_procs())
    );
    let mut engine = Engine::with_providers(platform, all);
    engine.set_inline_index(true);
    let t = Instant::now();
    engine.prime(t);
    engine.index_now(t).unwrap();
    let snap = engine.snapshot();
    let live: Vec<_> = snap
        .live
        .iter()
        .filter(|r| r.session.provider == switchyard_core::providers::opencode::ID)
        .collect();
    assert_eq!(live.len(), 1, "{:?}", snap.live);
    assert_eq!(live[0].session.id, sid);
    assert_eq!(live[0].status, Some(LiveStatus::Busy));
    let row = snap.sessions.iter().find(|r| r.session.id == sid).unwrap();
    assert_eq!(row.status, Some(LiveStatus::Busy));
    assert!(engine.errors().is_empty(), "{:?}", engine.errors());
}
