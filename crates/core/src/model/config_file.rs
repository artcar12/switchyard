//! Checking and watching the config file (spec §3 Config file: "the app watches it and reloads;
//! `doctor` validates it").
//!
//! - `check_config` names every problem in the file's text, one line each: not JSON, a key set
//!   twice (at any depth: `account_class` and the other maps too), an unknown key (with the known key it is probably a typo of), a value of the wrong
//!   type or an unknown enum name (each key on its own, so one bad value doesn't hide the next),
//!   and values serde accepts but that can't work (a relative path, a repo name with a slash, an
//!   empty name, a tag colour that isn't a colour, `max_input_chars` or `index_fallback_secs`
//!   0, a summary template that doesn't parse; an empty one is off, not a problem). The config has no regex
//!   or glob fields. `switchyard doctor` prints the lines; the engine refuses a reload with any.
//! - `read_config` reads the file and checks it. A missing file is the defaults, not a problem:
//!   the file is optional until the user opens it. A symlink whose target is missing is one.
//! - `ConfigWatch` reads the file again when it changed: its mtime, size, inode or device differ
//!   from the last read (a poll on the engine's index cadence, so no file-system watcher thread).
//!   The stamp is taken before and after the read; a file that changed meanwhile (an editor
//!   mid-save) is read again at the next poll. A file that disappears counts only when it is
//!   still gone at the next poll, so an editor that saves by rename (a moment with no file)
//!   doesn't bring the defaults in for one poll. Likewise a file with problems written less than
//!   `YOUNG` ago is read once more at the next poll before they count, so an editor that
//!   truncates and writes in place doesn't flash "not valid JSON".
//! - The watch keeps a copy of the last text that checked out next to the file
//!   (`LAST_GOOD_FILE`, written atomically, removed when the file is gone), so an app started over
//!   a file with problems starts from it rather than from the defaults (`ConfigWatch::load`).

use std::collections::BTreeSet;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde_json::value::RawValue;

use super::config::{Config, Ordered, Paths};

/// The copy of the last config text that checked out, next to the config file.
pub const LAST_GOOD_FILE: &str = "config.last-good.json";

/// A file with problems younger than this may be mid-save: it is read once more first.
const YOUNG: Duration = Duration::from_secs(1);

