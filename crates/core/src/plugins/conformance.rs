//! `switchyard plugin test <dir> --fixtures <dir>` (plugin design §11): a plugin run against
//! fixture cases, its rows compared with each case's expected ones.
//!
//! A fixtures dir holds one folder per case, each with:
//!
//! - `data/`: what the plugin reads. Each of its `path` settings is set to this folder, and each
//!   `paths` setting to a list of it, unless the case has
//! - `settings.json`: the plugin's settings for the case, paths relative to the case folder.
//! - `expected.json`: `{"index": [row, …], "live": [row, …], "procs": [proc, …]}`. Rows are
//!   matched by `id` and compared on the fields they list only, as the host fills them (the
//!   `Session` JSON the API carries: `project` from the cwd, `open_via`, …), with `status` for
//!   live rows. `procs` is the process table `live` is given (`pid`, `ppid`, `args`, `exe`,
//!   `cwd`, `start` as RFC 3339 text or epoch ms, and `open_files` for a plugin that asks for
//!   them; synthetic), filtered to what the manifest matches as in the app. It is the whole
//!   machine for the case: pid lookups, ancestors and open files come from it, never from the
//!   machine running the test. `"runs": [{"name", "procs", "live", "index"}, …]` adds more
//!   process tables for the same data, each run with a fresh provider (an index, then `live`)
//!   on the same plugin host.
//!
//! The case folder is copied to a scratch folder first, and the case runs there: `{{CASE}}` (the
//! scratch case folder) and `{{DATA}}` (its `data/`) are replaced in every text file, and
//! `expected.json` and `settings.json` too, so a fixture can name absolute paths; each `X.db.sql`
//! is built into the SQLite file `X.db`. A run may also set `now` (the clock `live` is given,
//! RFC 3339 text or epoch ms) and `files` (`{path: text}`, relative to the case folder, written
//! before the run).
//!
//! A fixtures dir may also hold R1 pairs, opencode's format (`spikes/r1-formats/opencode.md` §7,
//! `crates/core/tests/fixtures/opencode`): `X.sql` builds the store, the first `.db` file the
//! plugin's path setting grants (`{{CWD}}` is `<case>/projects/oc-proj`, `{{HOME}}` the case
//! folder, `{{USER}}` `dev`, the `_REL` forms without the leading `/`); `X.expected.json` lists
//! `cases`, each the owning process's `start_ms` (or null), `now_ms`, optional `log` lines (the
//! first `.log` file granted) and the expected status. Each case is a run: the process is
//! `<program> -s <session>` in the project folder, and the live row must have the status
//! (`archived` reads `idle`), `waiting_for`, the process, and for `error` the error's name and
//! status code; with no process there is no live row, and the index row has the outcome the
//! case names (`error`, `interrupted`, any other `ok`).
//!
//! The manifest is read strictly: unknown fields are an error here, and ignored in the app.
//! A fixtures dir may also hold Claude reader cases (`crates/core/tests/fixtures/claude`): each
//! `X.json` with a `rule` is one (`super::claude_cases`). Given the Claude folder itself, the
//! runner takes the cases in its `reader/` and `divergences/` subfolders (named `reader/X`).
//!
//! Fixtures are synthetic, so differences are reported with their values.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use serde_json::{Map, Value, json};

use super::host::{Host, PluginEntry, Runtime};
use super::manifest::{PluginManifest, SettingType};
use super::provider::PluginProvider;
use crate::model::{Config, Paths};
use crate::platform::{Platform, ProcInfo, ProcPath, ProcStart};
use crate::providers::{Scan, SessionProvider};

/// One case's result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaseReport {
    pub name: String,
    /// One line per difference; empty when the case passed.
    pub diffs: Vec<String>,
}

pub(crate) fn read_json(p: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))
}

pub(crate) fn case_settings(m: &PluginManifest, case: &Path) -> Result<Map<String, Value>, String> {
    let file = case.join("settings.json");
    if file.is_file() {
        let v = read_json(&file)?;
        let o = v
            .as_object()
            .ok_or_else(|| format!("{}: an object is expected", file.display()))?;
        let abs = |v: &Value| match v.as_str() {
            Some(s) if !s.starts_with('/') => json!(case.join(s).display().to_string()),
            _ => v.clone(),
        };
        return Ok(o
            .iter()
            .map(|(k, v)| {
                let v = match v {
                    Value::Array(a) => Value::Array(a.iter().map(abs).collect()),
                    v => abs(v),
                };
                (k.clone(), v)
            })
            .collect());
    }
    let data = case.join("data").display().to_string();
    Ok(m.settings
        .iter()
        .map(|s| {
            let v = match s.kind {
                SettingType::Path => json!(data),
                SettingType::Paths => json!([data]),
            };
            (s.name.clone(), v)
        })
        .collect())
}

/// A run's process table: the processes and their open files.
#[derive(Default, Clone)]
pub(crate) struct Table {
    pub(crate) procs: Vec<ProcInfo>,
    pub(crate) open: BTreeMap<u32, Vec<PathBuf>>,
}

/// A case's process table as the platform: nothing about the real machine reaches a case. Each
/// run swaps the table in.
#[derive(Default)]
pub(crate) struct Fixture(Mutex<Table>);

impl Fixture {
    fn table(&self) -> Table {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn set(&self, t: Table) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = t;
    }

    fn get(&self, pid: u32) -> Option<ProcInfo> {
        self.table().procs.into_iter().find(|p| p.pid == pid)
    }
}

impl Platform for Fixture {
    fn is_alive(&self, pid: u32) -> bool {
        self.get(pid).is_some()
    }
    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        self.get(pid)?.start
    }
    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        Some(self.table().procs)
    }
    fn parent_pid(&self, pid: u32) -> Option<u32> {
        Some(self.get(pid)?.ppid)
    }
    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        Some(self.get(pid)?.args)
    }
    fn exe(&self, pid: u32) -> Option<ProcPath> {
        self.get(pid)?.exe
    }
    fn cwd(&self, pid: u32) -> Option<ProcPath> {
        self.get(pid)?.cwd
    }
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        self.table().open.get(&pid).cloned()
    }
}

