//! The hand-edited config file (spec §3 Config file): `config.json` next to the DB in the app data
//! dir. The app watches it and reloads; `switchyard doctor` validates it. Defaults are generic;
//! personal rules never enter the repo. Not exported to TS: the UI only opens the file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Class, Provider};

/// File name inside the app data dir.
pub const CONFIG_FILE: &str = "config.json";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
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
    /// Resolved path of each provider's CLI (spec §3 Finding `claude`).
    pub provider_paths: BTreeMap<Provider, String>,
    pub tags: Vec<TagDef>,
    /// Upper bound on the text one summary run sends.
    pub max_input_chars: u32,
}

impl Default for Config {
    fn default() -> Self {
        Config {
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
}

/// A tag the user can put on sessions and projects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TagDef {
    pub name: String,
    pub color: Option<String>,
}