/// Every problem in the config file's `text`, or the config it holds (paths resolved against
/// `paths`) when there is none.
pub fn check_config(text: &str, paths: &Paths) -> Result<Config, Vec<String>> {
    // A file from before plugins is checked as it loads: legacy keys moved into `plugins`.
    let migrated = super::config_migrate::has_legacy_keys(text)
        .then(|| super::config_migrate::edit(text, |_| Ok(())).ok())
        .flatten();
    let mut problems = Vec::new();
    if migrated.is_some()
        && let Ok(Ordered(old)) = serde_json::from_str::<Ordered>(text)
    {
        // Keys set twice inside a legacy key: the move keeps one, so name them here.
        for (key, raw) in old
            .iter()
            .filter(|(k, _)| super::config_migrate::is_legacy_key(k))
        {
            duplicates(key, raw, &mut problems);
        }
    }
    let text = migrated.as_deref().unwrap_or(text);
    let Ordered(keys) = match serde_json::from_str::<Ordered>(text) {
        Ok(k) => k,
        Err(e) if e.is_syntax() || e.is_eof() => return Err(vec![format!("not valid JSON: {e}")]),
        Err(e) => return Err(vec![format!("not a JSON object: {}", no_position(&e))]),
    };
    let known = known_keys();
    let mut seen = BTreeSet::new();
    for (key, raw) in &keys {
        if !seen.insert(key.as_str()) {
            problems.push(format!("`{key}` is set more than once"));
            continue;
        }
        if !known.contains(key) {
            problems.push(unknown_key(key, &known));
            continue;
        }
        let before = problems.len();
        duplicates(key, raw, &mut problems);
        let named_twice = problems.len() > before;
        // The key on its own, over the defaults: its type and enum names.
        let one = format!(
            "{{{}: {}}}",
            serde_json::to_string(key).unwrap_or_default(),
            raw.get()
        );
        match serde_json::from_str::<Config>(&one) {
            Ok(c) => values(key, &c, &mut problems),
            // serde names a struct's field set twice too: once is enough.
            Err(e) if named_twice && e.to_string().starts_with("duplicate field") => {}
            Err(e) => problems.push(format!("`{key}`: {}", no_position(&e))),
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    // Each key passed on its own; the whole is parsed once more, as the app loads it.
    Config::parse(text, paths).map_err(|e| vec![e.0])
}

/// Keys set twice inside `raw` (the value at `path`), at any depth.
fn duplicates(path: &str, raw: &RawValue, out: &mut Vec<String>) {
    if let Ok(Ordered(keys)) = serde_json::from_str::<Ordered>(raw.get()) {
        let mut seen = BTreeSet::new();
        for (key, value) in &keys {
            let at = format!("{path}.{key}");
            if seen.insert(key.as_str()) {
                duplicates(&at, value, out);
            } else {
                out.push(format!("`{at}` is set more than once"));
            }
        }
    } else if let Ok(items) = serde_json::from_str::<Vec<Box<RawValue>>>(raw.get()) {
        for (i, value) in items.iter().enumerate() {
            duplicates(&format!("{path}[{i}]"), value, out);
        }
    }
}

/// The config file at `file`, checked: the defaults when it is missing, its problems (or why it
/// can't be read) otherwise.
pub fn read_config(file: &Path, paths: &Paths) -> Result<Config, Vec<String>> {
    match read_text(file)? {
        Some(text) => check_config(&text, paths),
        None => Ok(Config::defaults(paths)),
    }
}

/// The file's text; `None` when it is missing (a symlink to nothing is a problem).
pub(super) fn read_text(file: &Path) -> Result<Option<String>, Vec<String>> {
    match std::fs::read_to_string(file) {
        Ok(text) => Ok(Some(text)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            if std::fs::symlink_metadata(file).is_ok() {
                return Err(vec!["it is a symlink whose target is missing".to_owned()]);
            }
            Ok(None)
        }
        Err(e) => Err(vec![format!("can't read it: {e}")]),
    }
}

/// The config file's problems as one line (the engine's error, the UI's notice).
pub fn problems_line(problems: &[String]) -> String {
    problems.join("; ")
}

/// Reads the config file when it changed (see the module docs).
#[derive(Debug)]
pub struct ConfigWatch {
    file: PathBuf,
    paths: Paths,
    /// The file as of the last read; `None` before the first read and after a read that raced a
    /// write, so the next poll reads it.
    seen: Option<Stamp>,
    /// The last poll found the file gone (after a read of it): it counts if still gone.
    gone_once: bool,
    /// The last poll put off a young file's problems: read it again even if unchanged.
    recheck: bool,
    /// The text in `LAST_GOOD_FILE`, as last written or read.
    saved: Option<String>,
}

/// What a change shows in: `None` when the file is missing (or can't be stat'ed).
pub(super) type Stamp = Option<(Option<SystemTime>, u64, u64, u64)>;

pub(super) fn stamp(file: &Path) -> Stamp {
    // Through a symlink: a config file kept elsewhere (a dotfiles repo) is watched where it is.
    let m = std::fs::metadata(file).ok()?;
    Some((m.modified().ok(), m.len(), m.ino(), m.dev()))
}

impl ConfigWatch {
    pub fn new(file: PathBuf, paths: Paths) -> ConfigWatch {
        ConfigWatch {
            file,
            paths,
            seen: None,
            gone_once: false,
            recheck: false,
            saved: None,
        }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The config to start with: the file's, else (it has problems) the last text that checked
    /// out (`LAST_GOOD_FILE`), else the defaults; and the problems as one line.
    pub fn load(&mut self) -> (Config, Option<String>) {
        match self.read() {
            Ok(c) => (c, None),
            Err(e) => {
                let saved = std::fs::read_to_string(self.last_good_file()).ok();
                let good = saved.and_then(|t| check_config(&t, &self.paths).ok());
                (
                    good.unwrap_or_else(|| Config::defaults(&self.paths)),
                    Some(e),
                )
            }
        }
    }

    /// The file again if it changed since the last read (always at the first call): its config,
    /// or its problems as one line. `None` when unchanged, or put off for one poll (see the
    /// module docs).
    pub fn poll(&mut self) -> Option<Result<Config, String>> {
        let now = stamp(&self.file);
        if now.is_some() {
            self.gone_once = false;
        }
        let recheck = std::mem::take(&mut self.recheck);
        if self.seen.is_some() && self.seen == Some(now) && !recheck {
            return None;
        }
        let was_there = self.seen.is_some_and(|s| s.is_some());
        if now.is_none() && was_there && !std::mem::replace(&mut self.gone_once, true) {
            return None;
        }
        self.gone_once = false;
        let read = self.read();
        // Written just now and not right: maybe mid-save. Once more at the next poll.
        if read.is_err() && !recheck && now.is_some_and(young) {
            self.recheck = true;
            return None;
        }
        Some(read)
    }

    /// `LAST_GOOD_FILE` next to the config file.
    pub fn last_good_file(&self) -> PathBuf {
        self.file.with_file_name(LAST_GOOD_FILE)
    }

    fn read(&mut self) -> Result<Config, String> {
        let before = stamp(&self.file);
        let text = read_text(&self.file);
        // Changed during the read: what was read may be half a save; read again next time.
        let steady = stamp(&self.file) == before;
        self.seen = steady.then_some(before);
        let read = match text {
            Ok(Some(text)) => {
                let checked = check_config(&text, &self.paths);
                if checked.is_ok() && steady {
                    self.save(Some(text));
                }
                checked
            }
            Ok(None) => {
                self.save(None);
                Ok(Config::defaults(&self.paths))
            }
            Err(e) => Err(e),
        };
        read.map_err(|p| problems_line(&p))
    }

    /// Keep `text` as the last good config (`None`: there is no file, so none). Best effort: a
    /// copy that can't be written only costs the fallback at the next start.
    fn save(&mut self, text: Option<String>) {
        let copy = self.last_good_file();
        if self.saved.is_none() {
            self.saved = std::fs::read_to_string(&copy).ok();
        }
        if self.saved == text {
            return;
        }
        let done = match &text {
            Some(t) => {
                let tmp = copy.with_extension("json.tmp");
                std::fs::write(&tmp, t).and_then(|()| std::fs::rename(&tmp, &copy))
            }
            None => std::fs::remove_file(&copy),
        };
        if done.is_ok() {
            self.saved = text;
        }
    }
}

/// Written less than `YOUNG` ago (by its mtime).
pub(super) fn young(stamp: (Option<SystemTime>, u64, u64, u64)) -> bool {
    stamp
        .0
        .and_then(|m| SystemTime::now().duration_since(m).ok())
        .is_some_and(|age| age < YOUNG)
}

/// The keys the file may set (those of the template).
fn known_keys() -> Vec<String> {
    serde_json::from_str::<Ordered>(&Config::template())
        .map(|Ordered(keys)| keys.into_iter().map(|(k, _)| k).collect())
        .unwrap_or_default()
}

/// serde's message without its " at line L column C", which points into the one-key text
/// `check_config` parsed, not into the file.
fn no_position(e: &serde_json::Error) -> String {
    let text = e.to_string();
    match text.rfind(" at line ") {
        Some(i) => text[..i].to_owned(),
        None => text,
    }
}

fn unknown_key(key: &str, known: &[String]) -> String {
    let near = known
        .iter()
        .map(|k| (edit_distance(key, k), k))
        .filter(|(d, _)| *d <= 2)
        .min();
    match near {
        Some((_, k)) => format!("unknown key `{key}` (did you mean `{k}`?)"),
        None => format!("unknown key `{key}`"),
    }
}

/// Levenshtein distance, for typo hints.
fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut prev = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let cur = row[j + 1];
            row[j + 1] = (prev + usize::from(ca != *cb)).min(row[j] + 1).min(cur + 1);
            prev = cur;
        }
    }
    row[b.len()]
}

