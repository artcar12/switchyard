//! A plugin's effective read (and write) roots (plugin design §5 Package, §7 `archive`): its
//! fixed `read` entries plus the expanded value of every path setting marked `grants_read`
//! (each entry of a `paths` setting), narrowed to the listed subpaths where the grant is a list.
//!
//! Paths are written with `~`, `${VAR}` and `${VAR:-fallback}`; a value may be a glob (`*` and
//! `?` within a path component), each match counting as a root, so a folder that appears while
//! the app runs is readable at once. Every check canonicalizes both sides on each call, so a
//! symlink inside a root that points outside is refused, and so is a root that is itself a
//! symlink to somewhere its subpath grant doesn't cover.

use std::path::{Component, Path, PathBuf};

use serde_json::{Map, Value};

use super::manifest::{Grant, PluginManifest, SettingType};

/// Where the host looks up `~` and `${VAR}`.
pub trait Env {
    fn home(&self) -> Option<PathBuf>;
    fn var(&self, name: &str) -> Option<String>;
}

/// The process environment.
pub struct ProcessEnv;

impl Env for ProcessEnv {
    fn home(&self) -> Option<PathBuf> {
        std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
    }
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// `text` with `${VAR}`, `${VAR:-fallback}` (fallback also when set but empty) and a leading `~`
/// expanded; `None` when a variable without fallback is unset, `~` has no home, a `${` isn't
/// closed, or the result isn't absolute.
pub fn expand(text: &str, env: &dyn Env) -> Option<PathBuf> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find("${") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let end = after.find('}')?;
        let inner = &after[..end];
        let (name, fallback) = match inner.split_once(":-") {
            Some((n, f)) => (n, Some(f)),
            None => (inner, None),
        };
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return None;
        }
        match (env.var(name).filter(|v| !v.is_empty()), fallback) {
            (Some(v), _) => out.push_str(&v),
            (None, Some(f)) => out.push_str(f),
            (None, None) => return None,
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    let path = if out == "~" {
        env.home()?
    } else if let Some(r) = out.strip_prefix("~/") {
        env.home()?.join(r)
    } else {
        PathBuf::from(out)
    };
    path.is_absolute().then_some(path)
}

/// One granted root: a path (maybe a glob) and, when narrowed, the subpaths under it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootSpec {
    pub path: PathBuf,
    pub subs: Option<Vec<String>>,
}

/// A plugin's roots of one kind (read or write).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Roots {
    pub specs: Vec<RootSpec>,
}

/// Why a path was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Outside every root (symlinks followed).
    Outside,
    /// Not there (and its place is inside a root).
    NotFound,
}

/// The value of setting `name` for a plugin: the user's (`plugins.<id>.settings`) when set, else
/// the manifest's default for this OS.
pub fn setting_value<'a>(
    m: &'a PluginManifest,
    user: &'a Map<String, Value>,
    name: &str,
) -> Option<&'a Value> {
    user.get(name)
        .filter(|v| !(v.is_null() || v.as_str().is_some_and(str::is_empty)))
        .or_else(|| m.setting(name)?.default.as_ref()?.here())
}

/// The paths a setting's value names, as written: one for `path`, each entry for `paths`.
fn value_paths(kind: SettingType, v: &Value) -> Vec<&str> {
    match kind {
        SettingType::Path => v.as_str().into_iter().collect(),
        SettingType::Paths => v
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect(),
    }
}

fn roots_of(m: &PluginManifest, user: &Map<String, Value>, env: &dyn Env, write: bool) -> Roots {
    let mut specs = Vec::new();
    for p in if write { &m.write } else { &m.read } {
        if let Some(path) = expand(p, env) {
            specs.push(RootSpec { path, subs: None });
        }
    }
    for s in &m.settings {
        let grant = if write {
            &s.grants_write
        } else {
            &s.grants_read
        };
        if !grant.any() {
            continue;
        }
        let Some(v) = setting_value(m, user, &s.name) else {
            continue;
        };
        for p in value_paths(s.kind, v) {
            let Some(path) = expand(p, env) else { continue };
            let subs = match grant {
                Grant::All(_) => None,
                Grant::Sub(v) => Some(v.clone()),
            };
            specs.push(RootSpec { path, subs });
        }
    }
    Roots { specs }
}

/// The plugin's effective read roots under the user's settings.
pub fn read_roots(m: &PluginManifest, user: &Map<String, Value>, env: &dyn Env) -> Roots {
    roots_of(m, user, env, false)
}

