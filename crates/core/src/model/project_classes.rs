//! The shared project-classes file (spec §2 Classification): one hand-edited file outside every
//! repo, `~/.config/project-classes.json` (Linux: `${XDG_CONFIG_HOME:-~/.config}`), that other
//! tools read too:
//!
//! ```json
//! {"default": "personal", "work": ["<key>", "<prefix>*"], "tooling": ["<key>"], "_doc": "..."}
//! ```
//!
//! A key is the project key (`Session::project`, the first path segment under `projects_root`).
//! An entry ending in `*` matches every key that starts with what comes before it; any other
//! entry matches its key exactly. A key `work` or `tooling` matches is work; every other key
//! takes `default` (personal when the file doesn't set it). `tooling` lists work projects that
//! are internal tooling (each normally also in `work`; one listed only there is work too).
//!
//! The file belongs to its owner and to the other tools that read it, so Switchyard is lenient
//! where they may differ: keys it doesn't read (`_doc`, anything else, even set twice) are kept
//! and never a problem. What it does read must be right: `default` is `work` or `personal`, the
//! lists are arrays of non-empty strings without a slash, no entry twice, and none of those three
//! keys set twice. Problems name keys and entry positions, never an entry's text (the entries
//! are the owner's; they reach logs, `doctor` and the UI).
//!
//! - `ClassesWatch` reads the file again when it changed, as `ConfigWatch` reads `config.json`
//!   (mtime, size, inode; a vanished file counts at the second poll, a young file with problems
//!   is read once more), and keeps a copy of the last text that checked out (`last_good`, in the
//!   app's data dir, not beside the shared file), which a cold start over a file with problems
//!   starts from.
//! - `set_project_class` is the UI's per-project flip while the file exists: it adds the key to
//!   `work`, or takes its exact entry out of `work` and `tooling`. A key that can't be an exact
//!   entry (empty, a slash, a trailing `*`) is refused (`BadKey`); so is a flip the file can't
//!   express (a prefix entry or a work default keeps the key work); nothing is written then.
//! - `migrate_into` adds the old per-project flips and `work_repos` (spec §2: migrated once per
//!   machine; `classify::migrate_to_shared` and its marker, `migration_marker`).
//!
//! Writes go through `config::rewrite` (atomic, mode kept, through a symlink, again on the new
//! text when the file changed meanwhile) and change only the list they must: the rest of the
//! file stays byte for byte, the changed list keeps its entries' order (a new key goes last) and
//! its layout (one line, or one entry per line at the indentation it had).
//!
//! Accepted limits of a rewrite (no entry is ever lost to them): the rewritten list is written
//! with `\n` line ends, its entries re-escaped the standard way and one per line when it spanned
//! lines (a CRLF file, odd escapes or several entries on one line of a multi-line list come back
//! normalised in that list only); another process that writes the file between the re-read and
//! the rename can lose its write (the re-read narrows that window, nothing closes it); and a file
//! that is a hard link becomes a file of its own at the rename (a symlink is followed and kept).

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::value::RawValue;

use super::Class;
use super::config::{Paths, rewrite};
use super::config_file::{Stamp, read_text, stamp, young};

/// The shared file's name, in `~/.config` (Linux: `${XDG_CONFIG_HOME:-~/.config}`).
pub const PROJECT_CLASSES_FILE: &str = "project-classes.json";

/// The copy of the last shared-file text that checked out, in the app data dir.
pub const CLASSES_LAST_GOOD_FILE: &str = "project-classes.last-good.json";

/// The marker that the old flips and `work_repos` were moved into the shared file, once per
/// machine (`classify::migrate_to_shared`), named in the `switchyard` dir beside the shared file.
pub const MIGRATED_MARKER_FILE: &str = "project-classes.migrated.json";

/// The migration marker for the shared file at `file`: `<its dir>/switchyard/` +
/// `MIGRATED_MARKER_FILE`, beside the shared file so every build and every store on the machine
/// (a dev build, a rebuilt DB) finds the same one.
pub fn migration_marker(file: &Path) -> PathBuf {
    file.parent()
        .unwrap_or_else(|| Path::new("."))
        .join("switchyard")
        .join(MIGRATED_MARKER_FILE)
}