/// Problems in a value serde accepted: `c` holds `key` as written (paths not resolved), every
/// other key at its default.
fn values(key: &str, c: &Config, out: &mut Vec<String>) {
    fn path(out: &mut Vec<String>, name: &str, p: &Path) {
        // Empty is the default; `~/...` expands to the home dir at load.
        let ok = p.as_os_str().is_empty() || p.is_absolute() || p.starts_with("~");
        if !ok {
            out.push(format!(
                "`{name}`: {:?} is a relative path; use an absolute path or one starting with ~/",
                p.display().to_string()
            ));
        }
    }
    match key {
        "projects_root" => path(out, key, &c.projects_root),
        "summary_dir" => path(out, key, &c.summary_dir),
        "plugins" => {
            for (id, p) in &c.plugins {
                plugin(out, *id, p, &path);
            }
        }
        "worktree_dirs" => {
            for (i, d) in c.worktree_dirs.iter().flatten().enumerate() {
                let p = Path::new(d);
                if d.trim().is_empty() {
                    out.push(format!("`worktree_dirs[{i}]` is empty"));
                } else if p.is_absolute()
                    || p.starts_with("~")
                    || p.components().any(|c| c == std::path::Component::ParentDir)
                {
                    out.push(format!(
                        "`worktree_dirs[{i}]`: {d:?} must be a folder inside a repo, such as \
                         .claude/worktrees"
                    ));
                }
            }
        }
        "work_repos" => {
            let mut seen = BTreeSet::new();
            for (i, repo) in c.work_repos.iter().enumerate() {
                if repo.trim().is_empty() {
                    out.push(format!("`work_repos[{i}]` is empty"));
                } else if repo.contains('/') {
                    out.push(format!(
                        "`work_repos[{i}]`: {repo:?} has a slash; list repo names (the folder \
                         under projects_root), not paths"
                    ));
                } else if !seen.insert(repo) {
                    out.push(format!("`work_repos`: {repo:?} is listed twice"));
                }
            }
        }
        "instance_accounts" => {
            for (instance, account) in &c.instance_accounts {
                if instance.is_empty() {
                    out.push("`instance_accounts`: an instance name is empty".into());
                }
                if account.trim().is_empty() {
                    out.push(format!(
                        "`instance_accounts.{instance}`: the account label is empty"
                    ));
                }
            }
        }
        "cli_account" if c.cli_account.trim().is_empty() => {
            out.push("`cli_account` is empty".into());
        }
        "account_class" if c.account_class.keys().any(|a| a.trim().is_empty()) => {
            out.push("`account_class`: an account label is empty".into());
        }
        "tags" => {
            let mut seen = BTreeSet::new();
            for (i, tag) in c.tags.iter().enumerate() {
                if tag.name.trim().is_empty() {
                    out.push(format!("`tags[{i}].name` is empty"));
                } else if !seen.insert(tag.name.as_str()) {
                    out.push(format!("`tags`: {:?} is defined twice", tag.name));
                }
                if let Some(color) = &tag.color
                    && !is_colour(color)
                {
                    out.push(format!(
                        "`tags[{i}].color`: {color:?} isn't a colour (#rgb, #rrggbb or a name \
                         such as teal)"
                    ));
                }
            }
        }
        "max_input_chars" if c.max_input_chars == 0 => {
            out.push("`max_input_chars` is 0: a summary could send nothing".into());
        }
        "index_fallback_secs" if c.index_fallback_secs == 0 => {
            out.push("`index_fallback_secs` is 0: it must be at least 1 second".into());
        }
        _ => {}
    }
}

