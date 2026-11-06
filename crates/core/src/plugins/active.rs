//! The plugins in effect: found (`trust::discover`), resolved against approvals and the config
//! (`trust::resolve`), and those that may load registered with the plugin host and the provider
//! registry. The app (and the CLI) call `load` at start and again after an approval, a revoke or
//! a config change; the engine sees the registry's `generation` move and builds providers again.

use std::path::PathBuf;
use std::sync::{Arc, OnceLock, PoisonError, RwLock};

use super::host::{Host, Log, PluginEntry, Runtime};
use super::manifest::{PluginManifest, SettingType};
use super::trust::{self, Installed, PluginDirs, State};
use crate::model::{Config, ProviderId};
use crate::providers::registry::{self, Build, Manifest, SettingDef, SettingKind};
use crate::store::PluginApproval;

/// What `load` found.
pub struct Active {
    pub host: Arc<Host>,
    pub dirs: PluginDirs,
    pub installed: Vec<Installed>,
}

impl Active {
    /// A plugin's state, with what the host learned since (an `initialize` that answered another
    /// protocol, a refused import).
    pub fn state(&self, i: &Installed) -> State {
        if (i.ready() || i.beside_rust())
            && let Some(why) = self.host.blocked(&i.id)
        {
            return match why.strip_prefix("incompatible: ") {
                Some(m) => State::Incompatible(m.to_owned()),
                None => State::Invalid(why),
            };
        }
        i.state.clone()
    }
}

static ACTIVE: RwLock<Option<Arc<Active>>> = RwLock::new(None);
/// One `load` at a time (the engine thread's periodic one and the api's after an approval).
static LOADING: std::sync::Mutex<()> = std::sync::Mutex::new(());
static HOST: OnceLock<Arc<Host>> = OnceLock::new();

/// The app's plugin host: one per process, started (lazily: no Deno runs until a plugin is
/// called) with its cache under `cache`.
pub fn host(cache: PathBuf, log: Log) -> Arc<Host> {
    Arc::clone(HOST.get_or_init(|| {
        Host::new(
            Runtime::find(cache),
            Arc::new(crate::platform::native()),
            log,
        )
    }))
}

/// The plugins in effect now, if `load` has run.
pub fn get() -> Option<Arc<Active>> {
    ACTIVE
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// The host and entry serving plugin `id`, when it is loaded.
pub fn serving(id: ProviderId) -> Option<(Arc<Host>, Arc<PluginEntry>)> {
    let a = get()?;
    let e = a.host.entry(id.as_str())?;
    Some((Arc::clone(&a.host), e))
}

/// `load` again with the folders and host of the last one (after an approval or revoke, or on
/// the app's periodic look at the plugin folders). `None` when `load` never ran (no app).
pub fn reload(cfg: &Config, approvals: &[(String, PluginApproval)]) -> Option<Arc<Active>> {
    let a = get()?;
    Some(load(cfg, approvals, a.dirs.clone(), Arc::clone(&a.host)))
}

/// The plugin folders for a config dir: third-party under `<config dir>/plugins`, first-party
/// bundled with the app (none in P2).
pub fn dirs(config_dir: Option<PathBuf>) -> PluginDirs {
    PluginDirs {
        first_party: Runtime::find_dir().map(|d| d.join("first-party")),
        third_party: config_dir.map(|d| d.join(trust::THIRD_PARTY_DIR)),
    }
}

fn leak(s: &str) -> &'static str {
    Box::leak(s.to_owned().into_boxed_str())
}

