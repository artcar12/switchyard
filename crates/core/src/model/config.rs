//! The hand-edited config file (spec §3 Config file): `config.json` next to the DB in the app data
//! dir. The app watches it and reloads; `switchyard doctor` validates it. Defaults are generic;
//! personal rules never enter the repo. Not exported to TS: the UI only opens the file.
//!
//! Unknown keys are an error, so a typo fails loudly instead of being ignored. Paths are resolved
//! once, at load (`Config::parse`, `Config::defaults`): a missing or empty path gets its default,
//! and a leading `~/` expands to the home dir. Use sites read the resolved `PathBuf`s as they are.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::{Class, ProviderId};
use crate::providers::registry;

/// File name inside the app data dir.
pub const CONFIG_FILE: &str = "config.json";

/// The environment the defaults come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    pub home: PathBuf,
    /// `CLAUDE_CONFIG_DIR`, if set and non-empty.
    pub claude_config_dir: Option<PathBuf>,
    /// `XDG_CONFIG_HOME`, if set and non-empty (Linux: where the Claude desktop data dir lives).
    pub xdg_config_home: Option<PathBuf>,
    /// `XDG_DATA_HOME`, if set and non-empty (opencode's store on both OSes; Linux: the app's data
    /// dir).
    pub xdg_data_home: Option<PathBuf>,
}

impl Paths {
    /// From `HOME` and `CLAUDE_CONFIG_DIR`. `None` when `HOME` is unset or empty.
    pub fn from_env() -> Option<Paths> {
        Self::from_vars(
            std::env::var_os("HOME"),
            std::env::var_os("CLAUDE_CONFIG_DIR"),
            std::env::var_os("XDG_CONFIG_HOME"),
            std::env::var_os("XDG_DATA_HOME"),
        )
    }

    fn from_vars(
        home: Option<OsString>,
        claude: Option<OsString>,
        xdg: Option<OsString>,
        xdg_data: Option<OsString>,
    ) -> Option<Paths> {
        let nonempty = |v: Option<OsString>| v.filter(|v| !v.is_empty()).map(PathBuf::from);
        Some(Paths {
            home: nonempty(home)?,
            claude_config_dir: nonempty(claude),
            xdg_config_home: nonempty(xdg),
            xdg_data_home: nonempty(xdg_data),
        })
    }

    /// `${XDG_DATA_HOME:-~/.local/share}`.
    fn xdg_data(&self) -> PathBuf {
        self.xdg_data_home
            .clone()
            .unwrap_or_else(|| self.home.join(".local").join("share"))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default = "Config::unresolved", deny_unknown_fields)]
pub struct Config {
    /// Root of the user's repos; a session's project is the first path segment under it
    /// (ccsession `project_of`). Default `~/Projects`.
    pub projects_root: PathBuf,
    /// The private cwd summary runs use (spec §2 Summaries): sessions there, and processes running
    /// there, are never user sessions. Default `summaries` in the release app's data dir (macOS
    /// `~/Library/Application Support/com.artcar12.switchyard`, Linux
    /// `${XDG_DATA_HOME:-~/.local/share}/com.artcar12.switchyard`).
    pub summary_dir: PathBuf,
    /// Deprecated (spec §2 Classification): repo names that classify as work, any other repo
    /// being personal, used only while the shared project-classes file
    /// (`~/.config/project-classes.json`, `model::project_classes`) doesn't exist. The owner moves
    /// these into that file with `switchyard classes migrate`.
    pub work_repos: Vec<String>,
    /// Account label by desktop instance (data dir name). Unlisted instances keep their name.
    pub instance_accounts: BTreeMap<String, String>,
    /// Account label for sessions with no desktop instance.
    pub cli_account: String,
    /// Class by account, used only when a session has no project.
    pub account_class: BTreeMap<String, Class>,
    /// Class for a session with no project and an unlisted account.
    pub default_class: Class,
    /// The provider that runs every summary while it is on and has a template (plugin design §8;
    /// it replaced the hard-coded agy). Null: each project's summaries run with the agent of its
    /// newest session that has one, then the first in registry order. Installs upgraded from
    /// before plugins get `agy`, so nothing changes for them.
    pub summary_provider: Option<ProviderId>,
    /// Folders inside a repo that hold its worktrees: a cwd under `<repo>/<dir>/<name>` belongs
    /// to `<repo>`'s project. Null: the enabled providers' own (`.claude/worktrees`).
    pub worktree_dirs: Option<Vec<String>>,
    /// Per provider: whether it is on, its settings (each provider's own, `providers::registry`),
    /// the path of its CLI and its summary template. A first-party provider left out is on with
    /// its defaults.
    pub plugins: BTreeMap<ProviderId, PluginConfig>,
    pub tags: Vec<TagDef>,
    /// Upper bound on the text one summary run sends.
    pub max_input_chars: u32,
    /// Seconds between fallback indexes of a reader whose folders are watched (it indexes on
    /// change otherwise; SY-44.11). A reader that can't be watched indexes every 2 s.
    pub index_fallback_secs: u32,

