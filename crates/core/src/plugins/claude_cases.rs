//! The Claude reader cases (`crates/core/tests/fixtures/claude`, see its README) in
//! `switchyard plugin test`: a fixtures dir may hold them as `<name>.json` files (a `rule`, the
//! `files` to lay out under a home, the `expect`ed rows, and optional `steps`).
//!
//! Each case runs as `crates/core/tests/claude_reader.rs` runs it through the Rust reader, with
//! the plugin's settings pointed where that runner points the reader: `claude_dir` at
//! `<home>/.claude`, `data_root` at `<home>/Library/Application Support`, `data_dirs` at the
//! case's `config.app_dirs` when it has them, and the projects root at `<home>/Projects`. The
//! files are written as ccsession writes them (Python's `json.dumps`). The process table is
//! synthetic, and the whole machine for the case: `{{PID}}` is a process in it, `{{DEAD_PID}}`
//! one that isn't, `{{PROC_START}}` that process's start as Claude Code records it on this
//! platform and `{{PROC_START_OTHER}}` another start. Owners resolve against an empty table, so
//! `owner.pid` is null, as the reader cases expect.
//!
//! Rows are compared as that runner compares them: exact id sets, then each expected row on its
//! own keys (`account` is the account-id folder, `owner` the owner, `status` the live status). A
//! case's `steps` then run on one incremental provider over a fresh copy: each changes a file,
//! and the next index must hand out exactly the rows (and removals) the step expects. A step's
//! `stale` (the reader's own scan state) isn't visible through a plugin's rows and isn't checked.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::conformance::{Fixture, Table};
use super::host::{Host, PluginEntry, Runtime};
use super::manifest::PluginManifest;
use super::provider::PluginProvider;
use crate::model::{Config, LiveStatus, Paths, Session};
use crate::platform::{Platform, ProcInfo, ProcStart};
use crate::providers::claude_code::pyjson::{self, Json};
use crate::providers::{Scan, SessionProvider};

/// The synthetic process `{{PID}}` names, and the pid `{{DEAD_PID}}` names (not in the table).
const PID: u32 = 4242;
const DEAD_PID: u32 = 4243;
/// Its start: 2026-09-21T13:46:40Z, and Linux start ticks.
const START_MS: i64 = 1_790_000_000_000;
const START_TICKS: u64 = 123_456;

/// Whether `p` is a Claude reader case: a `.json` file with a `rule` and an `expect`.
pub(crate) fn is_case(p: &Path) -> bool {
    p.extension().is_some_and(|x| x == "json")
        && p.is_file()
        && super::conformance::read_json(p)
            .is_ok_and(|v| v.get("rule").is_some() && v.get("expect").is_some())
}

/// The process table of every Claude case.
pub(crate) fn table() -> Table {
    Table {
        procs: vec![ProcInfo {
            pid: PID,
            ppid: 1,
            start: Some(ProcStart {
                epoch_ms: Some(START_MS),
                ticks: Some(START_TICKS),
            }),
            args: vec!["claude".into()],
            exe: None,
            cwd: None,
        }],
        ..Table::default()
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

/// The case text with its placeholders filled for `home`.
pub(crate) fn fill(text: &str, home: &Path) -> String {
    let (start, other) = if cfg!(target_os = "linux") {
        (START_TICKS.to_string(), (START_TICKS + 360_000).to_string())
    } else {
        let s = START_MS.div_euclid(1000);
        (asctime(s), asctime(s - 3600))
    };
    let home = serde_json::to_string(&home.display().to_string()).unwrap_or_default();
    text.replace("{{PROC_START_OTHER}}", &other)
        .replace("\"{{PID}}\"", &PID.to_string())
        .replace("\"{{DEAD_PID}}\"", &DEAD_PID.to_string())
        .replace("{{PROC_START}}", &start)
        .replace("{{HOME}}", &home[1..home.len() - 1])
}

/// `json.dumps(line) + "\n"` per item for an array, the string as is otherwise.
fn content_text(content: &Json) -> String {
    match content {
        Json::Arr(items) => items.iter().map(|i| pyjson::dumps(i) + "\n").collect(),
        Json::Str(s) => s.clone(),
        other => pyjson::dumps(other),
    }
}

fn io(p: &Path, e: &dyn std::fmt::Display) -> String {
    format!("{}: {e}", p.display())
}

/// `home` joined with a case's relative path. A case comes from a fixtures dir that may ship with
/// a third-party plugin, so an absolute path or one with `..` (anything that could land outside
/// `home`) is refused.
fn under(home: &Path, rel: &str) -> Result<PathBuf, String> {
    let ok = !rel.is_empty()
        && Path::new(rel)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)));
    if ok {
        Ok(home.join(rel))
    } else {
        Err(format!(
            "{rel:?}: a case path must be relative, without `..`"
        ))
    }
}

