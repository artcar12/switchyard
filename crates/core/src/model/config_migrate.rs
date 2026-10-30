//! The config file from before plugins (plugin design §8, SY-44.2): per-agent top-level keys move
//! into `plugins.<id>`, found by content, and an upgraded install gets `summary_provider: agy`.
//!
//! | legacy key | moves to |
//! |---|---|
//! | `claude_dir` | `plugins.claude_code.settings.claude_dir` |
//! | `claude_data_dirs` | `plugins.claude_code.settings.data_dirs` (every folder kept) |
//! | `claude_data_root` | `plugins.claude_code.settings.data_root` |
//! | `opencode_dir` | `plugins.opencode.settings.data_dir` |
//! | `agy_dir` | `plugins.agy.settings.data_dir` |
//! | `provider_paths.<id>` | `plugins.<id>.program_path` |
//! | `summary_templates.<id>` | `plugins.<id>.summary_template` |
//!
//! A value already at its new place wins; the legacy one is dropped. Moving anything out of a file
//! with no `plugins` key yet also sets `summary_provider` to `agy` when the file doesn't set it
//! (the provider that ran every summary before), so an upgraded install's summaries don't change.
//!
//! - `Config::parse` (and so `check_config`, the CLI and every reader) applies the move in memory.
//! - The app writes it to the file (`migrate_config_file`) whenever it loads one with legacy keys,
//!   whatever the store's state, keeping the file as it was in `config.json.pre-plugins` (never
//!   overwritten). The CLI never writes the file.
//! - Every install upgraded from before plugins, one with no config file included, is found by
//!   the store migration's marker (`migration_state`); the app then sets `summary_provider`
//!   (`Store::plugins_config_steps`, `ensure_summary_provider`), keeping an existing file as it
//!   was in `config.json.pre-plugins` first.

use std::path::{Path, PathBuf};

use serde_json::value::RawValue;
use serde_json::{Map, Value};

use super::ProviderId;
use super::config::{Config, ConfigError, Ordered, rewrite};

/// Where the config file is kept as it was before its first migration, beside it.
pub const PRE_PLUGINS_SUFFIX: &str = ".pre-plugins";

/// The summary provider upgraded installs get: the one that ran every summary before plugins.
pub const LEGACY_SUMMARY_PROVIDER: &str = "agy";

/// Top-level keys that hold one provider setting: (legacy key, provider, setting).
const SETTING_KEYS: [(&str, &str, &str); 5] = [
    ("claude_dir", "claude_code", "claude_dir"),
    ("claude_data_dirs", "claude_code", "data_dirs"),
    ("claude_data_root", "claude_code", "data_root"),
    ("opencode_dir", "opencode", "data_dir"),
    ("agy_dir", "agy", "data_dir"),
];

/// Top-level keys that hold one value per provider: (legacy key, plugin key).
const PER_PROVIDER_KEYS: [(&str, &str); 2] = [
    ("provider_paths", "program_path"),
    ("summary_templates", "summary_template"),
];

/// Whether `key` is a top-level key from before plugins.
pub fn is_legacy_key(key: &str) -> bool {
    SETTING_KEYS.iter().any(|(k, ..)| *k == key) || PER_PROVIDER_KEYS.iter().any(|(k, _)| *k == key)
}