/// The plugin's effective write roots under the user's settings.
pub fn write_roots(m: &PluginManifest, user: &Map<String, Value>, env: &dyn Env) -> Roots {
    roots_of(m, user, env, true)
}

/// Whether a path component is a glob.
fn is_glob(c: &str) -> bool {
    c.contains('*') || c.contains('?')
}

/// `*` (any run) and `?` (one character) against `name`.
pub fn glob_match(pat: &str, name: &str) -> bool {
    let (p, n): (Vec<char>, Vec<char>) = (pat.chars().collect(), name.chars().collect());
    let (mut pi, mut ni, mut star, mut mark) = (0, 0, None, 0);
    while ni < n.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ni;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

/// The most entries a glob looks at in one directory, and the most it reads in all and matches
/// in one expansion (so `/*/*/*` can't walk the disk on every host call).
const GLOB_MAX: usize = 4096;
const GLOB_TOTAL_MAX: usize = 16384;
const GLOB_MATCH_MAX: usize = 1024;

/// The paths a root names now: itself, or each match of its glob components (a hidden name
/// matches only a pattern starting with `.`).
pub fn expand_glob(path: &Path) -> Vec<PathBuf> {
    let mut found = vec![PathBuf::new()];
    for c in path.components() {
        let part = c.as_os_str().to_string_lossy();
        if !matches!(c, Component::Normal(_)) || !is_glob(&part) {
            for f in &mut found {
                f.push(c.as_os_str());
            }
            continue;
        }
        let mut next = Vec::new();
        let mut read = 0;
        for f in &found {
            if read >= GLOB_TOTAL_MAX || next.len() >= GLOB_MATCH_MAX {
                break;
            }
            let Ok(rd) = std::fs::read_dir(f) else {
                continue;
            };
            for e in rd.flatten().take(GLOB_MAX) {
                read += 1;
                if read > GLOB_TOTAL_MAX || next.len() >= GLOB_MATCH_MAX {
                    break;
                }
                let name = e.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') && !part.starts_with('.') {
                    continue;
                }
                if glob_match(&part, &name) {
                    next.push(f.join(&name));
                }
            }
        }
        next.sort();
        found = next;
    }
    found
}

/// `path` with `.` and `..` resolved lexically (no file system access).
fn lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// `path` (absolute, no `..`) when it is already canonical (up to case and Unicode form) and under one of `granted`: it starts
/// with a granted root and one `fstatat` that refuses a symlink anywhere in the path finds it
/// (macOS 11+, `AT_SYMLINK_NOFOLLOW_ANY`). That's one lookup where `canonicalize` takes one per
/// component, for a reader that stats every session's file each pass (SY-44.10). `None` sends
/// the caller to `canonicalize`: a symlink on the way, a missing file, another OS.
#[cfg(target_os = "macos")]
fn canonical_under(path: &Path, granted: &[PathBuf]) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    /// `<sys/fcntl.h>`; not in the `libc` crate.
    const AT_SYMLINK_NOFOLLOW_ANY: libc::c_int = 0x0800;
    // `components` drops `.` and repeated separators, so this is the path as it resolves (a
    // trailing `/` is dropped too, but the lookup below is given `path` as written).
    let clean: PathBuf = path.components().collect();
    if !granted.iter().any(|g| clean.starts_with(g)) {
        return None;
    }
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    let mut st = std::mem::MaybeUninit::<libc::stat>::uninit();
    // SAFETY: `c` is a NUL-terminated path and `st` has room for a `stat`.
    let ok = unsafe {
        libc::fstatat(
            libc::AT_FDCWD,
            c.as_ptr(),
            st.as_mut_ptr(),
            AT_SYMLINK_NOFOLLOW_ANY,
        )
    } == 0;
    // A link as the last component isn't refused, it's stat'ed itself: `canonicalize` follows it.
    // SAFETY: read only when the call returned 0, so it filled `st`.
    let link = ok && unsafe { st.assume_init() }.st_mode & libc::S_IFMT == libc::S_IFLNK;
    (ok && !link).then_some(clean)
}

#[cfg(not(target_os = "macos"))]
fn canonical_under(_: &Path, _: &[PathBuf]) -> Option<PathBuf> {
    None
}

impl RootSpec {
    /// The folders this spec grants under one match of its path: the match itself, or each
    /// subpath under it, a subpath's own glob components expanded (`Claude*/claude-code-sessions`
    /// under a data root).
    fn bases(&self, root: PathBuf) -> Vec<PathBuf> {
        match &self.subs {
            None => vec![root],
            Some(subs) => subs
                .iter()
                .flat_map(|s| expand_glob(&root.join(s)))
                .collect(),
        }
    }
}