/// Problems in one provider's entry in `plugins` (`id`'s manifest says which settings it has; a
/// provider no manifest claims is left alone: it may be a plugin that isn't installed).
fn plugin(
    out: &mut Vec<String>,
    id: super::ProviderId,
    p: &super::PluginConfig,
    path: &dyn Fn(&mut Vec<String>, &str, &Path),
) {
    use crate::providers::registry::{self, SettingKind};
    if let Some(prog) = &p.program_path {
        path(out, &format!("plugins.{id}.program_path"), prog);
    }
    // Empty is off; any other template must parse.
    if let Some(t) = p
        .summary_template
        .as_deref()
        .filter(|t| !t.trim().is_empty())
        && let Err(e) = crate::summaries::Template::parse(t)
    {
        out.push(format!("`plugins.{id}.summary_template`: {e}"));
    }
    let Some(m) = registry::manifest(id) else {
        return;
    };
    let names: Vec<String> = m.settings.iter().map(|d| d.name.to_owned()).collect();
    for (k, v) in &p.settings {
        let at = format!("plugins.{id}.settings.{k}");
        let Some(def) = m.settings.iter().find(|d| d.name == k) else {
            out.push(format!(
                "`plugins.{id}.settings`: {}",
                unknown_key(k, &names).replacen("key", "setting", 1)
            ));
            continue;
        };
        match (def.kind, v) {
            (SettingKind::Path, serde_json::Value::String(s)) => path(out, &at, Path::new(s)),
            (SettingKind::Path, _) => out.push(format!("`{at}`: a path (a string) is expected")),
            (SettingKind::Paths, serde_json::Value::Null) => {}
            (SettingKind::Paths, serde_json::Value::Array(items)) => {
                for (i, item) in items.iter().enumerate() {
                    match item.as_str() {
                        Some("") => out.push(format!("`{at}[{i}]` is empty")),
                        Some(s) => path(out, &format!("{at}[{i}]"), Path::new(s)),
                        None => out.push(format!("`{at}[{i}]`: a path (a string) is expected")),
                    }
                }
            }
            (SettingKind::Paths, _) => {
                out.push(format!("`{at}`: a list of paths, or null, is expected"));
            }
        }
    }
}