/// ccsession's `run_case` layout: `dirs`, then `files`.
fn lay_out(case: &Json, home: &Path) -> Result<(), String> {
    if let Some(Json::Arr(dirs)) = case.get("dirs") {
        for d in dirs {
            let p = under(home, d.as_str().ok_or("dirs: text expected")?)?;
            std::fs::create_dir_all(&p).map_err(|e| io(&p, &e))?;
        }
    }
    let Some(Json::Obj(files)) = case.get("files") else {
        return Err("a case without files".into());
    };
    for (rel, content) in files {
        let path = under(home, rel)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| io(dir, &e))?;
        }
        std::fs::write(&path, content_text(content)).map_err(|e| io(&path, &e))?;
    }
    Ok(())
}

/// A laid-out case: its home, the case (pyjson, for the files and steps; serde, for the
/// expectations), and the config and plugin settings it reads with.
pub(crate) struct Laid {
    pub(crate) home: PathBuf,
    pub(crate) case: Json,
    pub(crate) value: Value,
    pub(crate) cfg: Config,
    pub(crate) settings: Map<String, Value>,
}

/// Lay case `file` out under `home` (an empty, canonical folder).
pub(crate) fn lay(file: &Path, home: &Path, m: &PluginManifest) -> Result<Laid, String> {
    let text = std::fs::read_to_string(file).map_err(|e| io(file, &e))?;
    let text = fill(&text, home);
    let case = pyjson::loads(&text).map_err(|e| format!("{}: {e:?}", file.display()))?;
    let value: Value = serde_json::from_str(&text).map_err(|e| io(file, &e))?;
    lay_out(&case, home)?;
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
    let mut settings = Map::new();
    settings.insert(
        "claude_dir".into(),
        json!(cfg.claude_dir.display().to_string()),
    );
    settings.insert(
        "data_root".into(),
        json!(cfg.claude_data_root.display().to_string()),
    );
    for (k, v) in value["config"].as_object().into_iter().flatten() {
        match k.as_str() {
            "app_dirs" => {
                let dirs: Vec<String> = v
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect();
                cfg.claude_data_dirs = Some(dirs.iter().map(PathBuf::from).collect());
                settings.insert("data_dirs".into(), json!(dirs));
            }
            other => return Err(format!("config key {other} isn't one a Claude case sets")),
        }
    }
    cfg.plugin_mut(m.id).settings = settings.clone();
    Ok(Laid {
        home: home.to_path_buf(),
        case,
        value,
        cfg,
        settings,
    })
}

/// A row as the reader cases look at it: the Session's fields, with `account` the account-id
/// folder, `owner` from `owner()` against an empty process table and `status` the live status.
pub(crate) fn row(p: &dyn SessionProvider, s: &Session, status: Option<LiveStatus>) -> Value {
    let mut v = serde_json::to_value(s).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        o.insert("account".into(), json!(s.account_id));
        let owner = p.owner(s, &[]).map(|ow| {
            json!({
                "data_dir": ow.data_dir.map(|d| d.to_string_lossy().into_owned()),
                "pid": ow.pid,
            })
        });
        o.insert("owner".into(), owner.unwrap_or(Value::Null));
        o.insert("status".into(), json!(status));
    }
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

/// Exact id sets, then each expected row on its own keys.
fn compare(what: &str, expected: Option<&Value>, actual: &BTreeMap<String, Value>) -> Vec<String> {
    let empty = Map::new();
    let expected = expected.and_then(Value::as_object).unwrap_or(&empty);
    let want: BTreeSet<&String> = expected.keys().collect();
    let got: BTreeSet<&String> = actual.keys().collect();
    let mut out = Vec::new();
    if want != got {
        out.push(format!("{what}: ids {got:?}, expected {want:?}"));
    }
    for (id, exp) in expected {
        let Some(act) = actual.get(id) else { continue };
        for (k, ev) in exp.as_object().into_iter().flatten() {
            match act.get(k) {
                Some(av) if same_value(av, ev) => {}
                av => out.push(format!(
                    "{what}: {id}.{k} = {}, expected {ev}",
                    av.map_or("missing".into(), Value::to_string)
                )),
            }
        }
    }
    out
}