    // Resolved at load from `plugins` (each provider's settings and their defaults); not keys of
    // the file. The Rust providers read them until they become plugins (SY-44 P6).
    /// Claude Code's config dir (live files, transcripts): `plugins.claude_code.settings.claude_dir`,
    /// default `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
    #[serde(skip)]
    pub claude_dir: PathBuf,
    /// agy's CLI store (phase 0 R1): `plugins.agy.settings.data_dir`, default
    /// `~/.gemini/antigravity-cli`.
    #[serde(skip)]
    pub agy_dir: PathBuf,
    /// Claude desktop data dirs to read (ccsession `app_dirs`): `plugins.claude_code.settings.data_dirs`.
    /// Unset (null) reads every `Claude*` dir under `claude_data_root` that has
    /// `claude-code-sessions`.
    #[serde(skip)]
    pub claude_data_dirs: Option<Vec<PathBuf>>,
    /// Where the Claude desktop data dirs live: `plugins.claude_code.settings.data_root`, default
    /// macOS `~/Library/Application Support`, Linux `${XDG_CONFIG_HOME:-~/.config}` (phase 0 R2).
    /// A desktop main process without `--user-data-dir` uses `<claude_data_root>/Claude`.
    #[serde(skip)]
    pub claude_data_root: PathBuf,
    /// opencode's data dir (its `opencode.db` and `log/`, phase 0 R1):
    /// `plugins.opencode.settings.data_dir`, default `${XDG_DATA_HOME:-~/.local/share}/opencode`.
    #[serde(skip)]
    pub opencode_dir: PathBuf,
    /// Summary command template per provider (`crate::summaries::template`): one line, the
    /// program and its arguments, `{prompt_file}` and `{dir}` as whole words; the prompt also goes
    /// to stdin. `plugins.<id>.summary_template`, else the provider's built-in template
    /// (`registry::Manifest::summary_template`); an empty string turns it off. Summaries run only
    /// for projects they are turned on for (the project page), so the defaults run nothing by
    /// themselves.
    #[serde(skip)]
    pub summary_templates: BTreeMap<ProviderId, String>,
    /// Resolved path of each provider's CLI (spec §3 Finding `claude`): `plugins.<id>.program_path`.
    /// Resume commands use it as argv[0]; until it is set they use the bare program name.
    #[serde(skip)]
    pub provider_paths: BTreeMap<ProviderId, PathBuf>,
}

/// One provider's entry in `Config::plugins` (plugin design §8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PluginConfig {
    /// Off when false. Missing: a first-party provider is on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// The provider's own settings, checked against its manifest (`registry::SettingDef`).
    #[serde(skip_serializing_if = "serde_json::Map::is_empty")]
    pub settings: serde_json::Map<String, serde_json::Value>,
    /// The path of the provider's CLI (Open stores the one it finds). Host-owned: changing it
    /// rebuilds nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program_path: Option<PathBuf>,
    /// The provider's summary template, a whole command line; empty turns its summaries off.
    /// Host-owned, as `program_path`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub summary_template: Option<String>,
    /// P6 prep (SY-44.7.1): a first-party agent's capabilities that go through a call (prose,
    /// resume, summaries, native open, archive, instance and account tags; `plugins::serve` lists
    /// them) served by its plugin instead of by the Rust reader, which stays the fallback (a
    /// plugin not loaded or blocked, a call that fails). Missing: on while the plugin is the
    /// agent's reader (`reader`, SY-44.7.2), off under the rollback (`reader: "rust"`); false
    /// turns it off, true on. Host-owned, as `program_path`: it rebuilds nothing, and is read per
    /// call (`plugins::serve`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capabilities_from_plugin: Option<bool>,
    /// A first-party agent's shadow (plugin design §14): off when false, so a soak can leave out a
    /// shadow that costs too much. The shadow is whichever side isn't the reader (`reader`): the
    /// Rust reader while the plugin reads, the plugin under the rollback. Without `reader`, false
    /// is the rollback with the plugin off (its meaning before P6). The reader serves as
    /// before either way.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shadow: Option<bool>,
    /// Which side reads a first-party agent's sessions, serving its rows and writing the store
    /// (P6 swap, SY-44.7.2): missing or `"plugin"`, its plugin, with the Rust reader as its
    /// shadow; `"rust"`, the Rust reader, with the plugin as its shadow (the rollback, as before
    /// P6). Ignored for a third-party plugin, which is always its own reader.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reader: Option<ReaderSide>,
}

/// `PluginConfig::reader`: which side reads a first-party agent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReaderSide {
    /// Its plugin (the default since P6).
    Plugin,
    /// The built-in Rust reader (the rollback).
    Rust,
}