/// Why `key` can't be an exact entry in the shared file (empty, a slash, or a trailing `*`, which
/// would make it a prefix rule); `None` when it can.
pub fn key_problem(key: &str) -> Option<&'static str> {
    if key.trim().is_empty() {
        Some("a project key can't be empty")
    } else if key.contains('/') {
        Some("a project key can't contain a slash")
    } else if key.ends_with('*') {
        Some("a project key can't end in * (that would be a prefix rule)")
    } else {
        None
    }
}

/// Where the shared file is for this environment.
pub fn project_classes_file(paths: &Paths) -> PathBuf {
    project_classes_file_for(paths, cfg!(target_os = "linux"))
}

/// macOS: always `~/.config` (an app started from the Finder has no `XDG_CONFIG_HOME`, so the
/// app and a shell would disagree); Linux honours `XDG_CONFIG_HOME`, as the codebase does for the
/// Claude desktop data root there.
fn project_classes_file_for(paths: &Paths, linux: bool) -> PathBuf {
    let dir = match (&paths.xdg_config_home, linux) {
        (Some(x), true) => x.clone(),
        _ => paths.home.join(".config"),
    };
    dir.join(PROJECT_CLASSES_FILE)
}

/// The rules the shared file holds (see the module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectClasses {
    pub default: Class,
    pub work: Vec<String>,
    pub tooling: Vec<String>,
}

impl Default for ProjectClasses {
    fn default() -> Self {
        ProjectClasses {
            default: Class::Personal,
            work: Vec::new(),
            tooling: Vec::new(),
        }
    }
}

/// Whether `entry` (a key, or a prefix and `*`) matches the project key `key`.
pub fn entry_matches(entry: &str, key: &str) -> bool {
    match entry.strip_suffix('*') {
        Some(prefix) => key.starts_with(prefix),
        None => entry == key,
    }
}

impl ProjectClasses {
    /// The rules in the file's `text`, or every problem in it, one line each.
    pub fn parse(text: &str) -> Result<ProjectClasses, Vec<String>> {
        // serde's messages for a wrong value quote it, and the values are the owner's: the
        // problems below say what is wrong by key and position instead.
        let Borrowed(keys) = match serde_json::from_str::<Borrowed>(text) {
            Ok(k) => k,
            Err(e) if e.is_syntax() || e.is_eof() => {
                return Err(vec![format!("not valid JSON: {e}")]);
            }
            Err(_) => return Err(vec!["not a JSON object".to_owned()]),
        };
        let mut out = ProjectClasses::default();
        let mut problems = Vec::new();
        let mut seen = BTreeSet::new();
        for (key, raw) in &keys {
            let ours = matches!(key.as_str(), "default" | "work" | "tooling");
            // `_doc` and any other key: another reader's, kept as it is, even set twice.
            if !ours {
                continue;
            }
            if !seen.insert(key.as_str()) {
                problems.push(format!("`{key}` is set more than once"));
                continue;
            }
            if key == "default" {
                match serde_json::from_str::<Class>(raw.get()) {
                    Ok(c) => out.default = c,
                    Err(_) => problems.push("`default` must be \"work\" or \"personal\"".into()),
                }
                continue;
            }
            let Ok(values) = serde_json::from_str::<Vec<serde_json::Value>>(raw.get()) else {
                problems.push(format!("`{key}` must be a list of project keys"));
                continue;
            };
            let mut list = Vec::with_capacity(values.len());
            let mut first = std::collections::HashMap::new();
            for (i, value) in values.into_iter().enumerate() {
                let n = i + 1;
                let serde_json::Value::String(entry) = value else {
                    problems.push(format!("`{key}` entry {n} is not a string"));
                    continue;
                };
                if entry.trim().is_empty() {
                    problems.push(format!("`{key}` entry {n} is empty"));
                } else if entry.contains('/') {
                    problems.push(format!(
                        "`{key}` entry {n} has a slash; list project keys (the folder under \
                         projects_root) or a prefix and *, not paths"
                    ));
                } else if let Some(m) = first.get(&entry) {
                    problems.push(format!("`{key}` entry {n} repeats entry {m}"));
                } else {
                    first.insert(entry.clone(), n);
                }
                list.push(entry);
            }
            if key == "work" {
                out.work = list;
            } else {
                out.tooling = list;
            }
        }
        if problems.is_empty() {
            Ok(out)
        } else {
            Err(problems)
        }
    }