impl Roots {
    /// The canonical directories these roots grant now (glob matches, subpaths applied; ones
    /// that don't exist are left out).
    pub fn granted(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for spec in &self.specs {
            for root in expand_glob(&spec.path) {
                let bases = spec.bases(root);
                for b in bases {
                    if let Ok(c) = std::fs::canonicalize(&b)
                        && !out.contains(&c)
                    {
                        out.push(c);
                    }
                }
            }
        }
        out
    }

    /// What to watch for changes to these roots (SY-44.11): each glob match and subpath as
    /// written, ones not there yet included (the engine looks for them every 2 s), not
    /// canonicalized (the watch resolves them).
    pub fn candidates(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        for spec in &self.specs {
            for root in expand_glob(&spec.path) {
                let bases = spec.bases(root);
                for b in bases {
                    if !out.contains(&b) {
                        out.push(b);
                    }
                }
            }
        }
        out
    }

    /// The canonical form of `path` when it is inside one of the roots (symlinks followed on
    /// both sides), for a service to use instead of `path`. On a file system that ignores case
    /// or Unicode form, a path with no symlinks may come back spelled as given below its root
    /// (`canonical_under`): it names the same file, but it isn't a key to compare by.
    pub fn check(&self, path: &Path) -> Result<PathBuf, Refusal> {
        self.check_in(path, &self.granted())
    }