/// The registry's manifest for a plugin's.
pub fn registry_manifest(m: &PluginManifest) -> Manifest {
    let caps: Vec<_> = m.capabilities.clone();
    let dirs: Vec<&'static str> = m.worktree_dirs.iter().map(|d| leak(d)).collect();
    let mut procs: Vec<&'static str> = Vec::new();
    for p in &m.processes {
        let n = leak(&p.name);
        if !procs.contains(&n) {
            procs.push(n);
        }
    }
    let settings: Vec<SettingDef> = m
        .settings
        .iter()
        .map(|s| SettingDef {
            name: leak(&s.name),
            kind: match s.kind {
                SettingType::Path => SettingKind::Path,
                SettingType::Paths => SettingKind::Paths,
            },
        })
        .collect();
    let labels: Vec<(&'static str, &'static str)> = m
        .ext_labels
        .iter()
        .map(|(k, v)| (leak(k), leak(v)))
        .collect();
    Manifest {
        id: m.id,
        name: leak(&m.name),
        tag: leak(&m.tag),
        color: leak(&m.color),
        capabilities: Box::leak(caps.into_boxed_slice()),
        cli_program: leak(m.cli_program.as_deref().unwrap_or("")),
        app_name: None,
        summary_template: leak(&m.summary_template()),
        summary_reply: m.summary_reply,
        worktree_dirs: Box::leak(dirs.into_boxed_slice()),
        processes: Box::leak(procs.into_boxed_slice()),
        settings: Box::leak(settings.into_boxed_slice()),
        ext_labels: Box::leak(labels.into_boxed_slice()),
        instance_tag: None,
        account_tag: None,
        instance_wording: None,
        account_wording: None,
        archive: None,
        builder: Build::Plugin,
    }
}

/// Find, resolve and register the plugins: those that may load go to `host` and the registry,
/// first-party ones (shadows and readers) to `host` only, the rest leave both. The first-party
/// agents whose plugin reads them go to the registry's readers (`registry::set_readers`) while
/// the host can run them (Deno found, the plugin not marked incompatible), so a plugin that can't
/// run leaves its agent to the Rust reader until it can. A refusal doesn't: it stands only
/// `REFUSED_FOR` and is checked again at the plugin's next call, which a Rust reader would never
/// make; the paired slot keeps the agent's rows meanwhile (`paired::pick`).
pub fn load(
    cfg: &Config,
    approvals: &[(String, PluginApproval)],
    dirs: PluginDirs,
    host: Arc<Host>,
) -> Arc<Active> {
    let _one = LOADING.lock().unwrap_or_else(PoisonError::into_inner);
    let installed = trust::resolve(trust::discover(&dirs), approvals, cfg);
    let kept = registry::plugin_keys();
    let mut list = Vec::new();
    let mut ready = Vec::new();
    let mut shadows = Vec::new();
    let mut readers = Vec::new();
    for i in installed.iter().filter(|i| i.beside_rust()) {
        let (Some(m), Some(hash)) = (&i.manifest, &i.hash) else {
            continue;
        };
        host.register(PluginEntry {
            manifest: m.clone(),
            dir: i.dir.clone(),
            hash: hash.clone(),
            settings: cfg
                .plugin(m.id)
                .map(|p| p.settings.clone())
                .unwrap_or_default(),
        });
        shadows.push(m.id.as_str().to_owned());
        if i.reader() && host.runtime().is_ok() && !host.incompatible(m.id.as_str()) {
            readers.push((m.id, hash.clone()));
        }
    }
    for i in installed.iter().filter(|i| i.ready()) {
        let (Some(m), Some(hash)) = (&i.manifest, &i.hash) else {
            continue;
        };
        let settings = cfg
            .plugin(m.id)
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        host.register(PluginEntry {
            manifest: m.clone(),
            dir: i.dir.clone(),
            hash: hash.clone(),
            settings,
        });
        ready.push(m.id.as_str().to_owned());
        // The registry keeps a manifest it has under the same key; building one leaks its
        // strings, so only a new or changed plugin gets one built.
        let same = kept.iter().any(|(id, k)| *id == m.id && k == hash);
        let manifest = match registry::manifest(m.id).filter(|_| same) {
            Some(had) => had.clone(),
            None => registry_manifest(m),
        };
        list.push((manifest, hash.clone()));
    }
    for (id, _) in registry::plugin_keys() {
        if !ready.iter().any(|r| r == id.as_str()) {
            host.unregister(id.as_str());
        }
    }
    for id in crate::providers::FIRST_PARTY {
        if !shadows.iter().any(|s| s == id.as_str()) {
            host.unregister(id.as_str());
        }
    }
    registry::set_plugins(list);
    if let Some(data) = dirs
        .third_party
        .as_deref()
        .and_then(std::path::Path::parent)
    {
        write_readers(data, &readers);
    }
    registry::set_readers(readers);
    let active = Arc::new(Active {
        host,
        dirs,
        installed,
    });
    *ACTIVE.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&active));
    active
}