/// The live rows by id, and the session list as the reader cases see it: the index rows, with a
/// live row in place of its index row when it is the same session.
pub(crate) fn snapshot(
    p: &dyn SessionProvider,
    index: &[Session],
    live: &[crate::model::LiveSession],
) -> (BTreeMap<String, Value>, BTreeMap<String, Value>) {
    let mut live_rows = BTreeMap::new();
    let mut by_id = BTreeMap::new();
    for l in live {
        live_rows.insert(l.session.id.clone(), row(p, &l.session, Some(l.status)));
        by_id.insert(l.session.id.clone(), l);
    }
    let mut sessions = BTreeMap::new();
    for s in index {
        let v = match by_id.get(&s.id) {
            Some(l) if crate::providers::claude_code::same_session(s, &l.session) => {
                row(p, &l.session, Some(l.status))
            }
            _ => row(p, s, None),
        };
        sessions.insert(s.id.clone(), v);
    }
    (live_rows, sessions)
}

/// Apply step `n` of `laid`'s case to its files.
pub(crate) fn apply_step(laid: &Laid, n: usize) -> Result<(), String> {
    let Some(Json::Arr(steps)) = laid.case.get("steps") else {
        return Err("no steps".into());
    };
    let step = steps.get(n).ok_or("no such step")?;
    let rel = step
        .get("path")
        .and_then(Json::as_str)
        .ok_or("a step needs a path")?;
    let file = under(&laid.home, rel)?;
    let before = std::fs::metadata(&file)
        .and_then(|m| m.modified())
        .map_err(|e| io(&file, &e))?;
    let content = content_text(step.get("content").ok_or("a step needs content")?);
    match step.get("do").and_then(Json::as_str) {
        Some("append") => std::fs::OpenOptions::new()
            .append(true)
            .open(&file)
            .and_then(|mut f| f.write_all(content.as_bytes()))
            .map_err(|e| io(&file, &e))?,
        Some("rewrite") => std::fs::write(&file, &content).map_err(|e| io(&file, &e))?,
        Some("replace") => {
            let new = laid.home.join(format!("{rel}.new"));
            std::fs::write(&new, &content).map_err(|e| io(&new, &e))?;
            std::fs::rename(&new, &file).map_err(|e| io(&file, &e))?;
        }
        other => return Err(format!("unknown step {other:?}")),
    }
    if step.get("keep_mtime").is_some_and(Json::truthy) {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&file)
            .and_then(|f| f.set_modified(before))
            .map_err(|e| io(&file, &e))?;
    }
    Ok(())
}

/// The number of steps a case has.
pub(crate) fn steps(laid: &Laid) -> usize {
    match laid.case.get("steps") {
        Some(Json::Arr(s)) => s.len(),
        _ => 0,
    }
}

/// A plugin host for one case, with the plugin registered under the case's settings.
pub(crate) fn host_for(
    cache: &Path,
    m: &PluginManifest,
    dir: &Path,
    hash: &str,
    settings: &Map<String, Value>,
) -> (Arc<Host>, Arc<Fixture>) {
    let fixture = Arc::new(Fixture::default());
    fixture.set(table());
    let host = Host::new(
        Runtime::find(cache.to_path_buf()),
        Arc::clone(&fixture) as Arc<dyn Platform>,
        Arc::new(|_: &str| {}),
    );
    host.register(PluginEntry {
        manifest: m.clone(),
        dir: dir.to_path_buf(),
        hash: hash.to_owned(),
        settings: settings.clone(),
    });
    (host, fixture)
}

pub(crate) fn provider(
    host: &Arc<Host>,
    m: &PluginManifest,
    cfg: &Config,
) -> Result<PluginProvider, String> {
    let entry = host.entry(m.id.as_str()).ok_or("not registered")?;
    let mut p = PluginProvider::new(m.id, Arc::clone(host), entry, cfg);
    p.load_wait = super::host::INIT_DEADLINE * 2;
    Ok(p)
}