/// A fixture's process start: RFC 3339 text or epoch ms.
fn start_of(v: &Value) -> Result<Option<ProcStart>, String> {
    let epoch_ms = match v {
        Value::Null => return Ok(None),
        Value::String(s) => crate::providers::agy::store::ts_ms(s),
        v => v.as_i64(),
    };
    let epoch_ms =
        epoch_ms.ok_or_else(|| format!("a proc start must be RFC 3339 or epoch ms: {v}"))?;
    Ok(Some(ProcStart {
        epoch_ms: Some(epoch_ms),
        ticks: None,
    }))
}

pub(crate) fn table_of(procs: &Value) -> Result<Table, String> {
    let mut t = Table::default();
    for v in procs.as_array().into_iter().flatten() {
        let p = proc_of(v)?;
        let files: Vec<PathBuf> = v["open_files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect();
        if !files.is_empty() {
            t.open.insert(p.pid, files);
        }
        t.procs.push(p);
    }
    Ok(t)
}

/// Copy a case folder to `to`, `{{CASE}}` and `{{DATA}}` replaced in text files, each
/// `X.db.sql` built into `X.db`.
pub(crate) fn stage(from: &Path, to: &Path, case: &Path) -> Result<(), String> {
    let err = |p: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", p.display());
    std::fs::create_dir_all(to).map_err(|e| err(to, &e))?;
    for e in std::fs::read_dir(from).map_err(|e| err(from, &e))? {
        let e = e.map_err(|e| err(from, &e))?;
        let (src, name) = (e.path(), e.file_name());
        let ft = e.file_type().map_err(|e| err(&src, &e))?;
        if ft.is_dir() {
            stage(&src, &to.join(&name), case)?;
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let bytes = std::fs::read(&src).map_err(|e| err(&src, &e))?;
        let bytes = match String::from_utf8(bytes) {
            Ok(text) => substitute(&text, case).into_bytes(),
            Err(e) => e.into_bytes(),
        };
        let name = name.to_string_lossy();
        if let Some(db) = name.strip_suffix(".sql").filter(|n| n.ends_with(".db")) {
            let sql = String::from_utf8(bytes).map_err(|e| err(&src, &e))?;
            rusqlite::Connection::open(to.join(db))
                .and_then(|c| c.execute_batch(&sql))
                .map_err(|e| err(&src, &e))?;
        } else {
            std::fs::write(to.join(&*name), bytes).map_err(|e| err(&src, &e))?;
        }
    }
    Ok(())
}

fn substitute(text: &str, case: &Path) -> String {
    text.replace("{{DATA}}", &case.join("data").display().to_string())
        .replace("{{CASE}}", &case.display().to_string())
}

fn proc_of(v: &Value) -> Result<ProcInfo, String> {
    let path = |k: &str| {
        v[k].as_str().map(|p| ProcPath {
            path: PathBuf::from(p),
            deleted: false,
        })
    };
    Ok(ProcInfo {
        pid: v["pid"]
            .as_u64()
            .and_then(|p| u32::try_from(p).ok())
            .ok_or("a proc needs a pid")?,
        ppid: v["ppid"]
            .as_u64()
            .and_then(|p| u32::try_from(p).ok())
            .unwrap_or(1),
        start: start_of(&v["start"])?,
        args: v["args"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        exe: path("exe"),
        cwd: path("cwd"),
    })
}

/// Compare expected rows with actual ones by id, on the expected rows' fields.
pub fn diff_rows(what: &str, expected: &[Value], actual: &[Value]) -> Vec<String> {
    let by_id = |rows: &[Value]| -> BTreeMap<String, Value> {
        rows.iter()
            .filter_map(|r| Some((r["id"].as_str()?.to_owned(), r.clone())))
            .collect()
    };
    let (want, got) = (by_id(expected), by_id(actual));
    let mut out = Vec::new();
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for id in actual.iter().filter_map(|r| r["id"].as_str()) {
        *seen.entry(id).or_default() += 1;
    }
    for (id, n) in seen.iter().filter(|(_, n)| **n > 1) {
        out.push(format!("{what} {id:?}: reported {n} times"));
    }
    for (id, w) in &want {
        let Some(g) = got.get(id) else {
            out.push(format!("{what} {id:?}: expected, not reported"));
            continue;
        };
        for (k, v) in w.as_object().into_iter().flatten() {
            let have = g.get(k).unwrap_or(&Value::Null);
            if have != v {
                out.push(format!("{what} {id:?}: {k}: expected {v}, got {have}"));
            }
        }
    }
    for id in got.keys().filter(|id| !want.contains_key(*id)) {
        out.push(format!("{what} {id:?}: reported, not expected"));
    }
    out
}

/// The first file a path setting grants with this extension (`.db`, `.log`), relative to it.
fn granted_file(m: &PluginManifest, ext: &str) -> Option<String> {
    m.settings.iter().find_map(|s| match &s.grants_read {
        super::manifest::Grant::Sub(subs) => subs.iter().find(|p| p.ends_with(ext)).cloned(),
        super::manifest::Grant::All(_) => None,
    })
}

/// Stage R1 pair `name` (module docs) into `to`: the store built, and `expected.json` in this
/// runner's own form.
pub(crate) fn stage_pair(
    m: &PluginManifest,
    fixtures: &Path,
    name: &str,
    to: &Path,
) -> Result<(), String> {
    let err = |p: &Path, e: &dyn std::fmt::Display| format!("{}: {e}", p.display());
    let db = granted_file(m, ".db").ok_or("R1 pairs need a path setting that grants a .db file")?;
    let log = granted_file(m, ".log");
    let sql_file = fixtures.join(format!("{name}.sql"));
    let cwd = to.join("projects/oc-proj");
    std::fs::create_dir_all(&cwd).map_err(|e| err(&cwd, &e))?;
    let (cwd, home) = (cwd.display().to_string(), to.display().to_string());
    let sql = std::fs::read_to_string(&sql_file)
        .map_err(|e| err(&sql_file, &e))?
        .replace("{{CWD_REL}}", cwd.trim_start_matches('/'))
        .replace("{{CWD}}", &cwd)
        .replace("{{HOME_REL}}", home.trim_start_matches('/'))
        .replace("{{HOME}}", &home)
        .replace("{{USER}}", "dev");
    let store = to.join("data").join(&db);
    if let Some(dir) = store.parent() {
        std::fs::create_dir_all(dir).map_err(|e| err(dir, &e))?;
    }
    rusqlite::Connection::open(&store)
        .and_then(|c| c.execute_batch(&sql))
        .map_err(|e| err(&sql_file, &e))?;
    let exp = read_json(&fixtures.join(format!("{name}.expected.json")))?;
    let sid = exp["session"].as_str().ok_or("no session")?;
    let program = m
        .cli_program
        .clone()
        .or_else(|| m.processes.first().map(|p| p.name.clone()))
        .unwrap_or_default();
    let mut index = json!({"id": sid, "cwd": cwd, "project": "oc-proj", "pid": null});
    let mut runs = Vec::new();
    for case in exp["cases"].as_array().ok_or("no cases")? {
        let want = &case["expect"];
        let now = case.get("now_ms").unwrap_or(&exp["now_ms"]).clone();
        let mut files = Map::new();
        if let Some(log) = &log {
            let lines: String = case["log"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|l| format!("{l}\n"))
                .collect();
            files.insert(format!("data/{log}"), json!(lines));
        }
        let (procs, live) = match case["process"]["start_ms"].as_i64() {
            Some(start) => {
                let status = match want["status"].as_str() {
                    Some("archived") => "idle",
                    Some(s) => s,
                    None => return Err(format!("{name}: a case without a status")),
                };
                let mut row = json!({
                    "id": sid,
                    "status": status,
                    "waiting_for": if status == "waiting" { want["waiting_for"].clone() } else { Value::Null },
                    "pid": 4242,
                    "started": start,
                });
                if status == "error" {
                    row["error_kind"] = want["detail"]["name"].clone();
                    row["api_status"] = want["detail"]["statusCode"].clone();
                }
                (
                    json!([{"pid": 4242, "args": [program, "-s", sid], "cwd": cwd, "start": start}]),
                    json!([row]),
                )
            }
            None => {
                if let Some(o) = want["outcome"].as_str() {
                    index["outcome"] = json!(match o {
                        "error" | "interrupted" => o,
                        _ => "ok",
                    });
                }
                (json!([]), json!([]))
            }
        };
        runs.push(json!({
            "name": case["name"],
            "now": now,
            "files": files,
            "procs": procs,
            "live": live,
        }));
    }
    let expected = json!({"index": [index], "runs": runs});
    let file = to.join("expected.json");
    std::fs::write(
        &file,
        serde_json::to_vec_pretty(&expected).unwrap_or_default(),
    )
    .map_err(|e| err(&file, &e))
}

fn run_case(
    cache: &Path,
    m: &PluginManifest,
    dir: &Path,
    hash: &str,
    case: &Path,
) -> Result<Vec<String>, String> {
    let expected = read_json(&case.join("expected.json"))?;
    let expected: Value = serde_json::from_str(&substitute(&expected.to_string(), case))
        .map_err(|e| format!("expected.json: {e}"))?;
    let settings = case_settings(m, case)?;
    let settings: Map<String, Value> =
        serde_json::from_str(&substitute(&Value::Object(settings).to_string(), case))
            .map_err(|e| format!("settings.json: {e}"))?;
    let mut cfg = Config::defaults(&Paths {
        home: case.to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    cfg.projects_root = case.join("projects");
    cfg.plugin_mut(m.id).settings = settings.clone();
    let mut runs = vec![json!({
        "name": "",
        "procs": expected["procs"],
        "live": expected["live"],
        "index": expected["index"],
    })];
    runs.extend(expected["runs"].as_array().into_iter().flatten().cloned());
    let fixture = Arc::new(Fixture::default());
    let host = Host::new(
        Runtime::find(cache.to_path_buf()),
        Arc::clone(&fixture) as Arc<dyn Platform>,
        Arc::new(|_: &str| {}),
    );
    host.register(PluginEntry {
        manifest: m.clone(),
        dir: dir.to_path_buf(),
        hash: hash.to_owned(),
        settings,
    });
    let mut diffs = Vec::new();
    for run in &runs {
        let r =
            table_of(&run["procs"]).and_then(|t| run_with(&host, &fixture, t, m, &cfg, case, run));
        let name = run["name"].as_str().unwrap_or_default();
        let tag = |d: String| {
            if name.is_empty() {
                d
            } else {
                format!("{name}: {d}")
            }
        };
        match r {
            Ok(d) => diffs.extend(d.into_iter().map(tag)),
            Err(e) => diffs.push(tag(e)),
        }
    }
    host.shutdown();
    Ok(diffs)
}

/// A run's `now`: RFC 3339 text or epoch ms; none for the real clock.
fn now_of(v: &Value) -> Result<Option<i64>, String> {
    Ok(start_of(v)?.and_then(|s| s.epoch_ms))
}

/// A run's `files`, written under the case folder.
fn write_files(case: &Path, files: &Value) -> Result<(), String> {
    for (rel, text) in files.as_object().into_iter().flatten() {
        let path = case.join(rel);
        if !path.starts_with(case)
            || Path::new(rel)
                .components()
                .any(|c| !matches!(c, std::path::Component::Normal(_)))
        {
            return Err(format!("files: {rel} must be inside the case folder"));
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let text = text
            .as_str()
            .ok_or_else(|| format!("files: {rel}: the content is text"))?;
        // A new file each run, renamed over the old one while that still holds its inode (so the
        // number isn't reused), as a rotated or recreated file is: a reader that kept its place
        // in the previous run's file starts over rather than read from mid-file.
        let mut tmp = path.clone().into_os_string();
        tmp.push(".new");
        let tmp = PathBuf::from(tmp);
        std::fs::write(&tmp, text).map_err(|e| format!("{}: {e}", tmp.display()))?;
        std::fs::rename(&tmp, &path).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(())
}

fn run_with(
    host: &Arc<Host>,
    fixture: &Fixture,
    table: Table,
    m: &PluginManifest,
    cfg: &Config,
    case: &Path,
    run: &Value,
) -> Result<Vec<String>, String> {
    let procs = table.procs.clone();
    fixture.set(table);
    write_files(case, &run["files"])?;
    let entry = host.entry(m.id.as_str()).ok_or("not registered")?;
    let mut p = PluginProvider::new(m.id, Arc::clone(host), entry, cfg);
    // One-shot: wait out the load rather than report it as still loading.
    p.load_wait = super::host::INIT_DEADLINE * 2;
    p.clock = now_of(&run["now"])?;
    let mut diffs = Vec::new();
    let index = p.index(Scan::Full).map_err(|e| format!("index: {e}"))?;
    let rows: Vec<Value> = index
        .sessions
        .iter()
        .map(|s| serde_json::to_value(s).unwrap_or(Value::Null))
        .collect();
    if let Some(want) = run["index"].as_array() {
        diffs.extend(diff_rows("index", want, &rows));
    }
    if let Some(want) = run["live"].as_array() {
        let live = p.live(fixture, &procs).map_err(|e| format!("live: {e}"))?;
        let rows: Vec<Value> = live
            .iter()
            .map(|l| serde_json::to_value(l).unwrap_or(Value::Null))
            .collect();
        diffs.extend(diff_rows("live", want, &rows));
    }
    Ok(diffs)
}

/// What kind of case a name under a fixtures dir is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum CaseKind {
    /// A folder with `expected.json`.
    Folder,
    /// An R1 pair (`X.sql`, `X.expected.json`).
    Pair,
    /// A Claude reader case (`X.json`, `super::claude_cases`).
    Claude,
}

/// The cases under `fixtures`, by name.
///
/// The Claude oracle folder (`tests/fixtures/claude`) holds its cases in `reader/` and
/// `divergences/`: a dir with no case of its own and those subfolders gives their cases, named
/// `reader/<case>` and `divergences/<case>`.
pub(crate) fn cases(fixtures: &Path) -> Result<Vec<(String, CaseKind)>, String> {
    let mut out = cases_in(fixtures, "")?;
    if out.is_empty() {
        for sub in ["reader", "divergences"] {
            if fixtures.join(sub).is_dir() {
                out.extend(cases_in(&fixtures.join(sub), &format!("{sub}/"))?);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The cases directly in `fixtures`, their names starting with `prefix`.
fn cases_in(fixtures: &Path, prefix: &str) -> Result<Vec<(String, CaseKind)>, String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(fixtures)
        .map_err(|e| format!("{}: {e}", fixtures.display()))?
        .flatten()
    {
        let p = e.path();
        let name = e.file_name().to_string_lossy().into_owned();
        if p.join("expected.json").is_file() {
            out.push((format!("{prefix}{name}"), CaseKind::Folder));
        } else if let Some(stem) = name.strip_suffix(".expected.json")
            && fixtures.join(format!("{stem}.sql")).is_file()
        {
            out.push((format!("{prefix}{stem}"), CaseKind::Pair));
        } else if let Some(stem) = name.strip_suffix(".json")
            && super::claude_cases::is_case(&p)
        {
            out.push((format!("{prefix}{stem}"), CaseKind::Claude));
        }
    }
    Ok(out)
}

/// Run plugin `dir` against every case under `fixtures`, with Deno's cache under `cache`.
pub fn run(dir: &Path, fixtures: &Path, cache: PathBuf) -> Result<Vec<CaseReport>, String> {
    let dir = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let m = PluginManifest::read(&dir, true).map_err(|e| e.to_string())?;
    let hash = super::trust::permission_hash(&dir, &m)?;
    let cases = cases(fixtures)?;
    if cases.is_empty() {
        return Err(format!(
            "no cases in {} (each is a folder with expected.json, or an X.sql and \
             X.expected.json pair, or a Claude reader case X.json)",
            fixtures.display()
        ));
    }
    let scratch = cache.join("cases");
    let mut out = Vec::new();
    for (name, kind) in cases {
        let staged = scratch.join(&name);
        let _ = std::fs::remove_dir_all(&staged);
        let diffs = std::fs::create_dir_all(&staged)
            .map_err(|e| format!("{}: {e}", staged.display()))
            .and_then(|()| {
                std::fs::canonicalize(&staged).map_err(|e| format!("{}: {e}", staged.display()))
            })
            .and_then(|staged| {
                match kind {
                    CaseKind::Pair => stage_pair(&m, fixtures, &name, &staged)?,
                    CaseKind::Folder => stage(&fixtures.join(&name), &staged, &staged)?,
                    CaseKind::Claude => {
                        let file = fixtures.join(format!("{name}.json"));
                        return super::claude_cases::run_case(
                            &cache, &m, &dir, &hash, &file, &staged,
                        );
                    }
                }
                run_case(&cache, &m, &dir, &hash, &staged)
            })
            .unwrap_or_else(|e| vec![e]);
        let _ = std::fs::remove_dir_all(&staged);
        out.push(CaseReport { name, diffs });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::testkit::{Tmp, deno, plugins_dir, test_plugin};

    #[test]
    fn the_claude_folder_gives_its_reader_and_divergence_cases() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/claude");
        let names: Vec<String> = cases(&root).unwrap().into_iter().map(|c| c.0).collect();
        assert!(names.iter().any(|n| n.starts_with("reader/")));
        assert!(names.iter().any(|n| n.starts_with("divergences/")));
        assert!(
            names
                .iter()
                .all(|n| !n.starts_with("sessions/") && !n.starts_with("schema/"))
        );
    }

    #[test]
    fn the_fixture_passes_and_a_case_built_to_differ_reports_each_difference() {
        if deno().is_none() {
            return;
        }
        let cache = Tmp::new("conf");
        let fixtures = plugins_dir().join("test/fixtures/sy_test");
        let r = run(&test_plugin("sy_test"), &fixtures, cache.path().join("rt")).unwrap();
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].diffs, Vec::<String>::new(), "{r:?}");

        let bad = Tmp::new("conf-bad");
        let case = bad.path().join("differs");
        std::fs::create_dir_all(case.join("data/sessions")).unwrap();
        std::fs::write(
            case.join("data/sessions/x.json"),
            r#"{"id": "x", "title": "actual"}"#,
        )
        .unwrap();
        std::fs::write(
            case.join("expected.json"),
            r#"{"index": [{"id": "x", "title": "wanted"}, {"id": "y"}]}"#,
        )
        .unwrap();
        let r = run(&test_plugin("sy_test"), bad.path(), cache.path().join("rt")).unwrap();
        assert_eq!(
            r[0].diffs,
            [
                r#"index "x": title: expected "wanted", got "actual""#,
                r#"index "y": expected, not reported"#,
            ]
        );
    }

    #[test]
    fn the_agy_plugin_passes_its_cases() {
        if deno().is_none() {
            return;
        }
        let cache = Tmp::new("conf-agy");
        let r = run(
            &plugins_dir().join("first-party/agy"),
            &plugins_dir().join("test/fixtures/agy"),
            cache.path().join("rt"),
        )
        .unwrap();
        assert!(r.len() >= 7, "{r:?}");
        for c in &r {
            assert_eq!(c.diffs, Vec::<String>::new(), "{}", c.name);
        }
    }

    /// Every agy case through the Rust reader and through the plugin: the same rows, field for
    /// field (`status_since` aside: each side says when it first saw the status).
    #[test]
    fn the_agy_plugin_reads_what_the_rust_reader_reads() {
        use crate::plugins::shadow::compare;
        use crate::providers::agy::Agy;
        if deno().is_none() {
            return;
        }
        let dir = std::fs::canonicalize(plugins_dir().join("first-party/agy")).unwrap();
        let m = PluginManifest::read(&dir, true).unwrap();
        let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
        let cache = Tmp::new("parity-agy");
        let fixtures = plugins_dir().join("test/fixtures/agy");
        let mut cases: Vec<PathBuf> = std::fs::read_dir(&fixtures)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        cases.sort();
        let mut runs_seen = 0;
        for case in cases {
            let name = case.file_name().unwrap().to_string_lossy().into_owned();
            let staged = cache.path().join(&name);
            std::fs::create_dir_all(&staged).unwrap();
            let staged = std::fs::canonicalize(&staged).unwrap();
            stage(&case, &staged, &staged).unwrap();
            let expected = read_json(&staged.join("expected.json")).unwrap();
            let settings = case_settings(&m, &staged).unwrap();
            let mut cfg = Config::defaults(&Paths {
                home: staged.clone(),
                claude_config_dir: None,
                xdg_config_home: None,
                xdg_data_home: None,
            });
            cfg.projects_root = staged.join("projects");
            cfg.agy_dir = staged.join("data");
            cfg.plugin_mut(m.id).settings = settings.clone();
            let fixture = Arc::new(Fixture::default());
            let host = Host::new(
                Runtime::find(cache.path().join("rt")),
                Arc::clone(&fixture) as Arc<dyn Platform>,
                Arc::new(|_: &str| {}),
            );
            host.register(PluginEntry {
                manifest: m.clone(),
                dir: dir.clone(),
                hash: hash.clone(),
                settings,
            });
            let mut runs = vec![json!({"procs": expected["procs"]})];
            runs.extend(expected["runs"].as_array().into_iter().flatten().cloned());
            for run in &runs {
                let what = format!("{name} | {}", run["name"]);
                let table = table_of(&run["procs"]).unwrap();
                let procs = table.procs.clone();
                fixture.set(table);
                let mut rust = Agy::new(&cfg);
                let entry = host.entry(m.id.as_str()).unwrap();
                let mut plugin = PluginProvider::new(m.id, Arc::clone(&host), entry, &cfg);
                plugin.load_wait = crate::plugins::host::INIT_DEADLINE * 2;
                let (ri, pi) = (
                    rust.index(Scan::Full).unwrap(),
                    plugin.index(Scan::Full).unwrap(),
                );
                assert!(!ri.sessions.is_empty(), "{what}");
                let r = compare(&ri.sessions, &pi.sessions);
                assert!(r.clean(), "{what}: index {r:?}");
                let (rl, pl) = (
                    rust.live(&*fixture, &procs).unwrap(),
                    plugin.live(&*fixture, &procs).unwrap(),
                );
                let statuses =
                    |l: &[crate::model::LiveSession]| -> Vec<(String, crate::model::LiveStatus)> {
                        l.iter().map(|x| (x.session.id.clone(), x.status)).collect()
                    };
                assert_eq!(statuses(&rl), statuses(&pl), "{what}");
                let rows = |l: Vec<crate::model::LiveSession>| -> Vec<crate::model::Session> {
                    l.into_iter()
                        .map(|x| crate::model::Session {
                            status_since: None,
                            ..x.session
                        })
                        .collect()
                };
                let r = compare(&rows(rl), &rows(pl));
                assert!(r.clean(), "{what}: live {r:?}");
                runs_seen += 1;
            }
            host.shutdown();
        }
        assert!(runs_seen >= 30, "{runs_seen}");
    }

    /// The agy plugin's incremental reads against the Rust reader's: transcript appends (a line
    /// still being written included), a replaced transcript, and summaries changed only in the
    /// WAL, then a removed row.
    #[test]
    fn the_agy_plugin_reads_changes_as_the_rust_reader_does() {
        use crate::plugins::shadow::compare;
        use crate::providers::agy::Agy;
        use std::io::Write as _;
        if deno().is_none() {
            return;
        }
        let dir = std::fs::canonicalize(plugins_dir().join("first-party/agy")).unwrap();
        let m = PluginManifest::read(&dir, true).unwrap();
        let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
        let cache = Tmp::new("incr-agy");
        let staged = cache.path().join("case");
        std::fs::create_dir_all(&staged).unwrap();
        let staged = std::fs::canonicalize(&staged).unwrap();
        stage(
            &plugins_dir().join("test/fixtures/agy/idle-final"),
            &staged,
            &staged,
        )
        .unwrap();
        let settings = case_settings(&m, &staged).unwrap();
        let mut cfg = Config::defaults(&Paths {
            home: staged.clone(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        cfg.projects_root = staged.join("projects");
        cfg.agy_dir = staged.join("data");
        cfg.plugin_mut(m.id).settings = settings.clone();
        let host = Host::new(
            Runtime::find(cache.path().join("rt")),
            Arc::new(Fixture::default()) as Arc<dyn Platform>,
            Arc::new(|_: &str| {}),
        );
        host.register(PluginEntry {
            manifest: m.clone(),
            dir,
            hash,
            settings,
        });
        let mut rust = Agy::new(&cfg);
        let entry = host.entry(m.id.as_str()).unwrap();
        let mut plugin = PluginProvider::new(m.id, Arc::clone(&host), entry, &cfg);
        plugin.load_wait = crate::plugins::host::INIT_DEADLINE * 2;
        let mut step = |what: &str, upserts: usize, removed: usize| {
            let scan = if what == "first" {
                Scan::Full
            } else {
                Scan::Changed
            };
            let (r, p) = (rust.index(scan).unwrap(), plugin.index(scan).unwrap());
            assert_eq!(
                (r.full, r.sessions.len(), r.removed.len()),
                (what == "first", upserts, removed),
                "{what}"
            );
            assert_eq!((p.full, &p.removed), (r.full, &r.removed), "{what}");
            let c = compare(&r.sessions, &p.sessions);
            assert!(c.clean(), "{what}: {c:?}");
        };
        step("first", 1, 0);
        step("unchanged", 0, 0);
        let id = "556bfe30-006e-4e8c-aca8-3c06ee06f97e";
        let t = staged.join(format!(
            "data/brain/{id}/.system_generated/logs/transcript.jsonl"
        ));
        let mut f = std::fs::OpenOptions::new().append(true).open(&t).unwrap();
        let prompt = r#"{"type":"USER_INPUT","created_at":"2026-10-07T19:40:00Z","content":"<USER_REQUEST>one more</USER_REQUEST>"}"#;
        let (head, tail) = prompt.split_at(30);
        f.write_all(head.as_bytes()).unwrap();
        step("a line still being written", 0, 0);
        f.write_all(format!("{tail}\n").as_bytes()).unwrap();
        f.write_all(b"not json\n").unwrap();
        f.write_all(
            br#"{"type":"PLANNER_RESPONSE","created_at":"2026-10-07T19:40:05Z","content":"done"}"#,
        )
        .unwrap();
        f.write_all(b"\n").unwrap();
        step("appended", 1, 0);
        std::fs::write(&t, format!("{prompt}\n")).unwrap();
        step("replaced, shorter", 1, 0);
        let db = rusqlite::Connection::open(staged.join("data/conversation_summaries.db")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        db.execute("UPDATE conversation_summaries SET title = 'Renamed'", [])
            .unwrap();
        assert!(staged.join("data/conversation_summaries.db-wal").exists());
        step("renamed in the WAL", 1, 0);
        db.execute("DELETE FROM conversation_summaries", [])
            .unwrap();
        step("removed", 0, 1);
        drop(db);
        host.shutdown();
    }

    fn opencode_fixtures() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode")
    }

    #[test]
    fn the_opencode_plugin_passes_its_cases() {
        if deno().is_none() {
            return;
        }
        let cache = Tmp::new("conf-opencode");
        let dir = plugins_dir().join("first-party/opencode");
        let mut r = run(&dir, &opencode_fixtures(), cache.path().join("rt")).unwrap();
        assert!(r.len() >= 12, "{r:?}");
        r.extend(
            run(
                &dir,
                &plugins_dir().join("test/fixtures/opencode"),
                cache.path().join("rt"),
            )
            .unwrap(),
        );
        for c in &r {
            assert_eq!(c.diffs, Vec::<String>::new(), "{}", c.name);
        }
    }

    /// The opencode plugin and the Rust reader over one staged case folder.
    struct OcRig {
        host: Arc<Host>,
        fixture: Arc<Fixture>,
        cfg: Config,
        m: PluginManifest,
        staged: PathBuf,
    }

    fn oc_rig(cache: &Path, name: &str, stage_it: impl FnOnce(&PluginManifest, &Path)) -> OcRig {
        let dir = std::fs::canonicalize(plugins_dir().join("first-party/opencode")).unwrap();
        let m = PluginManifest::read(&dir, true).unwrap();
        let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
        let staged = cache.join(name);
        std::fs::create_dir_all(&staged).unwrap();
        let staged = std::fs::canonicalize(&staged).unwrap();
        stage_it(&m, &staged);
        let settings = case_settings(&m, &staged).unwrap();
        let mut cfg = Config::defaults(&Paths {
            home: staged.clone(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        cfg.projects_root = staged.join("projects");
        cfg.opencode_dir = staged.join("data");
        cfg.plugin_mut(m.id).settings = settings.clone();
        let fixture = Arc::new(Fixture::default());
        let host = Host::new(
            Runtime::find(cache.join("rt")),
            Arc::clone(&fixture) as Arc<dyn Platform>,
            Arc::new(|_: &str| {}),
        );
        host.register(PluginEntry {
            manifest: m.clone(),
            dir,
            hash,
            settings,
        });
        OcRig {
            host,
            fixture,
            cfg,
            m,
            staged,
        }
    }

    impl OcRig {
        fn plugin(&self) -> PluginProvider {
            let entry = self.host.entry(self.m.id.as_str()).unwrap();
            let mut p = PluginProvider::new(self.m.id, Arc::clone(&self.host), entry, &self.cfg);
            p.load_wait = crate::plugins::host::INIT_DEADLINE * 2;
            p
        }
    }

    fn same_live(
        what: &str,
        rl: Vec<crate::model::LiveSession>,
        pl: Vec<crate::model::LiveSession>,
    ) {
        use crate::plugins::shadow::compare;
        let statuses =
            |l: &[crate::model::LiveSession]| -> Vec<(String, crate::model::LiveStatus)> {
                l.iter().map(|x| (x.session.id.clone(), x.status)).collect()
            };
        assert_eq!(statuses(&rl), statuses(&pl), "{what}");
        let rows = |l: Vec<crate::model::LiveSession>| -> Vec<crate::model::Session> {
            l.into_iter()
                .map(|x| crate::model::Session {
                    status_since: None,
                    ..x.session
                })
                .collect()
        };
        let r = compare(&rows(rl), &rows(pl));
        assert!(r.clean(), "{what}: live {r:?}");
    }

    /// Every opencode case (the R1 pairs and the argv cases) through the Rust reader and through
    /// the plugin, at the case's clock: the same rows, field for field (`status_since` aside).
    #[test]
    fn the_opencode_plugin_reads_what_the_rust_reader_reads() {
        use crate::plugins::shadow::compare;
        use crate::providers::opencode::Opencode;
        if deno().is_none() {
            return;
        }
        let cache = Tmp::new("parity-opencode");
        let mut all: Vec<(PathBuf, String, bool)> = Vec::new();
        for f in [
            opencode_fixtures(),
            plugins_dir().join("test/fixtures/opencode"),
        ] {
            for (name, kind) in cases(&f).unwrap() {
                all.push((f.clone(), name, kind == CaseKind::Pair));
            }
        }
        let mut runs_seen = 0;
        for (fixtures, name, pair) in all {
            let rig = oc_rig(cache.path(), &name, |m, staged| {
                if pair {
                    stage_pair(m, &fixtures, &name, staged).unwrap();
                } else {
                    stage(&fixtures.join(&name), staged, staged).unwrap();
                }
            });
            let expected = read_json(&rig.staged.join("expected.json")).unwrap();
            for run in expected["runs"].as_array().into_iter().flatten() {
                let what = format!("{name} | {}", run["name"]);
                write_files(&rig.staged, &run["files"]).unwrap();
                let table = table_of(&run["procs"]).unwrap();
                let procs = table.procs.clone();
                rig.fixture.set(table);
                let now = now_of(&run["now"]).unwrap().unwrap_or_else(|| {
                    i64::try_from(
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_millis(),
                    )
                    .unwrap_or(i64::MAX)
                });
                let mut rust = Opencode::new(&rig.cfg);
                let mut plugin = rig.plugin();
                plugin.clock = Some(now);
                let (ri, pi) = (
                    rust.index(Scan::Full).unwrap(),
                    plugin.index(Scan::Full).unwrap(),
                );
                assert!(!ri.sessions.is_empty(), "{what}");
                let r = compare(&ri.sessions, &pi.sessions);
                assert!(r.clean(), "{what}: index {r:?}");
                same_live(
                    &what,
                    rust.live_at(&*rig.fixture, &procs, now).unwrap(),
                    plugin.live(&*rig.fixture, &procs).unwrap(),
                );
                runs_seen += 1;
            }
            rig.host.shutdown();
        }
        assert!(runs_seen >= 40, "{runs_seen}");
    }

    /// The opencode plugin's incremental reads against the Rust reader's, on a store in WAL mode
    /// as opencode keeps it: a new turn, a rename, an archive, then a removed session.
    #[test]
    fn the_opencode_plugin_reads_changes_as_the_rust_reader_does() {
        use crate::plugins::shadow::compare;
        use crate::providers::opencode::Opencode;
        if deno().is_none() {
            return;
        }
        let cache = Tmp::new("incr-opencode");
        let rig = oc_rig(cache.path(), "case", |m, staged| {
            stage_pair(m, &opencode_fixtures(), "interrupted", staged).unwrap();
        });
        let db = rusqlite::Connection::open(rig.staged.join("data/opencode.db")).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
        let mut rust = Opencode::new(&rig.cfg);
        let mut plugin = rig.plugin();
        let mut step = |what: &str, upserts: usize, removed: usize| {
            let scan = if what == "first" {
                Scan::Full
            } else {
                Scan::Changed
            };
            let (r, p) = (rust.index(scan).unwrap(), plugin.index(scan).unwrap());
            assert_eq!(
                (r.full, r.sessions.len(), r.removed.len()),
                (what == "first", upserts, removed),
                "{what}"
            );
            assert_eq!((p.full, &p.removed), (r.full, &r.removed), "{what}");
            let c = compare(&r.sessions, &p.sessions);
            assert!(c.clean(), "{what}: {c:?}");
        };
        step("first", 1, 0);
        step("unchanged", 0, 0);
        let sid: String = db
            .query_row("SELECT id FROM session WHERE parent_id IS NULL", [], |r| {
                r.get(0)
            })
            .unwrap();
        let bump = |db: &rusqlite::Connection| {
            db.execute(
                "UPDATE event_sequence SET seq = seq + 1 WHERE aggregate_id = ?1",
                [&sid],
            )
            .unwrap();
        };
        let at: i64 = db
            .query_row("SELECT max(time_created) FROM message", [], |r| r.get(0))
            .unwrap();
        db.execute(
            "INSERT INTO message (id, session_id, time_created, time_updated, data) \
             VALUES ('msg_zz_new_turn', ?1, ?2, ?2, json_object('role', 'user', \
             'time', json_object('created', ?2)))",
            rusqlite::params![sid, at + 60_000],
        )
        .unwrap();
        db.execute(
            "INSERT INTO part (id, message_id, session_id, time_created, time_updated, data) \
             VALUES ('prt_zz_new_turn', 'msg_zz_new_turn', ?1, ?2, ?2, \
             json_object('type', 'text', 'text', 'Synthetic follow-up'))",
            rusqlite::params![sid, at + 60_000],
        )
        .unwrap();
        bump(&db);
        assert!(rig.staged.join("data/opencode.db-wal").exists());
        step("a new turn, in the WAL", 1, 0);
        db.execute("UPDATE session SET title = 'Renamed' WHERE id = ?1", [&sid])
            .unwrap();
        bump(&db);
        step("renamed", 1, 0);
        db.execute(
            "UPDATE session SET time_archived = ?2 WHERE id = ?1",
            rusqlite::params![sid, at + 120_000],
        )
        .unwrap();
        bump(&db);
        step("archived", 1, 0);
        db.execute_batch(
            "DELETE FROM part; DELETE FROM message; DELETE FROM session; \
                          DELETE FROM event_sequence;",
        )
        .unwrap();
        step("removed", 0, 1);
        drop(db);
        rig.host.shutdown();
    }

    fn claude_fixtures(sub: &str) -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude")
            .join(sub)
    }

    /// Every Claude reader case (ccsession's expectations) and divergence, steps included,
    /// through the claude_code plugin (SY-44.6 AC 1).
    #[test]
    fn the_claude_code_plugin_passes_the_reader_cases() {
        if deno().is_none() {
            return;
        }
        let cache = Tmp::new("conf-claude");
        for (sub, n) in [("reader", 24), ("divergences", 5)] {
            let r = run(
                &plugins_dir().join("first-party/claude_code"),
                &claude_fixtures(sub),
                cache.path().join("rt"),
            )
            .unwrap();
            assert_eq!(r.len(), n, "{sub}: {r:?}");
            let failed: Vec<String> = r
                .iter()
                .filter(|c| !c.diffs.is_empty())
                .map(|c| format!("{}:\n  {}", c.name, c.diffs.join("\n  ")))
                .collect();
            assert!(failed.is_empty(), "{sub}:\n{}", failed.join("\n"));
        }
    }

    /// `procs` plus two Claude desktop main processes: the default instance (pid 100, the parent
    /// of every process in `procs`) and `Claude-personal` (pid 90, by `--user-data-dir`), each
    /// with a helper that isn't a main process.
    fn desktop_mains(home: &Path, procs: &[ProcInfo]) -> Vec<ProcInfo> {
        let root = home.join("Library/Application Support");
        let main = |pid: u32, extra: &[String]| {
            let (exe, argv0) = if cfg!(target_os = "linux") {
                (
                    "/usr/bin/claude-desktop".to_owned(),
                    "claude-desktop".to_owned(),
                )
            } else {
                let e = "/Applications/Claude.app/Contents/MacOS/Claude".to_owned();
                (e.clone(), e)
            };
            let mut args = vec![argv0];
            args.extend(extra.iter().cloned());
            ProcInfo {
                pid,
                ppid: 1,
                start: Some(crate::platform::ProcStart {
                    epoch_ms: Some(1_700_000_000_000),
                    ticks: Some(1),
                }),
                args,
                exe: Some(crate::platform::ProcPath {
                    path: PathBuf::from(exe),
                    deleted: false,
                }),
                cwd: None,
            }
        };
        let personal = format!("--user-data-dir={}", root.join("Claude-personal").display());
        let mut out = vec![
            main(90, std::slice::from_ref(&personal)),
            main(91, &[personal, "--type=renderer".into()]),
            main(100, &[]),
            main(101, &["--type=gpu-process".into()]),
        ];
        out.extend(procs.iter().map(|p| ProcInfo {
            ppid: 100,
            ..p.clone()
        }));
        out
    }

    /// Every Claude case through the Rust reader and through the plugin, on the same files and
    /// process table: the same index rows, live rows and statuses field for field, the same
    /// owners, and the same deltas for each step.
    #[test]
    fn the_claude_code_plugin_reads_what_the_rust_reader_reads() {
        use crate::plugins::claude_cases as cc;
        use crate::plugins::shadow::compare;
        use crate::providers::claude_code::ClaudeCode;
        if deno().is_none() {
            return;
        }
        let dir = std::fs::canonicalize(plugins_dir().join("first-party/claude_code")).unwrap();
        let m = PluginManifest::read(&dir, true).unwrap();
        let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
        let cache = Tmp::new("parity-claude");
        let mut seen = (0, 0);
        let mut running = 0;
        for sub in ["reader", "divergences"] {
            let fixtures = claude_fixtures(sub);
            for (name, kind) in cases(&fixtures).unwrap() {
                assert_eq!(kind, CaseKind::Claude, "{name}");
                let file = fixtures.join(format!("{name}.json"));
                let home = cache.path().join(sub).join(&name);
                std::fs::create_dir_all(&home).unwrap();
                let home = std::fs::canonicalize(&home).unwrap();
                let laid = cc::lay(&file, &home, &m).unwrap();
                let (host, fixture) =
                    cc::host_for(&cache.path().join("rt"), &m, &dir, &hash, &laid.settings);
                let procs = cc::table().procs;
                let mut rust = ClaudeCode::new(&laid.cfg);
                let mut plugin = cc::provider(&host, &m, &laid.cfg).unwrap();
                let (ri, pi) = (
                    rust.index(Scan::Changed).unwrap(),
                    plugin.index(Scan::Changed).unwrap(),
                );
                let r = compare(&ri.sessions, &pi.sessions);
                assert!(r.clean(), "{name}: index {r:?}");
                let (rl, pl) = (
                    rust.live(&*fixture, &procs).unwrap(),
                    plugin.live(&*fixture, &procs).unwrap(),
                );
                let statuses =
                    |l: &[crate::model::LiveSession]| -> Vec<(String, crate::model::LiveStatus)> {
                        let mut v: Vec<_> =
                            l.iter().map(|x| (x.session.id.clone(), x.status)).collect();
                        v.sort_by(|a, b| a.0.cmp(&b.0));
                        v
                    };
                assert_eq!(statuses(&rl), statuses(&pl), "{name}");
                let rows = |l: &[crate::model::LiveSession]| -> Vec<crate::model::Session> {
                    l.iter().map(|x| x.session.clone()).collect()
                };
                let r = compare(&rows(&rl), &rows(&pl));
                assert!(r.clean(), "{name}: live {r:?}");
                // Owners, against the case's process table.
                let all: Vec<&crate::model::Session> = ri
                    .sessions
                    .iter()
                    .chain(rl.iter().map(|l| &l.session))
                    .collect();
                let pall: Vec<&crate::model::Session> = pi
                    .sessions
                    .iter()
                    .chain(pl.iter().map(|l| &l.session))
                    .collect();
                assert_eq!(
                    rust.owners(&all, &procs),
                    plugin.owners(&pall, &procs),
                    "{name}: owners"
                );
                // And with two desktop instances running, the live process under the default one.
                let mains = desktop_mains(&home, &procs);
                fixture.set(Table {
                    procs: mains.clone(),
                    ..Table::default()
                });
                let (ro, po) = (rust.owners(&all, &mains), plugin.owners(&pall, &mains));
                assert_eq!(ro, po, "{name}: owners with instances running");
                running += ro.iter().flatten().filter(|o| o.pid.is_some()).count();
                fixture.set(cc::table());
                seen.0 += 1;
                // The steps, on these two providers.
                for n in 0..cc::steps(&laid) {
                    cc::apply_step(&laid, n).unwrap();
                    let (rd, pd) = (
                        rust.index(Scan::Changed).unwrap(),
                        plugin.index(Scan::Changed).unwrap(),
                    );
                    assert_eq!(
                        (rd.full, &rd.removed),
                        (pd.full, &pd.removed),
                        "{name} step {n}"
                    );
                    let r = compare(&rd.sessions, &pd.sessions);
                    assert!(r.clean(), "{name} step {n}: {r:?}");
                    seen.1 += 1;
                }
                host.shutdown();
            }
        }
        assert_eq!(seen, (29, 9));
        assert!(running >= 10, "{running} owners with a running instance");
    }

    #[test]
    fn unknown_manifest_fields_fail_the_test() {
        let t = Tmp::new("conf-strict");
        let dir = t.path().join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let mut m = crate::plugins::manifest::tests::sample();
        m["surprise"] = serde_json::json!(1);
        std::fs::write(dir.join("switchyard-plugin.json"), m.to_string()).unwrap();
        std::fs::write(dir.join("plugin.ts"), "export default {};\n").unwrap();
        let e = run(&dir, t.path(), t.path().join("rt")).unwrap_err();
        assert!(e.contains("surprise"), "{e}");
    }
}