    /// `check` against `granted` (from `granted`), for a caller checking many paths at once.
    pub fn check_in(&self, path: &Path, granted: &[PathBuf]) -> Result<PathBuf, Refusal> {
        // `..` is resolved before symlinks when a path is missing, which would let a probe
        // through a link tell what exists outside the roots: refused outright.
        if !path.is_absolute()
            || path
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return Err(Refusal::Outside);
        }
        if let Some(real) = canonical_under(path, granted) {
            return Ok(real);
        }
        match std::fs::canonicalize(path) {
            Ok(real) => {
                if granted.iter().any(|g| real.starts_with(g)) {
                    Ok(real)
                } else {
                    Err(Refusal::Outside)
                }
            }
            Err(_) => {
                // Missing: say so only when its place is inside a root (its parent resolves
                // there), so a probe can't learn what exists outside.
                let lex = lexical(path);
                let inside = lex
                    .parent()
                    .and_then(|p| std::fs::canonicalize(p).ok())
                    .is_some_and(|p| granted.iter().any(|g| p.starts_with(g)));
                Err(if inside {
                    Refusal::NotFound
                } else {
                    Refusal::Outside
                })
            }
        }
    }

    /// Whether any root covers `path` (canonical), without touching the file system for it.
    pub fn covers(&self, real: &Path) -> bool {
        self.granted().iter().any(|g| real.starts_with(g))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Fake(PathBuf, HashMap<&'static str, &'static str>);
    impl Env for Fake {
        fn home(&self) -> Option<PathBuf> {
            Some(self.0.clone())
        }
        fn var(&self, name: &str) -> Option<String> {
            self.1.get(name).map(|v| (*v).to_owned())
        }
    }

    #[test]
    fn expansion_covers_tilde_vars_and_fallbacks() {
        let env = Fake(
            "/home/u".into(),
            HashMap::from([("XDG_DATA_HOME", "/data"), ("EMPTY", "")]),
        );
        let e = |t| expand(t, &env);
        assert_eq!(e("~/x"), Some("/home/u/x".into()));
        assert_eq!(e("~"), Some("/home/u".into()));
        assert_eq!(
            e("${XDG_DATA_HOME:-~/.local/share}/a"),
            Some("/data/a".into())
        );
        assert_eq!(
            e("${NOPE:-~/.local/share}/a"),
            Some("/home/u/.local/share/a".into())
        );
        assert_eq!(e("${EMPTY:-/fb}"), Some("/fb".into()));
        assert_eq!(e("${NOPE}/a"), None);
        assert_eq!(e("${UNCLOSED"), None);
        assert_eq!(e("relative"), None);
        assert_eq!(e("${A-B}"), None);
    }

    #[test]
    fn globs_match_like_a_shell() {
        assert!(glob_match("Claude*", "Claude"));
        assert!(glob_match("Claude*", "Claude-personal"));
        assert!(!glob_match("Claude*", "claude"));
        assert!(glob_match("a?c", "abc"));
        assert!(!glob_match("a?c", "ac"));
        assert!(glob_match("*.json", "x.json"));
    }

    pub(crate) struct Tmp(pub PathBuf);
    impl Tmp {
        pub(crate) fn new(tag: &str) -> Tmp {
            let base = std::env::temp_dir().join(format!("sy-roots-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(&base).unwrap();
            Tmp(std::fs::canonicalize(base).unwrap())
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn checks_refuse_outside_paths_and_symlink_escapes() {
        let t = Tmp::new("check");
        let root = t.0.join("data");
        std::fs::create_dir_all(root.join("sessions")).unwrap();
        std::fs::create_dir_all(root.join("cookies")).unwrap();
        std::fs::write(root.join("sessions/a.json"), "{}").unwrap();
        std::fs::write(root.join("cookies/c"), "secret").unwrap();
        std::fs::write(t.0.join("outside.txt"), "x").unwrap();
        std::os::unix::fs::symlink(t.0.join("outside.txt"), root.join("sessions/escape")).unwrap();
        std::os::unix::fs::symlink(root.join("cookies"), root.join("sessions/up")).unwrap();
        let roots = Roots {
            specs: vec![RootSpec {
                path: root.clone(),
                subs: Some(vec!["sessions".into()]),
            }],
        };
        assert!(roots.check(&root.join("sessions/a.json")).is_ok());
        assert_eq!(roots.check(&root.join("cookies/c")), Err(Refusal::Outside));
        assert_eq!(
            roots.check(&root.join("sessions/escape")),
            Err(Refusal::Outside)
        );
        assert_eq!(
            roots.check(&root.join("sessions/up/c")),
            Err(Refusal::Outside)
        );
        assert_eq!(
            roots.check(&root.join("sessions/../cookies/c")),
            Err(Refusal::Outside)
        );
        assert_eq!(roots.check(&t.0.join("outside.txt")), Err(Refusal::Outside));
        assert_eq!(
            roots.check(Path::new("sessions/a.json")),
            Err(Refusal::Outside)
        );
        assert_eq!(
            roots.check(&root.join("sessions/missing")),
            Err(Refusal::NotFound)
        );
        assert_eq!(roots.check(&t.0.join("missing")), Err(Refusal::Outside));
        // Through a link and back up: refused whether or not the file exists, so a probe
        // can't tell what is outside.
        std::fs::write(root.join("x"), "synthetic").unwrap();
        for p in ["sessions/up/../x", "sessions/up/../nothing"] {
            assert_eq!(roots.check(&root.join(p)), Err(Refusal::Outside), "{p}");
        }
    }

    #[test]
    fn a_canonical_path_takes_one_lookup_and_a_link_still_canonicalizes() {
        let t = Tmp::new("fast");
        // Canonical from the start (the temp dir is under a symlink on macOS), so the one-lookup
        // path is the one taken.
        let root = std::fs::canonicalize(&t.0).unwrap().join("data");
        std::fs::create_dir_all(root.join("sessions/deep")).unwrap();
        std::fs::create_dir_all(root.join("cookies")).unwrap();
        std::fs::write(root.join("sessions/deep/a.jsonl"), "{}").unwrap();
        std::fs::write(root.join("cookies/c"), "secret").unwrap();
        std::os::unix::fs::symlink(root.join("cookies/c"), root.join("sessions/escape")).unwrap();
        std::os::unix::fs::symlink(root.join("cookies"), root.join("sessions/up")).unwrap();
        std::os::unix::fs::symlink(root.join("sessions/deep"), root.join("sessions/side")).unwrap();
        let roots = Roots {
            specs: vec![RootSpec {
                path: root.clone(),
                subs: Some(vec!["sessions".into()]),
            }],
        };
        let granted = roots.granted();
        let a = root.join("sessions/deep/a.jsonl");
        assert_eq!(roots.check(&a), Ok(a.clone()));
        let spelled = PathBuf::from(format!("{}//sessions/./deep/a.jsonl", root.display()));
        assert_eq!(roots.check(&spelled), Ok(a.clone()));
        if cfg!(target_os = "macos") {
            assert_eq!(canonical_under(&a, &granted), Some(a.clone()));
        }
        for p in [
            "sessions/escape",
            "sessions/up/c",
            "sessions/side/a.jsonl",
            "sessions/x",
        ] {
            assert_eq!(canonical_under(&root.join(p), &granted), None, "{p}");
        }
        assert_eq!(canonical_under(&root.join("cookies/c"), &granted), None);
        assert_eq!(roots.check(&root.join("cookies/c")), Err(Refusal::Outside));
        assert_eq!(
            roots.check(&root.join("sessions/escape")),
            Err(Refusal::Outside)
        );
        assert_eq!(
            roots.check(&root.join("sessions/up/c")),
            Err(Refusal::Outside)
        );
        // A link that stays inside resolves the long way, to its target.
        assert_eq!(roots.check(&root.join("sessions/side/a.jsonl")), Ok(a));
        assert_eq!(
            roots.check(&root.join("sessions/x")),
            Err(Refusal::NotFound)
        );
        assert_eq!(
            roots.check(&root.join("sessions/gone/x")),
            Err(Refusal::Outside)
        );
    }

    #[test]
    fn a_subpath_grant_may_glob_its_own_components() {
        let t = Tmp::new("glob-sub");
        for d in [
            "Claude/claude-code-sessions",
            "Claude-2/claude-code-sessions",
            "Claude-2/x",
        ] {
            std::fs::create_dir_all(t.0.join(d)).unwrap();
            std::fs::write(t.0.join(d).join("r.json"), "").unwrap();
        }
        let roots = Roots {
            specs: vec![RootSpec {
                path: t.0.clone(),
                subs: Some(vec!["Claude*/claude-code-sessions".into()]),
            }],
        };
        assert!(
            roots
                .check(&t.0.join("Claude/claude-code-sessions/r.json"))
                .is_ok()
        );
        assert!(
            roots
                .check(&t.0.join("Claude-2/claude-code-sessions/r.json"))
                .is_ok()
        );
        assert_eq!(
            roots.check(&t.0.join("Claude-2/x/r.json")),
            Err(Refusal::Outside)
        );
        assert_eq!(roots.granted().len(), 2);
        assert_eq!(
            roots.candidates(),
            vec![
                t.0.join("Claude/claude-code-sessions"),
                t.0.join("Claude-2/claude-code-sessions")
            ]
        );
    }

    #[test]
    fn a_glob_root_matches_folders_that_appear_later() {
        let t = Tmp::new("glob");
        std::fs::create_dir_all(t.0.join("Claude")).unwrap();
        let roots = Roots {
            specs: vec![RootSpec {
                path: t.0.join("Claude*"),
                subs: None,
            }],
        };
        std::fs::write(t.0.join("Claude/a"), "").unwrap();
        assert!(roots.check(&t.0.join("Claude/a")).is_ok());
        std::fs::create_dir_all(t.0.join("Claude-2")).unwrap();
        std::fs::write(t.0.join("Claude-2/b"), "").unwrap();
        assert!(roots.check(&t.0.join("Claude-2/b")).is_ok());
        std::fs::create_dir_all(t.0.join("Other")).unwrap();
        std::fs::write(t.0.join("Other/c"), "").unwrap();
        assert_eq!(roots.check(&t.0.join("Other/c")), Err(Refusal::Outside));
    }

    #[test]
    fn effective_roots_come_from_read_and_granting_settings() {
        let mut v = super::super::manifest::tests::sample();
        v["read"] = serde_json::json!(["~/fixed"]);
        v["settings"]["other"] = serde_json::json!({"type": "paths", "default": ["/nope"]});
        v["settings"]["narrow"] =
            serde_json::json!({"type": "paths", "grants_read": ["a", "b"], "default": ["/n1"]});
        let m = PluginManifest::parse(&v.to_string(), false).unwrap();
        let env = Fake("/home/u".into(), HashMap::new());
        let user = serde_json::json!({"data_dir": "/custom", "narrow": ["/n2", "/n3"]});
        let r = read_roots(&m, user.as_object().unwrap(), &env);
        let paths: Vec<(PathBuf, Option<Vec<String>>)> =
            r.specs.into_iter().map(|s| (s.path, s.subs)).collect();
        let ab = Some(vec!["a".to_owned(), "b".to_owned()]);
        assert_eq!(
            paths,
            vec![
                ("/home/u/fixed".into(), None),
                ("/custom".into(), None),
                ("/n2".into(), ab.clone()),
                ("/n3".into(), ab),
            ]
        );
        // Unset: the default for this OS.
        let r = read_roots(&m, &Map::new(), &env);
        let want: PathBuf = if cfg!(target_os = "linux") {
            "/home/u/.local/share/example-agent".into()
        } else {
            "/home/u/Library/Application Support/ExampleAgent".into()
        };
        assert!(r.specs.iter().any(|s| s.path == want));
    }
}