/// Move the legacy keys of a config object into `plugins` (see the module docs). Returns what
/// moved, one line each ("claude_dir → plugins.claude_code.settings.claude_dir"); empty when the
/// object has no legacy key. A legacy value of the wrong shape is left in place, where
/// `check_config` names it as an unknown key.
pub fn migrate_legacy(map: &mut Map<String, Value>) -> Vec<String> {
    let mut moved = Vec::new();
    let had_plugins = map.contains_key("plugins");
    let mut plugins = match map.remove("plugins") {
        Some(Value::Object(p)) => p,
        Some(Value::Null) | None => Map::new(),
        Some(other) => {
            // Not an object: leave everything for `check_config` to name.
            map.insert("plugins".into(), other);
            return moved;
        }
    };
    for (key, provider, setting) in SETTING_KEYS {
        let Some(v) = map.remove(key) else { continue };
        let entry = plugin_entry(&mut plugins, provider);
        let settings = entry
            .entry("settings")
            .or_insert_with(|| Value::Object(Map::new()));
        match settings {
            Value::Object(s) => {
                s.entry(setting).or_insert(v);
                moved.push(format!("{key} → plugins.{provider}.settings.{setting}"));
            }
            _ => {
                map.insert(key.into(), v);
            }
        }
    }
    for (key, plugin_key) in PER_PROVIDER_KEYS {
        let Some(v) = map.remove(key) else { continue };
        let Value::Object(per) = v else {
            if v.is_null() {
                moved.push(format!("{key} (null) dropped"));
            } else {
                map.insert(key.into(), v);
            }
            continue;
        };
        if per.is_empty() {
            moved.push(format!("{key} (empty) dropped"));
        }
        for (provider, value) in per {
            plugin_entry(&mut plugins, &provider)
                .entry(plugin_key)
                .or_insert(value);
            moved.push(format!(
                "{key}.{provider} → plugins.{provider}.{plugin_key}"
            ));
        }
    }
    if had_plugins || !moved.is_empty() {
        map.insert("plugins".into(), Value::Object(plugins));
    }
    // Only a file from before plugins (no `plugins` yet): one the move already wrote has it, so a
    // user who deletes `summary_provider` there and pastes a legacy key back doesn't get it again.
    if !had_plugins && !moved.is_empty() && map.get("summary_provider").is_none_or(Value::is_null) {
        map.insert("summary_provider".into(), LEGACY_SUMMARY_PROVIDER.into());
        moved.push(format!("summary_provider set to {LEGACY_SUMMARY_PROVIDER}"));
    }
    moved
}

/// `plugins.<provider>` as an object, made if missing (a non-object is replaced: `check_config`
/// already refused it, so the app never writes over one).
fn plugin_entry<'a>(
    plugins: &'a mut Map<String, Value>,
    provider: &str,
) -> &'a mut Map<String, Value> {
    let v = plugins
        .entry(provider)
        .or_insert_with(|| Value::Object(Map::new()));
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().expect("an object")
}

/// Whether the config file's text has legacy keys at the top level.
pub fn has_legacy_keys(text: &str) -> bool {
    serde_json::from_str::<Ordered>(text)
        .is_ok_and(|Ordered(keys)| keys.iter().any(|(k, _)| is_legacy_key(k)))
}

/// One top-level key: as written (`Raw`), or a value written again (`New`).
pub(super) enum Key {
    Raw(Box<RawValue>),
    New(Value),
}

/// `text` (a JSON object) with its top-level keys changed by `change`, the legacy keys moved
/// into `plugins` first (`migrate_legacy`). Keys `change` doesn't touch keep their text as
/// written and their order; `plugins` and `summary_provider` are written again where the first
/// legacy key was (or where they were, or at the end). Only the top level is re-indented.
pub(super) fn edit(
    text: &str,
    change: impl FnOnce(&mut Vec<(String, Key)>) -> Result<(), ConfigError>,
) -> Result<String, ConfigError> {
    let err = |what: &str, e: &dyn std::fmt::Display| ConfigError(format!("{what}: {e}"));
    let Ordered(raw) = serde_json::from_str(text).map_err(|e| err("not a JSON object", &e))?;
    let mut keys: Vec<(String, Key)> = raw.into_iter().map(|(k, v)| (k, Key::Raw(v))).collect();
    migrate_keys(&mut keys)?;
    change(&mut keys)?;
    let mut out = String::from("{\n");
    for (i, (k, v)) in keys.iter().enumerate() {
        let key = serde_json::to_string(k).map_err(|e| err("key", &e))?;
        let value = match v {
            Key::Raw(r) => r.get().to_owned(),
            Key::New(v) => serde_json::to_string_pretty(v)
                .map_err(|e| err(k, &e))?
                .replace('\n', "\n  "),
        };
        out.push_str(&format!("  {key}: {value}"));
        out.push_str(if i + 1 < keys.len() { ",\n" } else { "\n" });
    }
    out.push_str("}\n");
    Ok(out)
}