/// `#rgb`, `#rgba`, `#rrggbb`, `#rrggbbaa`, or a CSS colour name (letters only).
fn is_colour(s: &str) -> bool {
    match s.strip_prefix('#') {
        Some(hex) => {
            [3, 4, 6, 8].contains(&hex.len()) && hex.chars().all(|c| c.is_ascii_hexdigit())
        }
        None => (1..=32).contains(&s.len()) && s.chars().all(|c| c.is_ascii_alphabetic()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Class;

    fn paths() -> Paths {
        Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        }
    }

    fn problems(text: &str) -> Vec<String> {
        check_config(text, &paths()).unwrap_err()
    }

    #[test]
    fn a_good_file_is_its_config() {
        let text = r##"{"work_repos": ["garden"], "account_class": {"work": "work"},
                       "projects_root": "~/src", "tags": [{"name": "x", "color": "#0a0"}]}"##;
        let c = check_config(text, &paths()).unwrap();
        assert_eq!(c.work_repos, ["garden"]);
        assert_eq!(c.account_class["work"], Class::Work);
        assert_eq!(c.projects_root, PathBuf::from("/home/u/src"));
        assert_eq!(
            check_config(&Config::template(), &paths()).unwrap(),
            Config::defaults(&paths())
        );
        assert_eq!(
            check_config("{}", &paths()).unwrap(),
            Config::defaults(&paths())
        );
    }

    #[test]
    fn every_problem_is_named() {
        let text = r#"{
            "work_repo": ["garden"],
            "default_class": "wrk",
            "max_input_chars": "lots",
            "work_repos": ["a/b", "", "c", "c"],
            "claude_dir": "relative/dir",
            "plugins": {"agy": {"settings": {"dta_dir": "/x"}, "program_path": "rel"}},
            "tags": [{"name": "t", "colour": "red"}],
            "cli_account": "",
            "zzz_nothing_like_it": 1,
            "cli_account": "again"
        }"#;
        let p = problems(text);
        let expect = [
            "unknown key `work_repo` (did you mean `work_repos`?)",
            "`default_class`: unknown variant `wrk`, expected `work` or `personal`",
            "`max_input_chars`: invalid type: string \"lots\", expected u32",
            "`work_repos[0]`: \"a/b\" has a slash",
            "`work_repos[1]` is empty",
            "`work_repos`: \"c\" is listed twice",
            "`plugins.claude_code.settings.claude_dir`: \"relative/dir\" is a relative path",
            "`plugins.agy.program_path`: \"rel\" is a relative path",
            "`plugins.agy.settings`: unknown setting `dta_dir` (did you mean `data_dir`?)",
            "`tags`: unknown field `colour`",
            "`cli_account` is empty",
            "unknown key `zzz_nothing_like_it`",
            "`cli_account` is set more than once",
        ];
        assert_eq!(p.len(), expect.len(), "{p:#?}");
        for (got, want) in p.iter().zip(expect) {
            assert!(got.starts_with(want), "{got:?} should start with {want:?}");
            assert!(!got.contains("at line"), "{got}");
        }
        assert_eq!(problems("{\"zzz\": 1}"), ["unknown key `zzz`"]);
    }

    #[test]
    fn semantic_problems_are_named() {
        let p = problems(
            r#"{"tags": [{"name": "a", "color": "red; x"}, {"name": "a"}, {"name": " "}],
                "max_input_chars": 0, "index_fallback_secs": 0,
                "claude_data_dirs": ["~/ok", "rel", ""],
                "summary_templates": {"agy": " ", "opencode": "opencode 'x"},
                "instance_accounts": {"Claude": ""},
                "account_class": {"": "work"}}"#,
        );
        let joined = p.join("\n");
        for want in [
            "`tags[0].color`: \"red; x\" isn't a colour",
            "`tags`: \"a\" is defined twice",
            "`tags[2].name` is empty",
            "`max_input_chars` is 0",
            "`index_fallback_secs` is 0",
            "`plugins.claude_code.settings.data_dirs[1]`: \"rel\" is a relative path",
            "`plugins.claude_code.settings.data_dirs[2]` is empty",
            "`plugins.opencode.summary_template`: a ' quote isn't closed",
            "`instance_accounts.Claude`: the account label is empty",
            "`account_class`: an account label is empty",
        ] {
            assert!(joined.contains(want), "missing {want:?} in\n{joined}");
        }
        assert_eq!(p.len(), 10, "{joined}");
        assert!(is_colour("#AbC") && is_colour("teal") && !is_colour("#12") && !is_colour(""));
    }

    #[test]
    fn not_json_or_not_an_object() {
        let p = problems("{\"work_repos\": [\"a\",}");
        assert_eq!(p.len(), 1);
        assert!(
            p[0].starts_with("not valid JSON: ") && p[0].contains("line 1"),
            "{p:?}"
        );
        assert!(problems("")[0].starts_with("not valid JSON"));
        assert_eq!(problems("[1]").len(), 1);
        assert!(
            problems("[1]")[0].starts_with("not a JSON object"),
            "{:?}",
            problems("[1]")
        );
    }

    #[test]
    fn edit_distance_counts_edits() {
        assert_eq!(edit_distance("work_repo", "work_repos"), 1);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
    }

    /// A temp dir, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir()
                .join(format!("switchyard-cfgfile-{}-{tag}", std::process::id()));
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

    #[test]
    fn the_watch_reads_again_only_after_a_change() {
        let dir = Dir::new("watch");
        let file = dir.0.join("config.json");
        let mut w = ConfigWatch::new(file.clone(), paths());
        // Missing: the defaults, then nothing until the file appears.
        assert_eq!(w.load(), (Config::defaults(&paths()), None));
        assert!(w.poll().is_none());
        std::fs::write(&file, r#"{"work_repos": ["garden"]}"#).unwrap();
        let c = w.poll().unwrap().unwrap();
        assert_eq!(c.work_repos, ["garden"]);
        assert!(w.poll().is_none(), "unchanged");
        // Same length, new content: the mtime (or inode, after a rename) tells.
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&file, r#"{"work_repos": ["toys!!"]}"#).unwrap();
        assert_eq!(w.poll().unwrap().unwrap().work_repos, ["toys!!"]);
        // A bad edit: put off once (it may be mid-save), then its problems, once.
        std::fs::write(&file, r#"{"work_repos": "garden"}"#).unwrap();
        assert!(w.poll().is_none(), "young: read again first");
        let e = w.poll().unwrap().unwrap_err();
        assert!(e.starts_with("`work_repos`: invalid type"), "{e}");
        assert!(w.poll().is_none());
        // Gone for one poll (a save by rename): nothing; still gone at the next: the defaults.
        std::fs::remove_file(&file).unwrap();
        assert!(w.poll().is_none());
        std::fs::write(&file, r#"{"work_repos": ["back"]}"#).unwrap();
        assert_eq!(w.poll().unwrap().unwrap().work_repos, ["back"]);
        std::fs::remove_file(&file).unwrap();
        assert!(w.poll().is_none());
        assert_eq!(w.poll().unwrap().unwrap(), Config::defaults(&paths()));
        assert!(w.poll().is_none());
        // A symlink to nothing is a problem.
        let link = dir.0.join("link.json");
        std::os::unix::fs::symlink(dir.0.join("nowhere.json"), &link).unwrap();
        assert_eq!(
            read_config(&link, &paths()).unwrap_err(),
            ["it is a symlink whose target is missing"]
        );
        // Starting over a bad file with no good copy (the file was gone): the defaults and the
        // problem.
        assert!(!w.last_good_file().exists());
        std::fs::write(&file, "{").unwrap();
        let (c, e) = ConfigWatch::new(file, paths()).load();
        assert_eq!(c, Config::defaults(&paths()));
        assert!(e.unwrap().starts_with("not valid JSON"));
    }

    #[test]
    fn a_start_over_a_bad_file_uses_the_last_good_copy() {
        let dir = Dir::new("lastgood");
        let file = dir.0.join("config.json");
        let good = r#"{"work_repos": ["garden"]}"#;
        std::fs::write(&file, good).unwrap();
        let mut w = ConfigWatch::new(file.clone(), paths());
        assert_eq!(w.load().0.work_repos, ["garden"]);
        assert_eq!(std::fs::read_to_string(w.last_good_file()).unwrap(), good);
        // A typo saved before quitting: the next start uses the copy, and reports the typo.
        std::fs::write(&file, r#"{"work_repos": "garden"}"#).unwrap();
        let (c, e) = ConfigWatch::new(file.clone(), paths()).load();
        assert_eq!(c.work_repos, ["garden"]);
        assert!(e.unwrap().contains("invalid type"));
        assert_eq!(std::fs::read_to_string(w.last_good_file()).unwrap(), good);
    }

    #[test]
    fn an_old_file_with_problems_counts_at_once_and_a_return_resets_the_gone_poll() {
        let dir = Dir::new("old");
        let file = dir.0.join("config.json");
        std::fs::write(&file, "{").unwrap();
        let old = SystemTime::now() - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_modified(old)
            .unwrap();
        let mut w = ConfigWatch::new(file.clone(), paths());
        assert!(w.poll().unwrap().is_err(), "not young: no second read");
        // Gone for one poll, back unchanged (same stamp), then gone again: that counts only at
        // the poll after.
        let aside = dir.0.join("aside.json");
        std::fs::rename(&file, &aside).unwrap();
        assert!(w.poll().is_none());
        std::fs::rename(&aside, &file).unwrap();
        assert!(w.poll().is_none(), "unchanged");
        std::fs::remove_file(&file).unwrap();
        assert!(w.poll().is_none(), "gone once");
        assert_eq!(w.poll().unwrap().unwrap(), Config::defaults(&paths()));
    }

    #[test]
    fn keys_set_twice_inside_maps_are_named() {
        let p = problems(
            r#"{"account_class": {"me": "work", "me": "personal"},
                "provider_paths": {"agy": "/a", "agy": "/b"},
                "tags": [{"name": "a", "name": "b"}]}"#,
        );
        assert_eq!(
            p,
            [
                "`provider_paths.agy` is set more than once",
                "`account_class.me` is set more than once",
                "`tags[0].name` is set more than once",
            ]
        );
    }
}
