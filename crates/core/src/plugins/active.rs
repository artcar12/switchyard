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
        if i.ready()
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
/// the rest leave both.
pub fn load(
    cfg: &Config,
    approvals: &[(String, PluginApproval)],
    dirs: PluginDirs,
    host: Arc<Host>,
) -> Arc<Active> {
    let installed = trust::resolve(trust::discover(&dirs), approvals, cfg);
    let mut list = Vec::new();
    let mut ready = Vec::new();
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
        list.push((registry_manifest(m), hash.clone()));
    }
    for (id, _) in registry::plugin_keys() {
        if !ready.iter().any(|r| r == id.as_str()) {
            host.unregister(id.as_str());
        }
    }
    registry::set_plugins(list);
    let active = Arc::new(Active {
        host,
        dirs,
        installed,
    });
    *ACTIVE.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::clone(&active));
    active
}
