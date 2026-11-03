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
//! is built into the SQLite file `X.db`.
//!
//! The manifest is read strictly: unknown fields are an error here, and ignored in the app.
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
    open: BTreeMap<u32, Vec<PathBuf>>,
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
        let r = table_of(&run["procs"]).and_then(|t| run_with(&host, &fixture, t, m, &cfg, run));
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

fn run_with(
    host: &Arc<Host>,
    fixture: &Fixture,
    table: Table,
    m: &PluginManifest,
    cfg: &Config,
    run: &Value,
) -> Result<Vec<String>, String> {
    let procs = table.procs.clone();
    fixture.set(table);
    let entry = host.entry(m.id.as_str()).ok_or("not registered")?;
    let mut p = PluginProvider::new(m.id, Arc::clone(host), entry, cfg);
    // One-shot: wait out the load rather than report it as still loading.
    p.load_wait = super::host::INIT_DEADLINE * 2;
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

/// Run plugin `dir` against every case under `fixtures`, with Deno's cache under `cache`.
pub fn run(dir: &Path, fixtures: &Path, cache: PathBuf) -> Result<Vec<CaseReport>, String> {
    let dir = std::fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let m = PluginManifest::read(&dir, true).map_err(|e| e.to_string())?;
    let hash = super::trust::permission_hash(&dir, &m)?;
    let mut cases: Vec<PathBuf> = std::fs::read_dir(fixtures)
        .map_err(|e| format!("{}: {e}", fixtures.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join("expected.json").is_file())
        .collect();
    cases.sort();
    if cases.is_empty() {
        return Err(format!(
            "no cases in {} (each is a folder with expected.json)",
            fixtures.display()
        ));
    }
    let scratch = cache.join("cases");
    let mut out = Vec::new();
    for case in cases {
        let name = case
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let staged = scratch.join(&name);
        let _ = std::fs::remove_dir_all(&staged);
        let diffs = std::fs::create_dir_all(&staged)
            .map_err(|e| format!("{}: {e}", staged.display()))
            .and_then(|()| {
                std::fs::canonicalize(&staged).map_err(|e| format!("{}: {e}", staged.display()))
            })
            .and_then(|staged| {
                stage(&case, &staged, &staged)?;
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