/// A tag the user can put on sessions and projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagDef {
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "config: {}", self.0)
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// The defaults, with paths resolved against `paths`.
    pub fn defaults(paths: &Paths) -> Config {
        Self::unresolved().resolved(paths)
    }

    /// Parse the config file's text and resolve its paths. Stops at the first problem;
    /// `config_file::check` names them all.
    /// Legacy per-agent keys (from before plugins) are moved into `plugins` first, in memory
    /// (`config_migrate`).
    pub fn parse(text: &str, paths: &Paths) -> Result<Config, ConfigError> {
        let mut value: serde_json::Value =
            serde_json::from_str(text).map_err(|e| ConfigError(e.to_string()))?;
        if let serde_json::Value::Object(map) = &mut value {
            super::config_migrate::migrate_legacy(map);
        }
        let raw: Config = serde_json::from_value(value).map_err(|e| ConfigError(e.to_string()))?;
        Ok(raw.resolved(paths))
    }

    /// Provider `id`'s entry, if the file has one.
    pub fn plugin(&self, id: ProviderId) -> Option<&PluginConfig> {
        self.plugins.get(&id)
    }

    /// Provider `id`'s entry, made empty if missing.
    pub fn plugin_mut(&mut self, id: ProviderId) -> &mut PluginConfig {
        self.plugins.entry(id).or_default()
    }

    /// The worktree folders in effect: `worktree_dirs`, else the enabled providers' own.
    pub fn worktree_dirs(&self) -> Vec<String> {
        match &self.worktree_dirs {
            Some(d) => d.clone(),
            None => registry::default_worktree_dirs(self),
        }
    }

    /// Serde's starting point for missing keys. Paths are empty here and filled by `resolved`.
    pub(super) fn unresolved() -> Config {
        Config {
            projects_root: PathBuf::new(),
            summary_dir: PathBuf::new(),
            work_repos: Vec::new(),
            instance_accounts: BTreeMap::new(),
            cli_account: "cli".to_owned(),
            account_class: BTreeMap::new(),
            default_class: Class::Personal,
            summary_provider: None,
            worktree_dirs: None,
            plugins: BTreeMap::new(),
            tags: Vec::new(),
            max_input_chars: 30_000,
            index_fallback_secs: 60,
            claude_dir: PathBuf::new(),
            agy_dir: PathBuf::new(),
            claude_data_dirs: None,
            claude_data_root: PathBuf::new(),
            opencode_dir: PathBuf::new(),
            summary_templates: BTreeMap::new(),
            provider_paths: BTreeMap::new(),
        }
    }

    pub(super) fn resolved(mut self, paths: &Paths) -> Config {
        use crate::providers::{agy, claude_code, opencode};
        let expand = |p: &Path| match p.strip_prefix("~") {
            Ok(rest) => paths.home.join(rest),
            Err(_) => p.to_path_buf(),
        };
        // A path setting as written; empty or missing (or not a string: `check_config` names it)
        // is the default.
        let setting = |c: &Config, id: ProviderId, key: &str| -> Option<PathBuf> {
            c.plugin(id)?
                .settings
                .get(key)?
                .as_str()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        };
        // A setting left empty (or a list left null) is its default: drop it, and an entry left
        // with nothing set, so a file and the defaults it spells out compare equal.
        // A summary template equal to the built-in one is the default too.
        for (id, p) in self.plugins.iter_mut() {
            p.settings
                .retain(|_, v| !(v.is_null() || v.as_str().is_some_and(str::is_empty)));
            if p.summary_template.as_deref() == registry::manifest(*id).map(|m| m.summary_template)
            {
                p.summary_template = None;
            }
        }
        self.plugins.retain(|_, p| *p != PluginConfig::default());
        self.projects_root = if self.projects_root.as_os_str().is_empty() {
            paths.home.join("Projects")
        } else {
            expand(&self.projects_root)
        };
        self.claude_dir = match setting(&self, claude_code::ID, "claude_dir") {
            Some(p) => expand(&p),
            None => match &paths.claude_config_dir {
                Some(dir) => expand(dir),
                None => paths.home.join(".claude"),
            },
        };
        self.agy_dir = match setting(&self, agy::ID, "data_dir") {
            Some(p) => expand(&p),
            None => paths.home.join(".gemini").join("antigravity-cli"),
        };
        self.claude_data_root = match setting(&self, claude_code::ID, "data_root") {
            Some(p) => expand(&p),
            None => default_claude_data_root(paths, cfg!(target_os = "linux")),
        };
        self.opencode_dir = match setting(&self, opencode::ID, "data_dir") {
            Some(p) => expand(&p),
            None => paths.xdg_data().join("opencode"),
        };
        self.summary_dir = if self.summary_dir.as_os_str().is_empty() {
            default_summary_dir(paths, cfg!(target_os = "linux"))
        } else {
            expand(&self.summary_dir)
        };
        self.claude_data_dirs = self
            .plugin(claude_code::ID)
            .and_then(|p| p.settings.get("data_dirs"))
            .and_then(|v| v.as_array())
            .map(|dirs| {
                dirs.iter()
                    .filter_map(|d| d.as_str())
                    .map(|d| expand(Path::new(d)))
                    .collect()
            });
        self.provider_paths = self
            .plugins
            .iter()
            .filter_map(|(id, p)| {
                let path = p
                    .program_path
                    .as_ref()
                    .filter(|p| !p.as_os_str().is_empty())?;
                Some((*id, expand(path)))
            })
            .collect();
        self.summary_templates = default_templates();
        for (id, p) in &self.plugins {
            if let Some(t) = &p.summary_template {
                self.summary_templates.insert(*id, t.clone());
            }
        }
        self
    }
}

/// Every provider's built-in summary template.
fn default_templates() -> BTreeMap<ProviderId, String> {
    registry::manifests()
        .iter()
        .map(|m| (m.id, m.summary_template.to_owned()))
        .collect()
}

impl Config {
    /// The text a new config file starts with: every key at its default, paths empty (= their
    /// defaults, resolved at load), so the user sees what can be set.
    pub fn template() -> String {
        let mut c = Self::unresolved();
        // Each provider's settings at their defaults (empty: the default; null for a list).
        for m in registry::manifests() {
            let settings = m
                .settings
                .iter()
                .map(|d| {
                    let v = match d.kind {
                        registry::SettingKind::Path => serde_json::Value::from(""),
                        registry::SettingKind::Paths => serde_json::Value::Null,
                    };
                    (d.name.to_owned(), v)
                })
                .collect();
            let p = c.plugin_mut(m.id);
            p.settings = settings;
            p.summary_template = Some(m.summary_template.to_owned());
        }
        let mut text = serde_json::to_string_pretty(&c).unwrap_or_else(|_| "{}".to_owned());
        text.push('\n');
        text
    }
}