    /// The entry that makes `key` work (from `work`, else `tooling`), if one does.
    pub fn work_entry(&self, key: &str) -> Option<&str> {
        self.work
            .iter()
            .chain(&self.tooling)
            .find(|e| entry_matches(e, key))
            .map(String::as_str)
    }

    /// `key` is listed as work (or tooling, which is work).
    pub fn is_work(&self, key: &str) -> bool {
        self.work_entry(key).is_some()
    }

    /// `key` is listed as tooling.
    pub fn is_tooling(&self, key: &str) -> bool {
        self.tooling.iter().any(|e| entry_matches(e, key))
    }

    /// The class of project `key`: work when listed, else the file's default.
    pub fn class_of(&self, key: &str) -> Class {
        if self.is_work(key) {
            Class::Work
        } else {
            self.default
        }
    }

    /// One line for logs and `doctor`: counts only (the entries are the owner's).
    pub fn describe(&self) -> String {
        let name = match self.default {
            Class::Work => "work",
            Class::Personal => "personal",
        };
        format!(
            "{} work entries, {} tooling, default {name}",
            self.work.len(),
            self.tooling.len()
        )
    }
}

/// The file's top-level keys in their order, each value borrowed from the text (so its place in
/// the text is known).
struct Borrowed<'a>(Vec<(String, &'a RawValue)>);

impl<'de: 'a, 'a> Deserialize<'de> for Borrowed<'a> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<'a>(std::marker::PhantomData<&'a ()>);
        impl<'de: 'a, 'a> serde::de::Visitor<'de> for V<'a> {
            type Value = Borrowed<'a>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("a JSON object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut m: A,
            ) -> Result<Borrowed<'a>, A::Error> {
                let mut out = Vec::new();
                while let Some(kv) = m.next_entry::<String, &'de RawValue>()? {
                    out.push(kv);
                }
                Ok(Borrowed(out))
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

/// Why a write to the shared file didn't happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClassesWriteError {
    /// The file has problems (one line): fix it first.
    Invalid(String),
    /// The file can't say this (a prefix entry or the default keeps the key work); nothing was
    /// written.
    Cannot(String),
    /// The key can't be an exact entry (`key_problem`); nothing was written.
    BadKey(String),
    /// It couldn't be read or written.
    Io(String),
}

impl fmt::Display for ClassesWriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClassesWriteError::Invalid(e) => {
                write!(f, "{PROJECT_CLASSES_FILE} has problems: {e}")
            }
            ClassesWriteError::Cannot(e)
            | ClassesWriteError::BadKey(e)
            | ClassesWriteError::Io(e) => f.write_str(e),
        }
    }
}

impl std::error::Error for ClassesWriteError {}

/// The rules in `text`, its problems as a write error.
fn parse_for_write(text: Option<&str>) -> Result<(&str, ProjectClasses), ClassesWriteError> {
    let text = text.ok_or_else(|| {
        ClassesWriteError::Io(format!(
            "{PROJECT_CLASSES_FILE} is gone; nothing was written"
        ))
    })?;
    let rules =
        ProjectClasses::parse(text).map_err(|p| ClassesWriteError::Invalid(p.join("; ")))?;
    Ok((text, rules))
}

/// Edit the shared file through `config::rewrite`; `edit` returns the new rules' lists, or `None`
/// for no change. The rules in force afterwards.
fn write(
    file: &Path,
    mut edit: impl FnMut(&ProjectClasses) -> Result<Option<ProjectClasses>, ClassesWriteError>,
) -> Result<ProjectClasses, ClassesWriteError> {
    let mut after = None;
    rewrite(
        file,
        |what, e| ClassesWriteError::Io(format!("{PROJECT_CLASSES_FILE}: {what}: {e}")),
        || {
            ClassesWriteError::Io(format!(
                "{PROJECT_CLASSES_FILE} kept changing; nothing was written"
            ))
        },
        |text| {
            let (text, rules) = parse_for_write(text)?;
            let Some(new) = edit(&rules)? else {
                after = Some(rules);
                return Ok(None);
            };
            let mut out = text.to_owned();
            if new.tooling != rules.tooling {
                out = with_list(&out, "tooling", &new.tooling)?;
            }
            if new.work != rules.work {
                out = with_list(&out, "work", &new.work)?;
            }
            after = Some(new);
            Ok(Some(out))
        },
    )?;
    after.ok_or_else(|| ClassesWriteError::Io("nothing was read".into()))
}