/// Run Claude case `file` (staged under `scratch`, an empty canonical folder) through the plugin.
pub(crate) fn run_case(
    cache: &Path,
    m: &PluginManifest,
    dir: &Path,
    hash: &str,
    file: &Path,
    scratch: &Path,
) -> Result<Vec<String>, String> {
    let mut diffs = Vec::new();
    let home = scratch.join("case");
    std::fs::create_dir_all(&home).map_err(|e| io(&home, &e))?;
    let laid = lay(file, &home, m)?;
    let (host, fixture) = host_for(cache, m, dir, hash, &laid.settings);
    let run = || -> Result<Vec<String>, String> {
        let mut p = provider(&host, m, &laid.cfg)?;
        let index = p.index(Scan::Changed).map_err(|e| format!("index: {e}"))?;
        let procs = table().procs;
        let live = p
            .live(&*fixture, &procs)
            .map_err(|e| format!("live: {e}"))?;
        let (live_rows, sessions) = snapshot(&p, &index.sessions, &live);
        let expect = &laid.value["expect"];
        let mut out = compare("live", expect.get("live"), &live_rows);
        out.extend(compare("sessions", expect.get("sessions"), &sessions));
        Ok(out)
    };
    let r = run();
    host.shutdown();
    diffs.extend(r?);
    if steps(&laid) == 0 {
        return Ok(diffs);
    }
    // The steps, on one incremental provider over a fresh copy.
    let home = scratch.join("steps");
    std::fs::create_dir_all(&home).map_err(|e| io(&home, &e))?;
    let laid = lay(file, &home, m)?;
    let (host, _fixture) = host_for(cache, m, dir, hash, &laid.settings);
    let run = || -> Result<Vec<String>, String> {
        let mut p = provider(&host, m, &laid.cfg)?;
        let first = p.index(Scan::Changed).map_err(|e| format!("prime: {e}"))?;
        let mut out = Vec::new();
        if !first.full {
            out.push("prime: not a full index".into());
        }
        for n in 0..steps(&laid) {
            let what = format!("step {n}");
            apply_step(&laid, n)?;
            let delta = p
                .index(Scan::Changed)
                .map_err(|e| format!("{what}: index: {e}"))?;
            let sv = &laid.value["steps"][n];
            let want_removed: Vec<&str> = sv["expect"]["removed"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if delta.full || delta.removed != want_removed {
                out.push(format!(
                    "{what}: full {} removed {:?}, expected {want_removed:?}",
                    delta.full, delta.removed
                ));
            }
            let rows: BTreeMap<String, Value> = delta
                .sessions
                .iter()
                .map(|s| (s.id.clone(), row(&p, s, None)))
                .collect();
            out.extend(compare(&what, sv["expect"].get("sessions"), &rows));
        }
        Ok(out)
    };
    let r = run();
    host.shutdown();
    diffs.extend(r?);
    Ok(diffs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::testkit::{Tmp, deno, plugins_dir};
    use std::time::{Duration, SystemTime};

    fn age(p: &Path, by: Duration) {
        std::fs::File::open(p)
            .and_then(|f| f.set_modified(SystemTime::now() - by))
            .unwrap();
    }

    /// The plugin keeps folder listings while a folder's stat is unchanged (SY-44.12). A new
    /// desktop record changes its org folder's stat but not its account folder's, which was
    /// listed long ago: the record is still read at the next index.
    #[test]
    fn a_new_record_under_an_old_account_folder_is_read() {
        if deno().is_none() {
            return;
        }
        let t = Tmp::new("cases-listings");
        let root = std::fs::canonicalize(t.path()).unwrap();
        let home = root.join("home");
        std::fs::create_dir_all(&home).unwrap();
        let dir = plugins_dir().join("first-party/claude_code");
        let m = PluginManifest::read(&dir, false).unwrap();
        let hash = super::super::trust::permission_hash(&dir, &m).unwrap();
        let case = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude/reader/record-without-transcript.json");
        let laid = lay(&case, &home, &m).unwrap();
        let sessions = home.join("Library/Application Support/Claude/claude-code-sessions");
        let acct = sessions.join("0a1b2c3d-0000-4000-8000-000000000001");
        let org = acct.join("9e8d7c6b-0000-4000-8000-0000000000f1");
        let old = Duration::from_secs(3600);
        for e in std::fs::read_dir(&org).unwrap().flatten() {
            age(&e.path(), old);
        }
        age(&org, old);
        age(&acct, old);
        let (host, _fixture) = host_for(&root.join("cache"), &m, &dir, &hash, &laid.settings);
        let mut p = provider(&host, &m, &laid.cfg).unwrap();
        let first = p.index(Scan::Changed).unwrap();
        assert!(first.sessions.iter().any(|s| s.id == "s-gone"));
        // Listed again from what was kept: nothing new.
        let again = p.index(Scan::Changed).unwrap();
        assert!(!again.sessions.iter().any(|s| s.id == "s-new"));
        let was = std::fs::metadata(&acct).unwrap().modified().unwrap();
        std::fs::write(
            org.join("local_new.json"),
            json!({"sessionId": "local_new", "cliSessionId": "s-new", "title": "new",
                   "cwd": home.join("Projects/garden").display().to_string(),
                   "createdAt": 1_790_856_000_000_i64, "lastActivityAt": 1_790_856_100_000_i64})
            .to_string(),
        )
        .unwrap();
        // Only a grandchild changed: the account folder's stat stays as it was.
        assert_eq!(
            std::fs::metadata(&acct).unwrap().modified().unwrap(),
            was,
            "the account folder changed"
        );
        let next = p.index(Scan::Changed).unwrap();
        host.shutdown();
        assert!(
            next.sessions.iter().any(|s| s.id == "s-new"),
            "{:?}",
            next.sessions.iter().map(|s| &s.id).collect::<Vec<_>>()
        );
    }
}