/// Create the config file from `Config::template` if it doesn't exist (and its dir). An existing
/// file (or a symlink, even a dangling one) is left as it is. The template is written to a temp
/// file first and linked into place, so the file never exists half-written, and a file that
/// appears meanwhile isn't replaced.
pub fn ensure_config_file(file: &Path) -> std::io::Result<()> {
    let _lock = write_lock();
    if std::fs::symlink_metadata(file).is_ok() {
        return Ok(());
    }
    let tmp = write_temp(file, Config::template().as_bytes(), None)?;
    #[cfg(test)]
    tests::MID_WRITE.with(|h| h.borrow_mut().as_mut().map(|f| f(file)));
    // A failed link with a file there now: another program made it meanwhile, and it stays.
    if std::fs::hard_link(&tmp, file).is_err() && std::fs::symlink_metadata(file).is_err() {
        // No hard links on this file system: a rename, which could replace a file made since the
        // check above by another program (this process holds the lock).
        return std::fs::rename(&tmp, file).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        });
    }
    let _ = std::fs::remove_file(&tmp);
    Ok(())
}

/// Serialises this process's writes to the config file (`store_provider_path`'s
/// read-modify-write, `ensure_config_file`): two opens at once must not lose an update.
static WRITE_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn write_lock() -> std::sync::MutexGuard<'static, ()> {
    WRITE_LOCK.lock().unwrap_or_else(|p| p.into_inner())
}

/// The file a write goes to: `file`, or, when it is a symlink, the file it points to, so a config
/// file kept elsewhere (a dotfiles repo) stays linked; a rename over the link would replace it
/// with a regular file. A link whose target is missing is refused.
fn write_target(file: &Path) -> std::io::Result<PathBuf> {
    match std::fs::symlink_metadata(file) {
        Ok(m) if m.file_type().is_symlink() => std::fs::canonicalize(file).map_err(|e| {
            std::io::Error::new(
                e.kind(),
                format!("it is a symlink whose target can't be resolved: {e}"),
            )
        }),
        _ => Ok(file.to_path_buf()),
    }
}

/// `plugins.<provider>.program_path` in the config file's text (or, in a file from before
/// plugins, `provider_paths.<provider>`), `~/` expanded against `home`. `None` when the text isn't
/// JSON or doesn't set it.
pub fn stored_provider_path(text: &str, provider: ProviderId, home: &Path) -> Option<PathBuf> {
    let mut v: serde_json::Value = serde_json::from_str(text).ok()?;
    if let serde_json::Value::Object(map) = &mut v {
        super::config_migrate::migrate_legacy(map);
    }
    let p = v
        .get("plugins")?
        .get(provider.as_str())?
        .get("program_path")?
        .as_str()?;
    if p.is_empty() {
        return None;
    }
    Some(match Path::new(p).strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => PathBuf::from(p),
    })
}

/// The config file's top-level keys in the order the file has them, each value as written (a key
/// set twice is there twice).
pub(crate) struct Ordered(pub(crate) Vec<(String, Box<serde_json::value::RawValue>)>);

impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Ordered;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut m: A,
            ) -> Result<Ordered, A::Error> {
                let mut out = Vec::new();
                while let Some(kv) = m.next_entry()? {
                    out.push(kv);
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// Set `plugins.<provider>.program_path` to `path` in the config file (spec §3 Finding `claude`:
/// the found path is stored there), creating the file from the template if it is missing. The
/// other keys keep their order and their values as written; only the top level is re-indented
/// (and `plugins`, which is written again). Legacy keys still in the file are moved into
/// `plugins` in the same write (`config_migrate`). The file is replaced atomically and keeps its
/// mode; a symlink is written through (`write_target`). A file that isn't a JSON object is left
/// alone (an error): the user may be in the middle of an edit.
///
/// Writes in this process are serialised (`WRITE_LOCK`), and the file is read again just before
/// the rename: if it changed since it was read (a save in the editor), the change is made again
/// on the new text, so a hand edit isn't lost.
pub fn store_provider_path(
    file: &Path,
    provider: ProviderId,
    path: &Path,
) -> Result<(), ConfigError> {
    let path = path
        .to_str()
        .ok_or_else(|| ConfigError("the path isn't UTF-8".into()))?;
    rewrite(
        file,
        |what, e| ConfigError(format!("{what}: {e}")),
        || ConfigError("the file kept changing while the path was stored".into()),
        |text| {
            if let Some(text) = text {
                super::config_migrate::keep_if_pre_plugins(file, text)?;
            }
            super::config_migrate::edit(text.unwrap_or(&Config::template()), |keys| {
                super::config_migrate::set_plugin_key(keys, provider, "program_path", path.into())
            })
            .map(Some)
        },
    )
    .map(|_| ())
}

/// Replace a hand-edited JSON file with `edit`'s text (`edit` gets the file's text, `None` when
/// it is missing, and answers `None` when nothing needs to change), as `store_provider_path`
/// describes: atomically, keeping the file's mode, through a symlink (`write_target`), one write
/// at a time in this process, and again on the new text when the file changed while the new one
/// was written. True when the file was written. `err` makes an i/o error (what failed, why);
/// `busy` the error for a file that kept changing.
pub(crate) fn rewrite<E>(
    file: &Path,
    err: impl Fn(&str, &dyn fmt::Display) -> E,
    busy: impl Fn() -> E,
    mut edit: impl FnMut(Option<&str>) -> Result<Option<String>, E>,
) -> Result<bool, E> {
    let _lock = write_lock();
    let target = write_target(file).map_err(|e| err("write", &e))?;
    /// The file's text (`None` when missing) and mode.
    fn read(file: &Path) -> std::io::Result<(Option<String>, Option<u32>)> {
        match std::fs::read_to_string(file) {
            Ok(t) => {
                let mode = std::fs::metadata(file).map(|m| {
                    use std::os::unix::fs::PermissionsExt as _;
                    m.permissions().mode() & 0o7777
                });
                Ok((Some(t), mode.ok()))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, None)),
            Err(e) => Err(e),
        }
    }
    for _ in 0..5 {
        let (text, mode) = read(&target).map_err(|e| err("read", &e))?;
        let Some(out) = edit(text.as_deref())? else {
            return Ok(false);
        };
        let tmp = write_temp(&target, out.as_bytes(), mode).map_err(|e| err("write", &e))?;
        #[cfg(test)]
        tests::MID_WRITE.with(|h| h.borrow_mut().as_mut().map(|f| f(&target)));
        let now = read(&target).map(|r| r.0);
        if now.as_ref().ok() != Some(&text) {
            // Changed (or unreadable) since the read: start again on what is there now.
            let _ = std::fs::remove_file(&tmp);
            now.map_err(|e| err("read", &e))?;
            continue;
        }
        return std::fs::rename(&tmp, &target).map(|()| true).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            err("write", &e)
        });
    }
    Err(busy())
}