/// Make project `key` `class` in the shared file (the UI's per-project flip; see the module
/// docs). The rules in force afterwards.
pub fn set_project_class(
    file: &Path,
    key: &str,
    class: Class,
) -> Result<ProjectClasses, ClassesWriteError> {
    if let Some(problem) = key_problem(key) {
        return Err(ClassesWriteError::BadKey(problem.to_owned()));
    }
    write(file, |rules| match class {
        Class::Work if rules.class_of(key) == Class::Work => Ok(None),
        Class::Work => {
            let mut new = rules.clone();
            new.work.push(key.to_owned());
            Ok(Some(new))
        }
        Class::Personal if rules.class_of(key) == Class::Personal => Ok(None),
        Class::Personal => {
            let mut new = rules.clone();
            new.work.retain(|e| e != key);
            new.tooling.retain(|e| e != key);
            if let Some(at) = entry_position(&new, key) {
                return Err(ClassesWriteError::Cannot(format!(
                    "{at} in {PROJECT_CLASSES_FILE} (a prefix) makes this project work; edit the \
                     file to make it personal"
                )));
            }
            if new.default == Class::Work {
                return Err(ClassesWriteError::Cannot(format!(
                    "{PROJECT_CLASSES_FILE}'s default is work and it has no personal list; edit \
                     the file to make this project personal"
                )));
            }
            Ok(Some(new))
        }
    })
}

/// Which entry of `rules` makes `key` work, by list and position (`work entry 3`).
fn entry_position(rules: &ProjectClasses, key: &str) -> Option<String> {
    let find = |list: &[String]| list.iter().position(|e| entry_matches(e, key));
    find(&rules.work)
        .map(|i| format!("work entry {}", i + 1))
        .or_else(|| find(&rules.tooling).map(|i| format!("tooling entry {}", i + 1)))
}

/// What `migrate_into` did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Migrated {
    /// Keys added to `work`.
    pub added: usize,
    /// Personal flips the file makes work (by an entry or its work default): left as the file
    /// says (it never loses an entry, and has no personal list).
    pub left: usize,
    /// `work_repos` entries a personal flip overrode (personal before, so not moved as work).
    pub overridden: usize,
    /// Keys that can't be an exact entry (`key_problem`), skipped.
    pub skipped: usize,
}

/// Add to the shared file's `work` list each key of `work` (the projects that were work) that
/// the file doesn't already make work (by an entry or its default), in the order given, after its
/// own entries. `personal` (the projects that were personal by a flip) never removes an entry:
/// one the file makes work is counted in `left`. Keys that can't be an exact entry are skipped
/// and counted. Running it again changes nothing. The rules in force afterwards.
pub fn migrate_into(
    file: &Path,
    work: &[String],
    personal: &[String],
) -> Result<(Migrated, ProjectClasses), ClassesWriteError> {
    let mut done = Migrated::default();
    let rules = write(file, |rules| {
        let mut new = rules.clone();
        let mut skipped = 0;
        for key in work {
            if key_problem(key).is_some() {
                skipped += 1;
            } else if new.class_of(key) != Class::Work {
                new.work.push(key.clone());
            }
        }
        done = Migrated {
            added: new.work.len() - rules.work.len(),
            left: personal
                .iter()
                .filter(|k| new.class_of(k) == Class::Work)
                .count(),
            overridden: 0,
            skipped,
        };
        Ok((new.work != rules.work).then_some(new))
    })?;
    Ok((done, rules))
}

