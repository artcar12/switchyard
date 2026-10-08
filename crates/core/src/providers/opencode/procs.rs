//! opencode processes and the sessions they own (R1 opencode.md §4 steps 1–2, §8). No
//! authoritative link exists: a process names its session with `-s <id>`, or owns the latest
//! session of its directory updated since it started. Paths are compared after `realpath` on both
//! sides.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use super::store::Head;
use crate::constants::SAME_START_TOLERANCE_S;

const TOLERANCE_MS: i64 = SAME_START_TOLERANCE_S as i64 * 1000;

/// `opencode` subcommands that are not sessions (R1 §4 item 1, plus the account, install and
/// shell-completion commands, which never start a session).
pub const NON_SESSION_SUBCOMMANDS: &[&str] = &[
    "serve",
    "web",
    "attach",
    "acp",
    "mcp",
    "models",
    "session",
    "export",
    "stats",
    "db",
    "debug",
    "auth",
    "upgrade",
    "uninstall",
    "import",
    "completion",
    "agent",
];

/// Options that take a value (`--opt value` and `--opt=value` alike), across the TUI and `run`.
const VALUE_OPTIONS: &[&str] = &[
    "-s",
    "--session",
    "-m",
    "--model",
    "--agent",
    "--port",
    "--hostname",
    "--prompt",
    "--log-level",
    "--dir",
    "-f",
    "--file",
    "--format",
    "--title",
    "--attach",
    "--variant",
    "--mdns-domain",
    "--cors",
];

/// What an opencode session process's argv says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Argv {
    /// `-s/--session <id>`.
    pub(crate) session: Option<String>,
    /// `-c/--continue`.
    pub(crate) cont: bool,
    /// `opencode run …`.
    pub(crate) run: bool,
    /// The TUI's positional `[project]`, or `run --dir <dir>`, as typed.
    pub(crate) dir: Option<String>,
}

/// The argv of an opencode session process (the TUI, `opencode [project]`, `-s`, `-c`, or
/// `opencode run …`), else `None`: another program, a non-session subcommand, or the delegation
/// wrapper's `opencode-mcp-server` (whose argv[0] is a Python or uv launcher anyway).
pub(crate) fn parse(args: &[String]) -> Option<Argv> {
    let argv0 = Path::new(args.first()?).file_name()?.to_str()?;
    if !matches!(argv0, "opencode" | "opencode.exe") {
        return None;
    }
    if args.iter().any(|a| a.contains("opencode-mcp-server")) {
        return None;
    }
    let mut out = Argv::default();
    let mut positional = false;
    let mut first = true;
    let mut i = 1;
    while i < args.len() {
        let a = args[i].as_str();
        i += 1;
        let opt = !positional && a.starts_with('-') && a.len() > 1;
        if opt {
            if a == "--" {
                positional = true;
                continue;
            }
            let (name, inline) = match a.split_once('=') {
                Some((n, v)) if n.starts_with("--") => (n, Some(v.to_owned())),
                _ => (a, None),
            };
            let value = if VALUE_OPTIONS.contains(&name) {
                match inline {
                    Some(v) => Some(v),
                    None => {
                        i += 1;
                        args.get(i - 1).cloned()
                    }
                }
            } else {
                None
            };
            match name {
                "-s" | "--session" => out.session = value.filter(|v| !v.is_empty()),
                "-c" | "--continue" => out.cont = true,
                "--dir" if out.run => out.dir = value,
                _ => {}
            }
            continue;
        }
        if first {
            first = false;
            if NON_SESSION_SUBCOMMANDS.contains(&a) {
                return None;
            }
            if a == "run" {
                out.run = true;
            } else {
                out.dir = Some(a.to_owned());
            }
        }
        // Later positionals: `run`'s message words.
    }
    Some(out)
}

/// `realpath`, cached per raw path (most session directories never change; a missing one reads
/// as itself). The cache is dropped whenever the index changes.
#[derive(Debug, Clone, Default)]
pub(crate) struct Canon(HashMap<String, PathBuf>);