/// Write `bytes` to a new temp file beside `file` (its dir made if missing) and return its path.
/// Its mode is `mode` (an existing file's, kept), else 0666 less the umask, as a new file of any
/// program's. Each temp file has its own name (pid and a counter) and is created with
/// `create_new`, so two writes never share one, and a file left by a crash is never reused.
pub(super) fn write_temp(file: &Path, bytes: &[u8], mode: Option<u32>) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    use std::os::unix::fs::OpenOptionsExt as _;
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let name = file.file_name().unwrap_or_default().to_string_lossy();
    let pid = std::process::id();
    for _ in 0..100 {
        let n = N.fetch_add(1, Ordering::Relaxed);
        let tmp = file.with_file_name(format!(".{name}.{pid}.{n}.tmp"));
        let mut f = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode.unwrap_or(0o666))
            .open(&tmp)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        // An explicit mode bypasses the umask, as the file being replaced had it.
        let written = f
            .write_all(bytes)
            .and_then(|()| match mode {
                Some(m) => f.set_permissions(std::fs::Permissions::from_mode(m)),
                None => Ok(()),
            })
            .and_then(|()| f.sync_all());
        return match written {
            Ok(()) => Ok(tmp),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                Err(e)
            }
        };
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free temp file name beside the file",
    ))
}

/// The Claude desktop data-dir root for this OS (see `Config::claude_data_root`).
fn default_claude_data_root(paths: &Paths, linux: bool) -> PathBuf {
    if linux {
        paths
            .xdg_config_home
            .clone()
            .unwrap_or_else(|| paths.home.join(".config"))
    } else {
        paths.home.join("Library").join("Application Support")
    }
}

/// The release app's data dir (Tauri's `app_data_dir()` for its identifier), where the DB and
/// the config file live: macOS `~/Library/Application Support/com.artcar12.switchyard`, Linux
/// `${XDG_DATA_HOME:-~/.local/share}/com.artcar12.switchyard`. (A dev build has its own
/// identifier, and so its own dir.)
pub fn app_data_dir(paths: &Paths) -> PathBuf {
    app_data_dir_for(paths, cfg!(target_os = "linux"))
}

/// The data dir of dev builds (`tauri.dev.conf.json`'s identifier), beside the release app's.
pub fn dev_app_data_dir(paths: &Paths) -> PathBuf {
    app_data_dir(paths).with_file_name(DEV_APP_ID)
}

const APP_ID: &str = "com.artcar12.switchyard";
const DEV_APP_ID: &str = "com.artcar12.switchyard.dev";

fn app_data_dir_for(paths: &Paths, linux: bool) -> PathBuf {
    let root = if linux {
        paths.xdg_data()
    } else {
        paths.home.join("Library").join("Application Support")
    };
    root.join(APP_ID)
}