/// `text` (a JSON object without problems) with its top-level `name` list replaced by `items`;
/// the rest of the text is kept byte for byte (see the module docs).
fn with_list(text: &str, name: &str, items: &[String]) -> Result<String, ClassesWriteError> {
    let bad = |e: &dyn fmt::Display| ClassesWriteError::Invalid(e.to_string());
    let Borrowed(keys) = serde_json::from_str::<Borrowed>(text).map_err(|e| bad(&e))?;
    let offset = |raw: &RawValue| raw.get().as_ptr() as usize - text.as_ptr() as usize;
    let quoted = |s: &String| serde_json::to_string(s).unwrap_or_default();
    if let Some((_, raw)) = keys.iter().find(|(k, _)| k == name) {
        let (start, old) = (offset(raw), raw.get());
        let new = if items.is_empty() {
            "[]".to_owned()
        } else if !old.contains('\n') {
            format!(
                "[{}]",
                items.iter().map(quoted).collect::<Vec<_>>().join(", ")
            )
        } else {
            let after_newline =
                |s: &str| -> String { s.chars().take_while(|c| *c == ' ' || *c == '\t').collect() };
            let first = &old[old.find('\n').map_or(0, |i| i + 1)..];
            let close = after_newline(&old[old.rfind('\n').map_or(0, |i| i + 1)..]);
            let mut inner = after_newline(first);
            if first.trim_start().starts_with(']') {
                inner = format!("{close}  ");
            }
            let lines: Vec<String> = items
                .iter()
                .map(|i| format!("{inner}{}", quoted(i)))
                .collect();
            format!("[\n{}\n{close}]", lines.join(",\n"))
        };
        return Ok(format!(
            "{}{new}{}",
            &text[..start],
            &text[start + old.len()..]
        ));
    }
    // Not there yet: added last, on its own line when the object spans lines.
    let list = format!(
        "{}: [{}]",
        serde_json::to_string(name).unwrap_or_default(),
        items.iter().map(quoted).collect::<Vec<_>>().join(", ")
    );
    let close = text.rfind('}').ok_or_else(|| bad(&"no closing brace"))?;
    let body_end = text[..close].trim_end().len();
    let empty = text[..body_end].ends_with('{');
    let sep = if empty { "" } else { "," };
    let insert = match keys.first() {
        Some((_, raw)) if text[..close].contains('\n') => {
            let at = offset(raw);
            let line = &text[text[..at].rfind('\n').map_or(0, |i| i + 1)..at];
            let indent: String = line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            format!("{sep}\n{indent}{list}")
        }
        None if text[..close].contains('\n') => format!("\n  {list}"),
        _ if empty => list,
        _ => format!("{sep} {list}"),
    };
    Ok(format!(
        "{}{insert}{}",
        &text[..body_end],
        &text[body_end..]
    ))
}

/// The shared file at `file`, checked: `None` when it is missing, its problems (or why it can't
/// be read) otherwise. Reads only (`switchyard doctor`).
pub fn read_project_classes(file: &Path) -> Result<Option<ProjectClasses>, Vec<String>> {
    match read_text(file)? {
        Some(text) => ProjectClasses::parse(&text).map(Some),
        None => Ok(None),
    }
}

/// What a read of the shared file gave: its rules (`None`: no file), or its problems as one
/// line.
pub type ClassesRead = Result<Option<ProjectClasses>, String>;

/// Reads the shared file when it changed (see the module docs).
#[derive(Debug)]
pub struct ClassesWatch {
    file: PathBuf,
    last_good: Option<PathBuf>,
    seen: Option<Stamp>,
    gone_once: bool,
    recheck: bool,
    saved: Option<String>,
}

impl ClassesWatch {
    /// Watch `file`; keep the last text that checked out at `last_good` (none when `None`).
    pub fn new(file: PathBuf, last_good: Option<PathBuf>) -> ClassesWatch {
        ClassesWatch {
            file,
            last_good,
            seen: None,
            gone_once: false,
            recheck: false,
            saved: None,
        }
    }

    pub fn file(&self) -> &Path {
        &self.file
    }

    /// The rules to start with: the file's (`None`: no file), else (it has problems) the last
    /// good copy's, else none; and the problems as one line.
    pub fn load(&mut self) -> (Option<ProjectClasses>, Option<String>) {
        match self.read() {
            Ok(rules) => (rules, None),
            Err(e) => {
                let copy = self.last_good.as_ref();
                let saved = copy.and_then(|c| std::fs::read_to_string(c).ok());
                (saved.and_then(|t| ProjectClasses::parse(&t).ok()), Some(e))
            }
        }
    }

    /// The file again if it changed since the last read (always at the first call). `None` when
    /// unchanged, or put off for one poll.
    pub fn poll(&mut self) -> Option<ClassesRead> {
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
        if read.is_err() && !recheck && now.is_some_and(young) {
            self.recheck = true;
            return None;
        }
        Some(read)
    }

    fn read(&mut self) -> ClassesRead {
        let before = stamp(&self.file);
        let text = read_text(&self.file);
        let steady = stamp(&self.file) == before;
        self.seen = steady.then_some(before);
        match text {
            Ok(Some(text)) => match ProjectClasses::parse(&text) {
                Ok(rules) => {
                    if steady {
                        self.save(Some(text));
                    }
                    Ok(Some(rules))
                }
                Err(p) => Err(p.join("; ")),
            },
            Ok(None) => {
                self.save(None);
                Ok(None)
            }
            Err(p) => Err(p.join("; ")),
        }
    }

