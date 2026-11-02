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
//!   `cwd`, and `open_files` for a plugin that asks for them; synthetic), filtered to what the
//!   manifest matches as in the app. It is the whole machine for the case: pid lookups,
//!   ancestors and open files come from it, never from the machine running the test.
//!
//! The manifest is read strictly: unknown fields are an error here, and ignored in the app.
//! Fixtures are synthetic, so differences are reported with their values.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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

fn read_json(p: &Path) -> Result<Value, String> {
    let text = std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", p.display()))
}

fn case_settings(m: &PluginManifest, case: &Path) -> Result<Map<String, Value>, String> {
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

/// A case's process table as the platform: nothing about the real machine reaches a case.
struct Fixture {
    procs: Vec<ProcInfo>,
    open: BTreeMap<u32, Vec<PathBuf>>,
}

impl Fixture {
    fn get(&self, pid: u32) -> Option<&ProcInfo> {
        self.procs.iter().find(|p| p.pid == pid)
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
        Some(self.procs.clone())
    }
    fn parent_pid(&self, pid: u32) -> Option<u32> {
        Some(self.get(pid)?.ppid)
    }
    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        Some(self.get(pid)?.args.clone())
    }
    fn exe(&self, pid: u32) -> Option<ProcPath> {
        self.get(pid)?.exe.clone()
    }
    fn cwd(&self, pid: u32) -> Option<ProcPath> {
        self.get(pid)?.cwd.clone()
    }
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        self.open.get(&pid).cloned()
    }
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
        start: None,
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
    let settings = case_settings(m, case)?;
    let mut cfg = Config::defaults(&Paths {
        home: case.to_path_buf(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    cfg.projects_root = case.join("projects");
    cfg.plugin_mut(m.id).settings = settings.clone();
    let mut procs = Vec::new();
    let mut open = BTreeMap::new();
    for v in expected["procs"].as_array().into_iter().flatten() {
        let p = proc_of(v)?;
        let files: Vec<PathBuf> = v["open_files"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect();
        if !files.is_empty() {
            open.insert(p.pid, files);
        }
        procs.push(p);
    }
    let fixture = Arc::new(Fixture {
        procs: procs.clone(),
        open,
    });
    let host = Host::new(
        Runtime::find(cache.to_path_buf()),
        Arc::clone(&fixture) as Arc<dyn Platform>,
        Arc::new(|_: &str| {}),
    );
    let r = run_with(
        &host, &fixture, m, dir, hash, &cfg, settings, &expected, &procs,
    );
    host.shutdown();
    r
}

#[allow(clippy::too_many_arguments)]
fn run_with(
    host: &Arc<Host>,
    fixture: &Fixture,
    m: &PluginManifest,
    dir: &Path,
    hash: &str,
    cfg: &Config,
    settings: Map<String, Value>,
    expected: &Value,
    procs: &[ProcInfo],
) -> Result<Vec<String>, String> {
    host.register(PluginEntry {
        manifest: m.clone(),
        dir: dir.to_path_buf(),
        hash: hash.to_owned(),
        settings,
    });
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
    if let Some(want) = expected["index"].as_array() {
        diffs.extend(diff_rows("index", want, &rows));
    }
    if let Some(want) = expected["live"].as_array() {
        let live = p.live(fixture, procs).map_err(|e| format!("live: {e}"))?;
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
    let mut out = Vec::new();
    for case in cases {
        let case = std::fs::canonicalize(&case).unwrap_or(case);
        let name = case
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let diffs = run_case(&cache, &m, &dir, &hash, &case).unwrap_or_else(|e| vec![e]);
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