/// `summaries` in the release app's data dir.
fn default_summary_dir(paths: &Paths, linux: bool) -> PathBuf {
    app_data_dir_for(paths, linux).join("summaries")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths(claude: Option<&str>) -> Paths {
        Paths::from_vars(
            Some("/home/u".into()),
            claude.map(OsString::from),
            None,
            None,
        )
        .unwrap()
    }

    #[test]
    fn defaults_are_generic_and_paths_resolve_from_the_environment() {
        let c = Config::defaults(&paths(None));
        assert_eq!(c.projects_root, PathBuf::from("/home/u/Projects"));
        assert_eq!(c.claude_dir, PathBuf::from("/home/u/.claude"));
        assert_eq!(c.agy_dir, PathBuf::from("/home/u/.gemini/antigravity-cli"));
        assert!(c.work_repos.is_empty() && c.instance_accounts.is_empty());
        assert_eq!(c.default_class, Class::Personal);
        assert_eq!(c.cli_account, "cli");
        let c = Config::defaults(&paths(Some("/alt/claude")));
        assert_eq!(c.claude_dir, PathBuf::from("/alt/claude"));
    }

    #[test]
    fn file_values_win_and_tilde_expands() {
        let text = r#"{"work_repos": ["a"], "projects_root": "~/src", "claude_dir": "/x/.claude",
                      "provider_paths": {"opencode": "~/bin/opencode"}}"#;
        let c = Config::parse(text, &paths(Some("/alt/claude"))).unwrap();
        assert_eq!(c.work_repos, vec!["a".to_owned()]);
        assert_eq!(c.projects_root, PathBuf::from("/home/u/src"));
        assert_eq!(c.claude_dir, PathBuf::from("/x/.claude"));
        assert_eq!(
            c.provider_paths[&crate::providers::opencode::ID],
            PathBuf::from("/home/u/bin/opencode")
        );
    }

    #[test]
    fn unknown_keys_are_rejected() {
        let err = Config::parse(r#"{"work_repo": []}"#, &paths(None)).unwrap_err();
        assert!(err.to_string().contains("work_repo"), "{err}");
        let tag = r#"{"tags": [{"name": "x", "colour": "red"}]}"#;
        assert!(Config::parse(tag, &paths(None)).is_err());
    }

    /// P6 swap (SY-44.7.2): a config from before it loads unchanged (no `reader`: the plugin
    /// reads) and writes back without the new key; `reader` takes only "plugin" or "rust".
    #[test]
    fn a_config_from_before_the_swap_loads_unchanged() {
        let agy = crate::providers::agy::ID;
        let claude = crate::providers::claude_code::ID;
        let text = r#"{"plugins": {"claude_code": {"shadow": false, "capabilities_from_plugin": true},
                                   "agy": {"program_path": "/bin/agy"}}}"#;
        let c = Config::parse(text, &paths(None)).unwrap();
        let p = c.plugin(claude).unwrap();
        assert_eq!(
            (p.shadow, p.capabilities_from_plugin, p.reader),
            (Some(false), Some(true), None)
        );
        assert_eq!(c.plugin(agy).unwrap().reader, None);
        // And reads as it did: agy through its plugin (no key), Claude through the Rust reader
        // (its plugin was turned off with `shadow: false`).
        assert!(!crate::plugins::trust::rust_reads(&c, agy));
        assert!(crate::plugins::trust::rust_reads(&c, claude));
        let back = serde_json::to_value(c.plugin(claude).unwrap()).unwrap();
        assert_eq!(
            back,
            serde_json::json!({"shadow": false, "capabilities_from_plugin": true})
        );
        let rust = r#"{"plugins": {"agy": {"reader": "rust"}}}"#;
        assert_eq!(
            Config::parse(rust, &paths(None))
                .unwrap()
                .plugin(agy)
                .unwrap()
                .reader,
            Some(ReaderSide::Rust)
        );
        let plugin = r#"{"plugins": {"agy": {"reader": "plugin"}}}"#;
        assert_eq!(
            Config::parse(plugin, &paths(None))
                .unwrap()
                .plugin(agy)
                .unwrap()
                .reader,
            Some(ReaderSide::Plugin)
        );
        assert!(
            Config::parse(r#"{"plugins": {"agy": {"reader": "both"}}}"#, &paths(None)).is_err()
        );
    }

    #[test]
    fn paths_need_a_home() {
        assert_eq!(Paths::from_vars(None, None, None, None), None);
        assert_eq!(Paths::from_vars(Some("".into()), None, None, None), None);
        assert_eq!(paths(Some("")).claude_config_dir, None);
        let p =
            Paths::from_vars(Some("/h".into()), None, Some("".into()), Some("".into())).unwrap();
        assert_eq!(p.xdg_config_home, None);
        assert_eq!(p.xdg_data_home, None);
    }

    #[test]
    fn the_template_parses_back_to_the_defaults() {
        let p = paths(None);
        let c = Config::parse(&Config::template(), &p).unwrap();
        assert_eq!(c, Config::defaults(&p));
        assert!(Config::template().contains("\"plugins\": {"));
        // The built-in summary templates are written out, so the user sees what runs.
        assert!(
            Config::template().contains(
                r#""summary_template": "claude -p --output-format json --tools \"\" --no-session-persistence --strict-mcp-config""#
            ),
            "{}",
            Config::template()
        );
    }

    /// A temp dir, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir =
                std::env::temp_dir().join(format!("switchyard-cfg-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The files in `dir`, sorted, but for the backup kept for the release before plugins.
    fn files(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| !n.ends_with(crate::model::config_migrate::PRE_PLUGINS_SUFFIX))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_found_path_is_stored_and_the_rest_of_the_file_kept() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = Dir::new("store");
        let file = dir.0.join("sub").join(CONFIG_FILE);
        // Missing: created from the template, with the path in it.
        store_provider_path(
            &file,
            crate::providers::claude_code::ID,
            Path::new("/opt/claude"),
        )
        .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        let c = Config::parse(&text, &paths(None)).unwrap();
        assert_eq!(
            c.provider_paths[&crate::providers::claude_code::ID],
            PathBuf::from("/opt/claude")
        );
        assert_eq!(
            stored_provider_path(&text, crate::providers::claude_code::ID, Path::new("/h")),
            Some(PathBuf::from("/opt/claude"))
        );
        // A hand-edited file: key order, nested formatting, other providers and the mode stay.
        let hand = "{\n    \"work_repos\": [\"b\",\n        \"a\"],\n  \"provider_paths\": {\"agy\": \"~/bin/agy\"},\n  \"cli_account\": \"me\"\n}\n";
        std::fs::write(&file, hand).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        store_provider_path(
            &file,
            crate::providers::opencode::ID,
            Path::new("/x/opencode"),
        )
        .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            "{\n  \"work_repos\": [\"b\",\n        \"a\"],\n  \"summary_provider\": \"agy\",\n  \"plugins\": {\n    \"agy\": {\n      \"program_path\": \"~/bin/agy\"\n    },\n    \"opencode\": {\n      \"program_path\": \"/x/opencode\"\n    }\n  },\n  \"cli_account\": \"me\"\n}\n"
        );
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // The file from before plugins is kept for the release before them, once; the one
        // made from the template had nothing to keep.
        let backup = crate::model::config_migrate::pre_plugins_file(&file);
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), hand);
        assert_eq!(
            stored_provider_path(&text, crate::providers::agy::ID, Path::new("/h")),
            Some(PathBuf::from("/h/bin/agy"))
        );
        assert_eq!(
            stored_provider_path(&text, crate::providers::claude_code::ID, Path::new("/h")),
            None
        );
        // No plugins yet: added at the end.
        std::fs::write(&file, "{\"cli_account\": \"me\"}").unwrap();
        store_provider_path(&file, crate::providers::agy::ID, Path::new("/y/agy")).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\n  \"cli_account\": \"me\",\n  \"plugins\": {\n    \"agy\": {\n      \"program_path\": \"/y/agy\"\n    }\n  }\n}\n"
        );
        assert_eq!(std::fs::read_to_string(&backup).unwrap(), hand);
        // Mid-edit (not JSON) or not an object: left alone.
        for broken in ["{\"cli_account\": ", "[1]"] {
            std::fs::write(&file, broken).unwrap();
            assert!(
                store_provider_path(&file, crate::providers::agy::ID, Path::new("/y")).is_err()
            );
            assert_eq!(std::fs::read_to_string(&file).unwrap(), broken);
        }
        assert_eq!(
            files(file.parent().unwrap()),
            [CONFIG_FILE],
            "no temp files left"
        );
    }

    /// Runs once the temp file is written, before it is put in place (`store_provider_path`'s
    /// re-read, `ensure_config_file`'s link), on this thread only.
    pub(super) type Hook = Box<dyn FnMut(&Path)>;
    thread_local! {
        pub(super) static MID_WRITE: std::cell::RefCell<Option<Hook>> =
            std::cell::RefCell::new(None);
    }

    #[test]
    fn concurrent_stores_lose_no_update_and_leave_no_temp_files() {
        let dir = Dir::new("concurrent");
        let file = dir.0.join(CONFIG_FILE);
        std::fs::write(&file, "{\"cli_account\": \"me\"}\n").unwrap();
        const ROUNDS: usize = 20;
        // One writer per provider: only it changes its provider's path, so after each store the
        // file holds exactly that path unless another writer put back an older copy of the file.
        let threads: Vec<_> = crate::providers::FIRST_PARTY
            .into_iter()
            .map(|p| {
                let file = file.clone();
                std::thread::spawn(move || {
                    for i in 0..ROUNDS {
                        let path = PathBuf::from(format!("/t/{}/{i}", p.as_str()));
                        store_provider_path(&file, p, &path).unwrap();
                        let text = std::fs::read_to_string(&file).unwrap();
                        assert_eq!(stored_provider_path(&text, p, Path::new("/")), Some(path));
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        let text = std::fs::read_to_string(&file).unwrap();
        let c = Config::parse(&text, &paths(None)).unwrap();
        assert_eq!(c.cli_account, "me");
        for p in crate::providers::FIRST_PARTY {
            let got = c.provider_paths[&p].to_string_lossy().into_owned();
            assert!(
                got.ends_with(&format!("/{}/{}", p.as_str(), ROUNDS - 1)),
                "{got}"
            );
        }
        assert_eq!(files(&dir.0), [CONFIG_FILE], "no temp files left");
    }

    #[test]
    fn a_hand_edit_saved_during_a_store_is_kept() {
        let dir = Dir::new("reread");
        let file = dir.0.join(CONFIG_FILE);
        std::fs::write(&file, "{\"cli_account\": \"me\"}\n").unwrap();
        let mut saved = false;
        MID_WRITE.with(|h| {
            *h.borrow_mut() = Some(Box::new(move |f: &Path| {
                // The editor saves once, while the first attempt waits to be renamed.
                if !std::mem::replace(&mut saved, true) {
                    std::fs::write(f, "{\"cli_account\": \"edited\"}\n").unwrap();
                }
            }))
        });
        let r = store_provider_path(&file, crate::providers::agy::ID, Path::new("/y/agy"));
        MID_WRITE.with(|h| *h.borrow_mut() = None);
        r.unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\n  \"cli_account\": \"edited\",\n  \"plugins\": {\n    \"agy\": {\n      \"program_path\": \"/y/agy\"\n    }\n  }\n}\n"
        );
        assert_eq!(files(&dir.0), [CONFIG_FILE]);
    }

    #[test]
    fn a_symlinked_config_file_is_written_through() {
        let dir = Dir::new("symlink");
        let real = dir.0.join("dotfiles").join("switchyard.json");
        std::fs::create_dir_all(real.parent().unwrap()).unwrap();
        std::fs::write(&real, "{\"cli_account\": \"me\"}").unwrap();
        let link = dir.0.join(CONFIG_FILE);
        std::os::unix::fs::symlink(&real, &link).unwrap();
        store_provider_path(&link, crate::providers::agy::ID, Path::new("/y/agy")).unwrap();
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        let text = std::fs::read_to_string(&real).unwrap();
        assert_eq!(
            stored_provider_path(&text, crate::providers::agy::ID, Path::new("/")),
            Some(PathBuf::from("/y/agy"))
        );
        // A dangling link is refused, and left as it is.
        std::fs::remove_file(&real).unwrap();
        let e = store_provider_path(&link, crate::providers::agy::ID, Path::new("/z")).unwrap_err();
        assert!(e.to_string().contains("symlink"), "{e}");
        assert!(std::fs::symlink_metadata(&link).is_ok() && !real.exists());
        // ensure leaves a link (even a dangling one) alone.
        ensure_config_file(&link).unwrap();
        assert!(!real.exists());
        assert_eq!(files(&dir.0).len(), 2);
    }

    #[test]
    fn ensure_creates_once() {
        let dir = Dir::new("ensure");
        let file = dir.0.join("a").join(CONFIG_FILE);
        ensure_config_file(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), Config::template());
        std::fs::write(&file, "{}").unwrap();
        ensure_config_file(&file).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{}");
        // Created whole, never truncated or half-written, by many at once; no temp files left.
        let file = dir.0.join("b").join(CONFIG_FILE);
        let threads: Vec<_> = (0..8)
            .map(|_| {
                let file = file.clone();
                std::thread::spawn(move || {
                    ensure_config_file(&file).unwrap();
                    std::fs::read_to_string(&file).unwrap()
                })
            })
            .collect();
        for t in threads {
            assert_eq!(t.join().unwrap(), Config::template());
        }
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
        // Made by another program (the editor) while the template was being written: theirs
        // stays, whole, and nothing is left behind. Before the link, no file shows at all (never
        // an empty or half-written one).
        let file = dir.0.join("c").join(CONFIG_FILE);
        MID_WRITE.with(|h| {
            *h.borrow_mut() = Some(Box::new(|f: &Path| {
                assert!(
                    std::fs::symlink_metadata(f).is_err(),
                    "nothing in place yet"
                );
                std::fs::write(f, "{\"cli_account\": \"theirs\"}").unwrap();
            }))
        });
        let r = ensure_config_file(&file);
        MID_WRITE.with(|h| *h.borrow_mut() = None);
        r.unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\"cli_account\": \"theirs\"}"
        );
        assert_eq!(
            std::fs::read_dir(file.parent().unwrap()).unwrap().count(),
            1
        );
        // A new file's mode follows the umask, as any program's: never wider than 0666.
        use std::os::unix::fs::PermissionsExt as _;
        let file = dir.0.join("d").join(CONFIG_FILE);
        ensure_config_file(&file).unwrap();
        // SAFETY: umask only reads and sets this process's mask; it is set back at once.
        let mask = unsafe {
            let m = libc::umask(0o022);
            libc::umask(m);
            m
        } as u32;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o666 & !mask);
    }

    #[test]
    fn claude_data_root_follows_the_os() {
        let mut p = paths(None);
        assert_eq!(
            default_claude_data_root(&p, false),
            PathBuf::from("/home/u/Library/Application Support")
        );
        assert_eq!(
            default_claude_data_root(&p, true),
            PathBuf::from("/home/u/.config")
        );
        p.xdg_config_home = Some("/x/cfg".into());
        assert_eq!(default_claude_data_root(&p, true), PathBuf::from("/x/cfg"));
        let c = Config::defaults(&p);
        assert_eq!(
            c.claude_data_root,
            default_claude_data_root(&p, cfg!(target_os = "linux"))
        );
        assert_eq!(c.claude_data_dirs, None);
        let text = r#"{"claude_data_dirs": ["~/a", "/b"], "claude_data_root": "~/r"}"#;
        let c = Config::parse(text, &p).unwrap();
        assert_eq!(
            c.claude_data_dirs,
            Some(vec![PathBuf::from("/home/u/a"), PathBuf::from("/b")])
        );
        assert_eq!(c.claude_data_root, PathBuf::from("/home/u/r"));
    }

    #[test]
    fn opencode_and_summary_dirs_follow_xdg_data_home() {
        let mut p = paths(None);
        let c = Config::defaults(&p);
        assert_eq!(
            c.opencode_dir,
            PathBuf::from("/home/u/.local/share/opencode")
        );
        assert_eq!(
            default_summary_dir(&p, true),
            PathBuf::from("/home/u/.local/share/com.artcar12.switchyard/summaries")
        );
        assert_eq!(
            default_summary_dir(&p, false),
            PathBuf::from("/home/u/Library/Application Support/com.artcar12.switchyard/summaries")
        );
        p.xdg_data_home = Some("/x/data".into());
        let c = Config::defaults(&p);
        assert_eq!(c.opencode_dir, PathBuf::from("/x/data/opencode"));
        let text = r#"{"opencode_dir": "~/oc", "summary_dir": "~/s"}"#;
        let c = Config::parse(text, &p).unwrap();
        assert_eq!(c.opencode_dir, PathBuf::from("/home/u/oc"));
        assert_eq!(c.summary_dir, PathBuf::from("/home/u/s"));
    }
}
