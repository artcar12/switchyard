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

use super::{Class, Provider};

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
    /// Claude Code's config dir (live files, transcripts). Default `$CLAUDE_CONFIG_DIR`, else
    /// `~/.claude`.
    pub claude_dir: PathBuf,
    /// Claude desktop data dirs to read (ccsession `app_dirs`). Unset (null) reads every
    /// `Claude*` dir under `claude_data_root` that has `claude-code-sessions`.
    pub claude_data_dirs: Option<Vec<PathBuf>>,
    /// Where the Claude desktop data dirs live: macOS `~/Library/Application Support`, Linux
    /// `${XDG_CONFIG_HOME:-~/.config}` (phase 0 R2). A desktop main process without
    /// `--user-data-dir` uses `<claude_data_root>/Claude`.
    pub claude_data_root: PathBuf,
    /// opencode's data dir (its `opencode.db` and `log/`, phase 0 R1). Default
    /// `${XDG_DATA_HOME:-~/.local/share}/opencode` on both OSes, as opencode itself.
    pub opencode_dir: PathBuf,
    /// The private cwd summary runs use (spec §2 Summaries): sessions there, and processes running
    /// there, are never user sessions. Default `summaries` in the release app's data dir (macOS
    /// `~/Library/Application Support/com.artcar12.switchyard`, Linux
    /// `${XDG_DATA_HOME:-~/.local/share}/com.artcar12.switchyard`).
    pub summary_dir: PathBuf,
    /// Repo names that classify as work; any other repo is personal.
    pub work_repos: Vec<String>,
    /// Account label by desktop instance (data dir name). Unlisted instances keep their name.
    pub instance_accounts: BTreeMap<String, String>,
    /// Account label for sessions with no desktop instance.
    pub cli_account: String,
    /// Class by account, used only when a session has no project.
    pub account_class: BTreeMap<String, Class>,
    /// Class for a session with no project and an unlisted account.
    pub default_class: Class,
    /// Summary command template per provider.
    pub summary_templates: BTreeMap<Provider, String>,
    /// Resolved path of each provider's CLI (spec §3 Finding `claude`). Resume commands use it as
    /// argv[0]; until it is set they use the bare program name.
    pub provider_paths: BTreeMap<Provider, PathBuf>,
    pub tags: Vec<TagDef>,
    /// Upper bound on the text one summary run sends.
    pub max_input_chars: u32,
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

    /// Parse the config file's text and resolve its paths.
    pub fn parse(text: &str, paths: &Paths) -> Result<Config, ConfigError> {
        let raw: Config = serde_json::from_str(text).map_err(|e| ConfigError(e.to_string()))?;
        Ok(raw.resolved(paths))
    }

    /// Serde's starting point for missing keys. Paths are empty here and filled by `resolved`.
    fn unresolved() -> Config {
        Config {
            projects_root: PathBuf::new(),
            claude_dir: PathBuf::new(),
            claude_data_dirs: None,
            claude_data_root: PathBuf::new(),
            opencode_dir: PathBuf::new(),
            summary_dir: PathBuf::new(),
            work_repos: Vec::new(),
            instance_accounts: BTreeMap::new(),
            cli_account: "cli".to_owned(),
            account_class: BTreeMap::new(),
            default_class: Class::Personal,
            summary_templates: BTreeMap::new(),
            provider_paths: BTreeMap::new(),
            tags: Vec::new(),
            max_input_chars: 30_000,
        }
    }

    fn resolved(mut self, paths: &Paths) -> Config {
        let expand = |p: &Path| match p.strip_prefix("~") {
            Ok(rest) => paths.home.join(rest),
            Err(_) => p.to_path_buf(),
        };
        self.projects_root = if self.projects_root.as_os_str().is_empty() {
            paths.home.join("Projects")
        } else {
            expand(&self.projects_root)
        };
        self.claude_dir = if self.claude_dir.as_os_str().is_empty() {
            match &paths.claude_config_dir {
                Some(dir) => expand(dir),
                None => paths.home.join(".claude"),
            }
        } else {
            expand(&self.claude_dir)
        };
        self.claude_data_root = if self.claude_data_root.as_os_str().is_empty() {
            default_claude_data_root(paths, cfg!(target_os = "linux"))
        } else {
            expand(&self.claude_data_root)
        };
        self.opencode_dir = if self.opencode_dir.as_os_str().is_empty() {
            paths.xdg_data().join("opencode")
        } else {
            expand(&self.opencode_dir)
        };
        self.summary_dir = if self.summary_dir.as_os_str().is_empty() {
            default_summary_dir(paths, cfg!(target_os = "linux"))
        } else {
            expand(&self.summary_dir)
        };
        if let Some(dirs) = self.claude_data_dirs.as_mut() {
            for d in dirs {
                *d = expand(d);
            }
        }
        for p in self.provider_paths.values_mut() {
            *p = expand(p);
        }
        self
    }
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

/// `summaries` in the release app's data dir (Tauri's `app_data_dir()` for its identifier).
fn default_summary_dir(paths: &Paths, linux: bool) -> PathBuf {
    let root = if linux {
        paths.xdg_data()
    } else {
        paths.home.join("Library").join("Application Support")
    };
    root.join("com.artcar12.switchyard").join("summaries")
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
            c.provider_paths[&Provider::Opencode],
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