/// The file in the app's data dir naming the first-party agents its plugins read as of its last
/// plugin load (SY-44.7.2), so `switchyard doctor` reports what the app does rather than guess
/// from its own shell (which may find Deno where the app doesn't, or the other way round, and
/// can't see a plugin the app blocked).
pub const READERS_FILE: &str = "plugin-readers.json";

#[derive(serde::Serialize, serde::Deserialize, PartialEq)]
struct ReadersFile {
    readers: Vec<String>,
}

fn write_readers(data: &std::path::Path, readers: &[(ProviderId, String)]) {
    let now = ReadersFile {
        readers: readers
            .iter()
            .map(|(id, _)| id.as_str().to_owned())
            .collect(),
    };
    let file = data.join(READERS_FILE);
    if app_readers(data).as_ref() == Some(&now.readers) {
        return;
    }
    let tmp = data.join(format!("{READERS_FILE}.tmp"));
    if let Ok(text) = serde_json::to_vec(&now) {
        let _ = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &file));
    }
}

/// The first-party agents the app's plugins read as of its last plugin load (`READERS_FILE`);
/// `None` when the app hasn't written it (not run since P6, or another data dir).
pub fn app_readers(data: &std::path::Path) -> Option<Vec<String>> {
    let text = std::fs::read(data.join(READERS_FILE)).ok()?;
    serde_json::from_slice::<ReadersFile>(&text)
        .ok()
        .map(|f| f.readers)
}

/// What approving a plugin grants it, one line each, for the approval screen and
/// `switchyard plugin approve` (design §10): its read and write roots as they resolve now, the
/// processes it sees, the program it runs, its deep-link schemes, and that it can tell whether
/// any pid runs.
pub fn grants(
    m: &PluginManifest,
    user: &serde_json::Map<String, serde_json::Value>,
) -> Vec<String> {
    use super::roots::{ProcessEnv, read_roots, write_roots};
    let mut out = Vec::new();
    let show = |r: &super::roots::Roots| -> Vec<String> {
        r.specs
            .iter()
            .map(|s| match &s.subs {
                None => s.path.display().to_string(),
                Some(subs) => format!("{} (only {})", s.path.display(), subs.join(", ")),
            })
            .collect()
    };
    let read = show(&read_roots(m, user, &ProcessEnv));
    let write = show(&write_roots(m, user, &ProcessEnv));
    out.push(if read.is_empty() {
        "reads no files".to_owned()
    } else {
        format!(
            "reads your session transcripts and every other file under: {}",
            read.join("; ")
        )
    });
    if !write.is_empty() {
        out.push(format!("writes under: {}", write.join("; ")));
    }
    if !m.processes.is_empty() {
        let names: Vec<String> = m
            .processes
            .iter()
            .map(|p| match &p.argv {
                Some(a) => format!("{} ({a})", p.name),
                None => p.name.clone(),
            })
            .collect();
        out.push(format!(
            "sees the argv, executable and working folder of processes named: {}{}",
            names.join(", "),
            if m.open_files {
                ", and their open files"
            } else {
                ""
            }
        ));
    }
    out.push(
        "can tell whether any process id is running and see its parent chain (pids, start times, \
         executables)"
            .to_owned(),
    );
    if let Some(p) = &m.cli_program {
        use crate::providers::registry::Capability;
        let uses: Vec<&str> = [
            (Capability::Resume, "resume sessions"),
            (Capability::Summaries, "write summaries"),
        ]
        .iter()
        .filter(|(c, _)| m.has(*c))
        .map(|(_, w)| *w)
        .collect();
        if !uses.is_empty() {
            out.push(format!("runs `{p}` to {}", uses.join(" and ")));
        }
    }
    if let Some(n) = &m.native_open {
        out.push(format!(
            "opens links starting with: {}",
            n.schemes
                .iter()
                .map(|s| format!("{s}:"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    out
}

#[cfg(test)]
mod readers_tests {
    use super::*;

    #[test]
    fn the_app_s_readers_are_written_for_doctor() {
        let t = super::super::testkit::Tmp::new("readers-file");
        assert_eq!(app_readers(t.path()), None);
        let agy = crate::providers::agy::ID;
        write_readers(t.path(), &[(agy, "hash".into())]);
        assert_eq!(app_readers(t.path()), Some(vec!["agy".to_owned()]));
        write_readers(t.path(), &[]);
        assert_eq!(app_readers(t.path()), Some(Vec::new()));
    }
}