/// `migrate_legacy` over a file's ordered keys (see `edit`).
fn migrate_keys(keys: &mut Vec<(String, Key)>) -> Result<(), ConfigError> {
    let Some(first) = keys.iter().position(|(k, _)| is_legacy_key(k)) else {
        return Ok(());
    };
    let mut map = Map::new();
    for (k, v) in keys.iter() {
        if is_legacy_key(k) || k == "plugins" || k == "summary_provider" {
            let value = match v {
                Key::Raw(r) => {
                    serde_json::from_str(r.get()).map_err(|e| ConfigError(format!("{k}: {e}")))?
                }
                Key::New(v) => v.clone(),
            };
            map.insert(k.clone(), value);
        }
    }
    migrate_legacy(&mut map);
    // Keys left in the map (a legacy value of the wrong shape) stay where they were.
    let mut out: Vec<(String, Key)> = Vec::new();
    let mut placed = false;
    for (i, (k, v)) in std::mem::take(keys).into_iter().enumerate() {
        let moved_here = is_legacy_key(&k) || k == "plugins" || k == "summary_provider";
        if i >= first && !placed && moved_here {
            for name in ["summary_provider", "plugins"] {
                if let Some(v) = map.remove(name) {
                    out.push((name.to_owned(), Key::New(v)));
                }
            }
            placed = true;
        }
        if moved_here {
            if let Some(v) = map.remove(&k) {
                out.push((k, Key::New(v)));
            }
            continue;
        }
        out.push((k, v));
    }
    *keys = out;
    Ok(())
}

/// Set `plugins.<provider>.<key>` to `value` in a file's ordered keys (see `edit`).
pub(super) fn set_plugin_key(
    keys: &mut Vec<(String, Key)>,
    provider: ProviderId,
    key: &str,
    value: Value,
) -> Result<(), ConfigError> {
    let slot = keys.iter().position(|(k, _)| k == "plugins");
    let mut plugins = match slot.map(|i| &keys[i].1) {
        None => Map::new(),
        Some(Key::Raw(r)) => match serde_json::from_str::<Value>(r.get()) {
            Ok(Value::Object(m)) => m,
            Ok(Value::Null) => Map::new(),
            Ok(_) => return Err(ConfigError("plugins isn't an object".into())),
            Err(e) => return Err(ConfigError(format!("plugins: {e}"))),
        },
        Some(Key::New(Value::Object(m))) => m.clone(),
        Some(Key::New(_)) => Map::new(),
    };
    let entry = plugins
        .entry(provider.as_str())
        .or_insert_with(|| Value::Object(Map::new()));
    match entry {
        Value::Object(e) => {
            e.insert(key.to_owned(), value);
        }
        _ => {
            return Err(ConfigError(format!("plugins.{provider} isn't an object")));
        }
    }
    let v = Key::New(Value::Object(plugins));
    match slot {
        Some(i) => keys[i].1 = v,
        None => keys.push(("plugins".to_owned(), v)),
    }
    Ok(())
}

/// The file the config file is kept in before its first migration.
pub fn pre_plugins_file(file: &Path) -> PathBuf {
    let mut name = file.file_name().unwrap_or_default().to_os_string();
    name.push(PRE_PLUGINS_SUFFIX);
    file.with_file_name(name)
}

/// Keep `text` (the file as it was) in `config.json.pre-plugins`, unless that exists already.
fn keep_pre_plugins(file: &Path, text: &str) -> Result<(), ConfigError> {
    let backup = pre_plugins_file(file);
    if std::fs::symlink_metadata(&backup).is_err() {
        std::fs::write(&backup, text)
            .map_err(|e| ConfigError(format!("backup {}: {e}", backup.display())))?;
    }
    Ok(())
}

/// Keep `text` in `config.json.pre-plugins` (unless that exists) when it is a file from before
/// plugins: one with legacy keys, or a JSON object with neither `plugins` nor `summary_provider`.
/// For a write that comes before the startup steps took the backup (a program path found while
/// the file was being edited, or while the store couldn't be opened).
pub(crate) fn keep_if_pre_plugins(file: &Path, text: &str) -> Result<(), ConfigError> {
    let pre = has_legacy_keys(text)
        || serde_json::from_str::<Value>(text)
            .ok()
            .and_then(|v| {
                v.as_object()
                    .map(|m| !m.contains_key("plugins") && !m.contains_key("summary_provider"))
            })
            .unwrap_or(false);
    if pre {
        keep_pre_plugins(file, text)
    } else {
        Ok(())
    }
}

/// Move the config file's legacy keys into `plugins`, in the file (see the module docs). The
/// file as it was is copied to `config.json.pre-plugins` first, unless that exists already.
/// Returns what moved; empty (nothing written) when the file is missing or has no legacy key.
/// A file that isn't a JSON object is left alone.
pub fn migrate_config_file(file: &Path) -> Result<Vec<String>, ConfigError> {
    let mut moved = Vec::new();
    rewrite(
        file,
        |what, e| ConfigError(format!("{what}: {e}")),
        || ConfigError("the file kept changing while it was migrated".into()),
        |text| {
            let Some(text) = text.filter(|t| has_legacy_keys(t)) else {
                return Ok(None);
            };
            moved = match serde_json::from_str::<Value>(text) {
                Ok(Value::Object(mut m)) => migrate_legacy(&mut m),
                _ => return Ok(None),
            };
            keep_pre_plugins(file, text)?;
            edit(text, |_| Ok(())).map(Some)
        },
    )?;
    Ok(moved)
}