    /// Keep `text` as the last good copy (`None`: no file, so none). Best effort.
    fn save(&mut self, text: Option<String>) {
        let Some(copy) = self.last_good.clone() else {
            return;
        };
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
            None => match std::fs::remove_file(&copy) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                r => r,
            },
        };
        if done.is_ok() {
            self.saved = text;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A temp dir, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir =
                std::env::temp_dir().join(format!("switchyard-pc-{}-{tag}", std::process::id()));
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

    const SAMPLE: &str = "{\n  \"_doc\": \"read by several tools\",\n  \"default\": \"personal\",\n  \"work\": [\n    \"lighthouse\",\n    \"harbour-*\",\n    \"toolbox\"\n  ],\n  \"tooling\": [\"toolbox\"],\n  \"x_other\": {\"kept\": true}\n}\n";

    #[test]
    fn listed_keys_and_prefixes_are_work_the_rest_takes_the_default() {
        let r = ProjectClasses::parse(SAMPLE).unwrap();
        assert_eq!(r.class_of("lighthouse"), Class::Work);
        assert_eq!(r.class_of("harbour-crane"), Class::Work);
        assert_eq!(r.class_of("harbour-"), Class::Work);
        assert_eq!(r.class_of("harbour"), Class::Personal);
        assert_eq!(
            r.class_of("lighthouse-keeper"),
            Class::Personal,
            "exact only"
        );
        assert_eq!(r.class_of("garden"), Class::Personal);
        assert!(r.is_tooling("toolbox") && !r.is_tooling("lighthouse"));
        assert_eq!(r.work_entry("harbour-crane"), Some("harbour-*"));
        assert_eq!(r.describe(), "3 work entries, 1 tooling, default personal");
        // A work default; tooling alone is work too; a missing default is personal.
        let r = ProjectClasses::parse(r#"{"default": "work", "tooling": ["kit"]}"#).unwrap();
        assert_eq!(r.class_of("anything"), Class::Work);
        let r = ProjectClasses::parse(r#"{"tooling": ["kit"]}"#).unwrap();
        assert_eq!(r.class_of("kit"), Class::Work);
        assert_eq!(r.class_of("garden"), Class::Personal);
        assert_eq!(
            ProjectClasses::parse("{}").unwrap(),
            ProjectClasses::default()
        );
    }

    #[test]
    fn problems_are_named_and_unknown_keys_are_not_one() {
        let p = ProjectClasses::parse(
            r#"{"default": "wrk", "work": ["a/b", "", "c", 7, "c"], "tooling": "kit",
                "_doc": 1, "other": [], "work": [], "_doc": 2, "other": 3}"#,
        )
        .unwrap_err();
        // By key and position: never an entry's text (it is the owner's).
        assert_eq!(
            p,
            [
                "`default` must be \"work\" or \"personal\"",
                "`work` entry 1 has a slash; list project keys (the folder under projects_root) \
                 or a prefix and *, not paths",
                "`work` entry 2 is empty",
                "`work` entry 4 is not a string",
                "`work` entry 5 repeats entry 3",
                "`tooling` must be a list of project keys",
                "`work` is set more than once",
            ]
        );
        for problem in &p {
            assert!(
                !problem.contains("wrk") && !problem.contains("kit") && !problem.contains("a/b")
            );
        }
        assert!(
            ProjectClasses::parse("{\"work\": [").unwrap_err()[0].starts_with("not valid JSON")
        );
        assert_eq!(
            ProjectClasses::parse(r#""garden""#).unwrap_err(),
            ["not a JSON object"]
        );
        // Keys Switchyard doesn't read may be set twice.
        assert!(ProjectClasses::parse(r#"{"_doc": "a", "_doc": "b", "work": ["c"]}"#).is_ok());
    }

    #[test]
    fn the_file_is_in_dot_config_and_linux_honours_xdg_config_home() {
        let mut p = Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: Some("/x/conf".into()),
            xdg_data_home: None,
        };
        assert_eq!(
            project_classes_file_for(&p, false),
            Path::new("/home/u/.config/project-classes.json")
        );
        assert_eq!(
            project_classes_file_for(&p, true),
            Path::new("/x/conf/project-classes.json")
        );
        p.xdg_config_home = None;
        assert_eq!(
            project_classes_file_for(&p, true),
            Path::new("/home/u/.config/project-classes.json")
        );
    }

    #[test]
    fn a_flip_changes_only_its_list_and_keeps_the_rest_of_the_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = Dir::new("flip");
        let file = dir.0.join(PROJECT_CLASSES_FILE);
        std::fs::write(&file, SAMPLE).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600)).unwrap();
        let r = set_project_class(&file, "garden", Class::Work).unwrap();
        assert_eq!(r.class_of("garden"), Class::Work);
        let want = SAMPLE.replace(
            "    \"toolbox\"\n  ]",
            "    \"toolbox\",\n    \"garden\"\n  ]",
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), want);
        let mode = std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        // Personal: the exact entry leaves work and tooling.
        set_project_class(&file, "toolbox", Class::Personal).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(
            text,
            SAMPLE
                .replace(",\n    \"toolbox\"\n  ]", ",\n    \"garden\"\n  ]")
                .replace("[\"toolbox\"]", "[]")
        );
        // Already so: nothing is written.
        let before = std::fs::metadata(&file).unwrap().modified().unwrap();
        set_project_class(&file, "lighthouse", Class::Work).unwrap();
        set_project_class(&file, "pond", Class::Personal).unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            before
        );
        // A prefix entry or a work default can't be undone from here: refused, nothing written.
        let e = set_project_class(&file, "harbour-crane", Class::Personal).unwrap_err();
        assert!(
            matches!(&e, ClassesWriteError::Cannot(m) if m.starts_with("work entry 2 ")
                && !m.contains("harbour")),
            "{e}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // A key that can't be an exact entry: refused before the file is read.
        for key in ["", " ", "a/b", "*", "harbour-*"] {
            let e = set_project_class(&file, key, Class::Work).unwrap_err();
            assert!(matches!(e, ClassesWriteError::BadKey(_)), "{key:?}: {e}");
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // A work default: a work flip has nothing to add, a personal one can't be said.
        std::fs::write(&file, r#"{"default": "work"}"#).unwrap();
        set_project_class(&file, "garden", Class::Work).unwrap();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"default": "work"}"#
        );
        let e = set_project_class(&file, "garden", Class::Personal).unwrap_err();
        assert!(matches!(e, ClassesWriteError::Cannot(_)), "{e}");
        // A file with problems is left alone.
        std::fs::write(&file, r#"{"work": "garden"}"#).unwrap();
        let e = set_project_class(&file, "garden", Class::Work).unwrap_err();
        assert!(matches!(e, ClassesWriteError::Invalid(_)), "{e}");
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"work": "garden"}"#
        );
        // No file: nothing is made.
        std::fs::remove_file(&file).unwrap();
        let e = set_project_class(&file, "garden", Class::Work).unwrap_err();
        assert!(matches!(e, ClassesWriteError::Io(_)), "{e}");
        assert!(!file.exists());
        let leftovers = std::fs::read_dir(&dir.0).unwrap().count();
        assert_eq!(leftovers, 0, "no temp files left");
    }

    #[test]
    fn a_missing_or_one_line_list_is_written_in_the_files_layout() {
        let cases = [
            (
                r#"{"default": "personal"}"#,
                r#"{"default": "personal", "work": ["garden"]}"#,
            ),
            ("{}", r#"{"work": ["garden"]}"#),
            ("{\n}\n", "{\n  \"work\": [\"garden\"]\n}\n"),
            (
                "{\n\t\"_doc\": \"x\"\n}",
                "{\n\t\"_doc\": \"x\",\n\t\"work\": [\"garden\"]\n}",
            ),
            (
                r#"{"work": ["pond"], "_doc": "x"}"#,
                r#"{"work": ["pond", "garden"], "_doc": "x"}"#,
            ),
            (
                "{\n    \"work\": [\n    ]\n}",
                "{\n    \"work\": [\n      \"garden\"\n    ]\n}",
            ),
        ];
        for (text, want) in cases {
            assert_eq!(
                with_list(
                    text,
                    "work",
                    &["pond".into(), "garden".into()][usize::from(!text.contains("pond"))..]
                )
                .unwrap(),
                want,
                "{text}"
            );
        }
    }

    #[test]
    fn a_flip_writes_through_a_symlink() {
        let dir = Dir::new("link");
        let real = dir.0.join("dotfiles.json");
        let file = dir.0.join(PROJECT_CLASSES_FILE);
        std::fs::write(&real, r#"{"work": []}"#).unwrap();
        std::os::unix::fs::symlink(&real, &file).unwrap();
        set_project_class(&file, "garden", Class::Work).unwrap();
        assert!(
            std::fs::symlink_metadata(&file)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            std::fs::read_to_string(&real).unwrap(),
            r#"{"work": ["garden"]}"#
        );
    }

    #[test]
    fn migration_adds_what_is_missing_once_and_drops_nothing() {
        let dir = Dir::new("migrate");
        let file = dir.0.join(PROJECT_CLASSES_FILE);
        std::fs::write(&file, SAMPLE).unwrap();
        let work = [
            "lighthouse".to_owned(),
            "harbour-crane".into(),
            "garden".into(),
            "pond".into(),
            "garden".into(),
        ];
        let personal = ["toolbox".to_owned(), "meadow".into()];
        let (done, rules) = migrate_into(&file, &work, &personal).unwrap();
        let want = Migrated {
            added: 2,
            left: 1,
            ..Migrated::default()
        };
        assert_eq!(done, want);
        assert!(rules.is_work("garden") && rules.is_work("pond"));
        let text = std::fs::read_to_string(&file).unwrap();
        let r = ProjectClasses::parse(&text).unwrap();
        assert_eq!(
            r.work,
            ["lighthouse", "harbour-*", "toolbox", "garden", "pond"]
        );
        assert_eq!(
            r.tooling,
            ["toolbox"],
            "a personal flip never drops an entry"
        );
        assert!(
            text.contains("\"_doc\": \"read by several tools\"")
                && text.contains("\"x_other\": {\"kept\": true}")
        );
        // Again: nothing to add, nothing written.
        assert_eq!(
            migrate_into(&file, &work, &personal).unwrap().0,
            Migrated { added: 0, ..want }
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // Keys that can't be entries are skipped; a work default adds nothing and leaves every
        // personal flip as it says.
        let bad = ["a/b".to_owned(), "*".into(), String::new()];
        assert_eq!(migrate_into(&file, &bad, &[]).unwrap().0.skipped, 3);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        std::fs::write(&file, r#"{"default": "work"}"#).unwrap();
        let (done, _) = migrate_into(&file, &work, &personal).unwrap();
        assert_eq!((done.added, done.left), (0, 2));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"default": "work"}"#
        );
    }

    #[test]
    fn the_watch_reloads_keeps_the_last_good_copy_and_counts_a_gone_file_late() {
        let dir = Dir::new("watch");
        let file = dir.0.join(PROJECT_CLASSES_FILE);
        let copy = dir.0.join("data").join(CLASSES_LAST_GOOD_FILE);
        std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
        let mut w = ClassesWatch::new(file.clone(), Some(copy.clone()));
        // No file: no rules, no problem.
        assert_eq!(w.load(), (None, None));
        assert_eq!(w.poll(), None, "unchanged");
        std::fs::write(&file, r#"{"work": ["garden"]}"#).unwrap();
        let got = w.poll().unwrap().unwrap().unwrap();
        assert_eq!(got.work, ["garden"]);
        assert_eq!(
            std::fs::read_to_string(&copy).unwrap(),
            r#"{"work": ["garden"]}"#
        );
        // Problems: reported (after one more read, the file being young), the copy kept.
        std::fs::write(&file, r#"{"work": "garden"}"#).unwrap();
        assert_eq!(w.poll(), None, "young: read once more first");
        let e = w.poll().unwrap().unwrap_err();
        assert_eq!(e, "`work` must be a list of project keys");
        // A cold start over it: the copy's rules and the problem.
        let mut cold = ClassesWatch::new(file.clone(), Some(copy.clone()));
        let (rules, e) = cold.load();
        assert_eq!(rules.unwrap().work, ["garden"]);
        assert!(e.is_some());
        // Gone: counts at the second poll; the copy goes with it.
        std::fs::write(&file, r#"{"work": ["pond"]}"#).unwrap();
        assert_eq!(w.poll().unwrap().unwrap().unwrap().work, ["pond"]);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(w.poll(), None);
        assert_eq!(w.poll(), Some(Ok(None)));
        assert!(!copy.exists());
    }
}