impl Canon {
    pub(crate) fn get(&mut self, raw: &str) -> &Path {
        self.0
            .entry(raw.to_owned())
            .or_insert_with(|| std::fs::canonicalize(raw).unwrap_or_else(|_| PathBuf::from(raw)))
    }

    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }
}

/// `realpath` of a path not worth caching (a process's cwd).
pub(crate) fn real(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Whether `dir` (canonical) is the summary runs' private dir or inside it.
pub(crate) fn private(dir: &Path, summary: &Path) -> bool {
    dir.starts_with(summary)
}

/// A live opencode session process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Proc {
    pub(crate) pid: u32,
    pub(crate) start_ms: i64,
    /// The project dir, canonical: `[project]` or `--dir` against the cwd, else the cwd.
    pub(crate) dir: PathBuf,
    pub(crate) argv: Argv,
}

/// Which session a process shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Owned {
    /// Index into the processes.
    pub(crate) proc: usize,
    pub(crate) session: String,
    /// Two or more processes share the dir and this pairing is a guess: the status is unknown.
    pub(crate) ambiguous: bool,
}

/// Pair processes with top-level sessions (`heads`, with their canonical dirs).
///
/// 1. `-s <id>`: that session, unless the same dir has a session created after the process
///    started and updated after it (`/new` or an in-TUI switch keeps the old argv; R1 §8).
/// 2. Otherwise the dir's sessions updated since the process started (`-c`: or else the dir's
///    latest), most recently updated first. With several processes in one dir, a session goes to
///    the latest process started before it was created; a process left without one takes the
///    most recent session still free, marked ambiguous.
///
/// A process with no session yet (no prompt sent) shows nothing.
pub(crate) fn assign(procs: &[Proc], heads: &[(&Head, &Path)]) -> Vec<Owned> {
    let mut taken: HashSet<&str> = HashSet::new();
    let mut out = Vec::new();
    let by_id: HashMap<&str, (&Head, &Path)> = heads
        .iter()
        .map(|&(h, d)| (h.id.as_str(), (h, d)))
        .collect();
    let in_dir = |dir: &Path| -> Vec<&Head> {
        let mut v: Vec<&Head> = heads
            .iter()
            .filter(|(_, d)| *d == dir)
            .map(|(h, _)| *h)
            .collect();
        // Most recently updated first; ids break ties (newer ids sort first in opencode).
        v.sort_by(|a, b| {
            b.time_updated
                .cmp(&a.time_updated)
                .then_with(|| a.id.cmp(&b.id))
        });
        v
    };

    // Pinned processes first.
    let mut unpinned = Vec::new();
    for (i, p) in procs.iter().enumerate() {
        let Some((pinned, pdir)) = p.argv.session.as_deref().and_then(|id| by_id.get(id)) else {
            unpinned.push(i);
            continue;
        };
        let newer = in_dir(pdir).into_iter().find(|h| {
            h.id != pinned.id
                && !taken.contains(h.id.as_str())
                && h.time_created >= p.start_ms - TOLERANCE_MS
                && h.time_updated > pinned.time_updated
        });
        let id = newer.map_or(pinned.id.as_str(), |h| h.id.as_str());
        if taken.insert(id) {
            out.push(Owned {
                proc: i,
                session: id.to_owned(),
                ambiguous: false,
            });
        }
    }

    // The rest, by dir.
    let mut groups: Vec<(&Path, Vec<usize>)> = Vec::new();
    for i in unpinned {
        let dir = procs[i].dir.as_path();
        match groups.iter_mut().find(|(d, _)| *d == dir) {
            Some((_, v)) => v.push(i),
            None => groups.push((dir, vec![i])),
        }
    }
    for (dir, group) in groups {
        let sessions: Vec<&Head> = in_dir(dir)
            .into_iter()
            .filter(|h| !taken.contains(h.id.as_str()))
            .collect();
        let recent = |p: &Proc| -> Vec<&Head> {
            sessions
                .iter()
                .copied()
                .filter(|h| h.time_updated >= p.start_ms - TOLERANCE_MS)
                .collect()
        };
        if let [i] = group[..] {
            let p = &procs[i];
            let pick = recent(p)
                .first()
                .copied()
                .or_else(|| p.argv.cont.then(|| sessions.first().copied()).flatten());
            if let Some(h) = pick {
                taken.insert(h.id.as_str());
                out.push(Owned {
                    proc: i,
                    session: h.id.clone(),
                    ambiguous: false,
                });
            }
            continue;
        }
        // Several processes: each session goes to the latest process started before it was
        // created; each process shows its most recently updated one.
        let mut owner_of: HashMap<usize, &Head> = HashMap::new();
        for h in &sessions {
            let owner = group
                .iter()
                .copied()
                .filter(|&i| procs[i].start_ms - TOLERANCE_MS <= h.time_created)
                .max_by_key(|&i| (procs[i].start_ms, procs[i].pid));
            if let Some(i) = owner
                && h.time_updated >= procs[i].start_ms - TOLERANCE_MS
            {
                // `sessions` is newest-updated first: the first one a process gets is its own.
                owner_of.entry(i).or_insert(h);
            }
        }
        let mut left = Vec::new();
        for &i in &group {
            match owner_of.get(&i) {
                Some(h) if taken.insert(h.id.as_str()) => out.push(Owned {
                    proc: i,
                    session: h.id.clone(),
                    ambiguous: false,
                }),
                _ => left.push(i),
            }
        }
        for i in left {
            let p = &procs[i];
            let free = recent(p)
                .into_iter()
                .find(|h| !taken.contains(h.id.as_str()));
            if let Some(h) = free {
                taken.insert(h.id.as_str());
                out.push(Owned {
                    proc: i,
                    session: h.id.clone(),
                    ambiguous: true,
                });
            }
        }
    }
    out.sort_by_key(|o| procs[o.proc].pid);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn argv(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn session_processes_parse_and_others_do_not() {
        let p = |a: &[&str]| parse(&argv(a));
        assert_eq!(p(&["opencode"]), Some(Argv::default()));
        assert_eq!(
            p(&["/usr/local/bin/opencode", "-s", "ses_1"]),
            Some(Argv {
                session: Some("ses_1".into()),
                ..Argv::default()
            })
        );
        assert_eq!(
            p(&["opencode", "--session=ses_1", "-m", "x/y", "proj"]),
            Some(Argv {
                session: Some("ses_1".into()),
                dir: Some("proj".into()),
                ..Argv::default()
            })
        );
        assert_eq!(
            p(&["opencode.exe", "-c"]),
            Some(Argv {
                cont: true,
                ..Argv::default()
            })
        );
        assert_eq!(
            p(&["opencode", "run", "--dir", "/x", "say", "serve"]),
            Some(Argv {
                run: true,
                dir: Some("/x".into()),
                ..Argv::default()
            })
        );
        assert_eq!(
            p(&["opencode", "--print-logs", "run", "hi"]),
            Some(Argv {
                run: true,
                ..Argv::default()
            })
        );
        for sub in NON_SESSION_SUBCOMMANDS {
            assert_eq!(p(&["opencode", sub]), None, "{sub}");
            assert_eq!(p(&["opencode", "--log-level", "INFO", sub]), None, "{sub}");
        }
        assert_eq!(p(&["opencode", "--port", "4096", "serve"]), None);
        assert_eq!(p(&["python3", "/x/opencode-mcp-server"]), None);
        assert_eq!(p(&["uv", "run", "opencode-mcp-server"]), None);
        assert_eq!(p(&["/x/opencode-mcp-server", "--stdio"]), None);
        assert_eq!(p(&["node", "/x/bin/opencode"]), None);
        assert_eq!(p(&["sleep", "30"]), None);
        assert_eq!(p(&[]), None);
    }

    fn head(id: &str, created: i64, updated: i64) -> Head {
        Head {
            id: id.into(),
            parent_id: None,
            directory: "/p".into(),
            title: String::new(),
            time_created: created,
            time_updated: updated,
            time_compacting: None,
            time_archived: None,
        }
    }

    fn proc(pid: u32, start: i64, argv: Argv) -> Proc {
        Proc {
            pid,
            start_ms: start,
            dir: "/p".into(),
            argv,
        }
    }

    fn pairs(procs: &[Proc], heads: &[Head]) -> Vec<(u32, String, bool)> {
        let dir = Path::new("/p");
        let hs: Vec<(&Head, &Path)> = heads.iter().map(|h| (h, dir)).collect();
        assign(procs, &hs)
            .into_iter()
            .map(|o| (procs[o.proc].pid, o.session, o.ambiguous))
            .collect()
    }

    fn pinned(id: &str) -> Argv {
        Argv {
            session: Some(id.into()),
            ..Argv::default()
        }
    }

    #[test]
    fn a_process_owns_the_latest_session_of_its_dir_since_it_started() {
        let heads = [
            head("ses_old", 0, 1_000),
            head("ses_b", 50_000, 60_000),
            head("ses_a", 40_000, 70_000),
        ];
        let got = pairs(&[proc(1, 45_000, Argv::default())], &heads);
        assert_eq!(got, [(1, "ses_a".into(), false)]);
        // Nothing updated since it started: no tile (no prompt sent yet).
        assert!(pairs(&[proc(1, 80_000, Argv::default())], &heads).is_empty());
        // -c takes the latest anyway.
        let cont = Argv {
            cont: true,
            ..Argv::default()
        };
        assert_eq!(
            pairs(&[proc(1, 80_000, cont)], &heads),
            [(1, "ses_a".into(), false)]
        );
    }

    #[test]
    fn a_pinned_process_follows_a_new_session_in_its_dir() {
        let heads = [head("ses_old", 0, 1_000), head("ses_new", 50_000, 60_000)];
        assert_eq!(
            pairs(&[proc(1, 45_000, pinned("ses_old"))], &heads),
            [(1, "ses_new".into(), false)]
        );
        // Created before the process started: someone else's.
        assert_eq!(
            pairs(&[proc(1, 55_000, pinned("ses_old"))], &heads),
            [(1, "ses_old".into(), false)]
        );
        // An unknown id falls back to the dir rule.
        assert_eq!(
            pairs(&[proc(1, 45_000, pinned("ses_gone"))], &heads),
            [(1, "ses_new".into(), false)]
        );
    }

    #[test]
    fn two_processes_in_one_dir_get_distinct_sessions() {
        let heads = [head("ses_1", 12_000, 30_000), head("ses_2", 22_000, 25_000)];
        let procs = [
            proc(1, 10_000, Argv::default()),
            proc(2, 20_000, Argv::default()),
        ];
        assert_eq!(
            pairs(&procs, &heads),
            [(1, "ses_1".into(), false), (2, "ses_2".into(), false)]
        );
        // Both sessions created after both started: the older process's pairing is a guess.
        let heads = [head("ses_1", 32_000, 40_000), head("ses_2", 31_000, 35_000)];
        assert_eq!(
            pairs(&procs, &heads),
            [(1, "ses_2".into(), true), (2, "ses_1".into(), false)]
        );
        // One session for two processes: the other shows nothing.
        let heads = [head("ses_1", 32_000, 40_000)];
        assert_eq!(pairs(&procs, &heads), [(2, "ses_1".into(), false)]);
        // A pinned process keeps its session out of the others' reach.
        let heads = [head("ses_1", 12_000, 30_000), head("ses_2", 22_000, 25_000)];
        let procs = [
            proc(1, 10_000, pinned("ses_1")),
            proc(2, 20_000, Argv::default()),
        ];
        assert_eq!(
            pairs(&procs, &heads),
            [(1, "ses_1".into(), false), (2, "ses_2".into(), false)]
        );
    }

    #[test]
    fn summary_dirs_are_private_by_prefix() {
        assert!(private(Path::new("/d/s"), Path::new("/d/s")));
        assert!(private(Path::new("/d/s/x"), Path::new("/d/s")));
        assert!(!private(Path::new("/d/sx"), Path::new("/d/s")));
    }
}