/// Set `summary_provider` to `provider` in the config file unless it sets one already (a value
/// other than null), creating the file from the template if it is missing. An existing file from
/// before plugins is kept in `config.json.pre-plugins` first (unless that exists), so the release
/// before plugins can have it back. True when written.
pub fn ensure_summary_provider(file: &Path, provider: ProviderId) -> Result<bool, ConfigError> {
    rewrite(
        file,
        |what, e| ConfigError(format!("{what}: {e}")),
        || ConfigError("the file kept changing while summary_provider was set".into()),
        |old| {
            let text = old.map_or_else(Config::template, str::to_owned);
            let set = serde_json::from_str::<Value>(&text)
                .ok()
                .and_then(|v| v.get("summary_provider").cloned())
                .is_some_and(|v| !v.is_null());
            if set {
                return Ok(None);
            }
            if let Some(old) = old {
                keep_if_pre_plugins(file, old)?;
            }
            edit(&text, |keys| {
                let v = Key::New(provider.as_str().into());
                match keys.iter().position(|(k, _)| k == "summary_provider") {
                    Some(i) => keys[i].1 = v,
                    None => keys.push(("summary_provider".to_owned(), v)),
                }
                Ok(())
            })
            .map(Some)
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Paths;

    fn paths() -> Paths {
        Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        }
    }

    const LEGACY: &str = r#"{
  "projects_root": "~/src",
  "claude_dir": "~/.claude-alt",
  "agy_dir": "/opt/agy",
  "claude_data_dirs": ["~/A/Claude", "/B/Claude-work"],
  "claude_data_root": "",
  "opencode_dir": "",
  "cli_account": "me",
  "summary_templates": {"opencode": "", "claude_code": "claude -p"},
  "provider_paths": {"agy": "/opt/bin/agy"},
  "tags": []
}
"#;

    #[test]
    fn legacy_keys_move_into_plugins_and_summaries_stay_with_agy() {
        let mut m: Map<String, Value> = serde_json::from_str(LEGACY).unwrap();
        let moved = migrate_legacy(&mut m);
        assert!(moved.len() >= 8, "{moved:#?}");
        assert!(!m.keys().any(|k| is_legacy_key(k)));
        assert_eq!(m["summary_provider"], "agy");
        let p = &m["plugins"];
        assert_eq!(p["claude_code"]["settings"]["claude_dir"], "~/.claude-alt");
        assert_eq!(
            p["claude_code"]["settings"]["data_dirs"],
            serde_json::json!(["~/A/Claude", "/B/Claude-work"])
        );
        assert_eq!(p["agy"]["settings"]["data_dir"], "/opt/agy");
        assert_eq!(p["agy"]["program_path"], "/opt/bin/agy");
        assert_eq!(p["opencode"]["summary_template"], "");
        assert_eq!(p["claude_code"]["summary_template"], "claude -p");
        // Nothing to move: nothing changes, and summary_provider isn't set.
        let mut fresh: Map<String, Value> = serde_json::from_str(r#"{"tags": []}"#).unwrap();
        assert!(migrate_legacy(&mut fresh).is_empty());
        assert!(!fresh.contains_key("summary_provider"));
        assert!(!fresh.contains_key("plugins"));
    }

    #[test]
    fn a_legacy_file_loads_as_the_same_config() {
        let c = Config::parse(LEGACY, &paths()).unwrap();
        assert_eq!(c.claude_dir, PathBuf::from("/home/u/.claude-alt"));
        assert_eq!(c.agy_dir, PathBuf::from("/opt/agy"));
        assert_eq!(
            c.claude_data_dirs,
            Some(vec![
                PathBuf::from("/home/u/A/Claude"),
                PathBuf::from("/B/Claude-work")
            ])
        );
        assert_eq!(
            c.provider_paths[&crate::providers::agy::ID],
            PathBuf::from("/opt/bin/agy")
        );
        assert_eq!(c.summary_templates[&crate::providers::opencode::ID], "");
        assert_eq!(
            c.summary_templates[&crate::providers::agy::ID],
            crate::summaries::default_template(crate::providers::agy::ID)
        );
        assert_eq!(c.summary_provider, ProviderId::new("agy"));
        assert!(crate::model::check_config(LEGACY, &paths()).is_ok());
    }

    #[test]
    fn a_legacy_key_in_a_migrated_file_doesnt_bring_summary_provider_back() {
        let text = r#"{"plugins": {}, "opencode_dir": "/oc"}"#;
        let c = Config::parse(text, &paths()).unwrap();
        assert_eq!(c.opencode_dir, PathBuf::from("/oc"));
        assert_eq!(c.summary_provider, None);
    }

    #[test]
    fn a_kept_new_value_wins_over_its_legacy_key() {
        let text = r#"{"claude_dir": "/old", "plugins": {"claude_code": {"settings": {"claude_dir": "/new"}}}, "summary_provider": "opencode"}"#;
        let c = Config::parse(text, &paths()).unwrap();
        assert_eq!(c.claude_dir, PathBuf::from("/new"));
        assert_eq!(c.summary_provider, ProviderId::new("opencode"));
    }

    struct Dir(PathBuf);
    impl Dir {
        fn new(tag: &str) -> Dir {
            let d = std::env::temp_dir().join(format!(
                "switchyard-cfgmig-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_app_migrates_the_file_once_and_keeps_the_old_one() {
        let d = Dir::new("file");
        let file = d.0.join("config.json");
        std::fs::write(&file, LEGACY).unwrap();
        let moved = migrate_config_file(&file).unwrap();
        assert!(!moved.is_empty());
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!has_legacy_keys(&text), "{text}");
        assert_eq!(
            std::fs::read_to_string(pre_plugins_file(&file)).unwrap(),
            LEGACY
        );
        // The other keys keep their place and text.
        assert!(text.starts_with("{\n  \"projects_root\": \"~/src\",\n  \"summary_provider\": \"agy\",\n  \"plugins\": {"), "{text}");
        assert!(text.contains("\"cli_account\": \"me\""));
        assert_eq!(
            Config::parse(&text, &paths()).unwrap(),
            Config::parse(LEGACY, &paths()).unwrap()
        );
        // Again: nothing to do, and the backup isn't replaced.
        assert!(migrate_config_file(&file).unwrap().is_empty());
        std::fs::write(&file, r#"{"agy_dir": "/x"}"#).unwrap();
        migrate_config_file(&file).unwrap();
        assert_eq!(
            std::fs::read_to_string(pre_plugins_file(&file)).unwrap(),
            LEGACY
        );
        // No file: nothing written.
        let none = d.0.join("none.json");
        assert!(migrate_config_file(&none).unwrap().is_empty());
        assert!(!none.exists());
    }

    #[test]
    fn summary_provider_is_set_once_and_never_over_a_users_choice() {
        let d = Dir::new("sp");
        let file = d.0.join("config.json");
        let agy = ProviderId::new("agy").unwrap();
        // No file: made from the template, with the key set.
        assert!(ensure_summary_provider(&file, agy).unwrap());
        let c = Config::parse(&std::fs::read_to_string(&file).unwrap(), &paths()).unwrap();
        assert_eq!(c.summary_provider, Some(agy));
        assert!(!ensure_summary_provider(&file, agy).unwrap());
        // A file it made has nothing to keep for the release before plugins.
        let backup = pre_plugins_file(&file);
        assert!(!backup.exists());
        std::fs::write(&file, "{\"summary_provider\": \"opencode\"}\n").unwrap();
        assert!(!ensure_summary_provider(&file, agy).unwrap());
        std::fs::write(&file, "{\"tags\": []}\n").unwrap();
        assert!(ensure_summary_provider(&file, agy).unwrap());
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            "{\n  \"tags\": [],\n  \"summary_provider\": \"agy\"\n}\n"
        );
        // A file it changed is kept as it was, and a backup already there is never overwritten.
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "{\"tags\": []}\n"
        );
        std::fs::write(&file, "{\"work_repos\": []}\n").unwrap();
        assert!(ensure_summary_provider(&file, agy).unwrap());
        assert_eq!(
            std::fs::read_to_string(&backup).unwrap(),
            "{\"tags\": []}\n"
        );
        // A file this release wrote (it has `plugins`) is no file from before plugins: not kept.
        std::fs::remove_file(&backup).unwrap();
        std::fs::write(&file, "{\"plugins\": {}}\n").unwrap();
        assert!(ensure_summary_provider(&file, agy).unwrap());
        assert!(!backup.exists());
    }
}
