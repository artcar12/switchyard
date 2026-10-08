//! Which desktop instance owns a session (ccsession `owner.py`): its data dir, and that
//! instance's main process, found by walking the ppid chain up from the live session's pid, else
//! by matching the data dir to a running main process.
//!
//! macOS: the main process is `.../Contents/MacOS/Claude` (helpers live under Frameworks/ and
//! carry `--type=`); `--user-data-dir` names the instance, none means the default dir. The chain
//! is `claude` -> `Helpers/disclaimer` -> `Claude`.
//!
//! Linux (phase 0 R2): the main process is the executable `claude-desktop` without `--type=`,
//! matched on the executable since Electron rewrites its argv; it has no `--user-data-dir` (the
//! default dir, `${XDG_CONFIG_HOME:-~/.config}/Claude`). The chain is one hop.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use super::pytext::{normpath, strip, text};
use crate::platform::ProcInfo;

/// macOS main executable suffix.
const MAIN_EXE: &str = "/Contents/MacOS/Claude";
/// Linux main executable name.
const LINUX_EXE: &str = "claude-desktop";

/// `--user-data-dir=(.+?)(?= --|$)` on the joined argv: the value up to the next ` --` or the end.
fn data_dir_arg(args: &str) -> Option<&str> {
    const ARG: &str = "--user-data-dir=";
    for (pos, _) in args.match_indices(ARG) {
        let rest = &args[pos + ARG.len()..];
        // The shortest value of at least one character (`.` doesn't match a newline) followed by
        // ` --`, the end, or a final newline (where `$` also matches).
        for (i, c) in rest.char_indices() {
            if c == '\n' {
                break;
            }
            let e = i + c.len_utf8();
            if rest[e..].starts_with(" --") || e == rest.len() || &rest[e..] == "\n" {
                return Some(&rest[..e]);
            }
        }
    }
    None
}

/// `os.path.normpath(os.path.expanduser(value.strip().strip('"')))`.
fn clean_dir(value: &str) -> String {
    let v = strip(value).trim_matches('"');
    let expanded = match (v.strip_prefix('~'), std::env::var("HOME")) {
        (Some(rest), Ok(home)) if rest.is_empty() || rest.starts_with('/') => {
            format!("{}{rest}", home.trim_end_matches('/'))
        }
        _ => v.to_owned(),
    };
    normpath(&expanded)
}

/// macOS (ccsession `main_data_dir`): the data dir of a desktop main process, from its argv
/// joined as `ps` prints it; `None` when it isn't one.
pub(crate) fn main_data_dir_mac(args: &str, default: &str) -> Option<String> {
    let exe = args.split(" --").next().unwrap_or("");
    if !exe.ends_with(MAIN_EXE) || args.contains("--type=") {
        return None;
    }
    Some(data_dir_arg(args).map_or_else(|| default.to_owned(), clean_dir))
}

/// Linux: the main process is the `claude-desktop` executable (argv[0] when the executable isn't
/// readable) without `--type=`.
pub(crate) fn main_data_dir_linux(exe: Option<&Path>, args: &str, default: &str) -> Option<String> {
    let name = match exe {
        Some(p) => p.file_name().map(|n| n.to_string_lossy().into_owned()),
        None => args
            .split(" --")
            .next()
            .map(|a| a.rsplit('/').next().unwrap_or(a).to_owned()),
    };
    if name.as_deref() != Some(LINUX_EXE) || args.contains("--type=") {
        return None;
    }
    Some(data_dir_arg(args).map_or_else(|| default.to_owned(), clean_dir))
}

/// One process as the owner rules see it.
#[derive(Debug, Clone)]
pub(crate) struct Proc {
    pub ppid: u32,
    /// The data dir when this is a desktop main process.
    pub main_of: Option<String>,
}

/// ccsession's process table `{pid: (ppid, args)}`, with each row's main-process data dir worked
/// out once.
pub(crate) fn table(procs: &[ProcInfo], default: &str) -> BTreeMap<u32, Proc> {
    procs
        .iter()
        .map(|p| {
            let args = p.args.join(" ");
            let main_of = if cfg!(target_os = "linux") {
                main_data_dir_linux(p.exe.as_ref().map(|e| e.path.as_path()), &args, default)
            } else {
                main_data_dir_mac(&args, default)
            };
            (
                p.pid,
                Proc {
                    ppid: p.ppid,
                    main_of,
                },
            )
        })
        .collect()
}

/// ccsession `instances`: data dir -> lowest main pid.
pub(crate) fn instances(table: &BTreeMap<u32, Proc>) -> HashMap<&str, u32> {
    let mut out = HashMap::new();
    for (pid, p) in table {
        if let Some(d) = &p.main_of {
            out.entry(d.as_str()).or_insert(*pid);
        }
    }
    out
}

/// ccsession `main_ancestor`: (main pid, data dir) of the desktop main process at or above `pid`.
pub(crate) fn main_ancestor(pid: u32, table: &BTreeMap<u32, Proc>) -> Option<(u32, &str)> {
    let mut seen = HashSet::new();
    let mut pid = pid;
    while pid != 0 && !seen.contains(&pid) && seen.len() < 64 {
        seen.insert(pid);
        let p = table.get(&pid)?;
        if let Some(d) = &p.main_of {
            return Some((pid, d.as_str()));
        }
        pid = p.ppid;
    }
    None
}

/// One process table read for owner resolution: the table and its running instances, worked out
/// once and shared by every row (ccsession resolves all rows against one table too).
pub(crate) struct OwnerTable {
    table: BTreeMap<u32, Proc>,
    instances: HashMap<String, u32>,
}

impl OwnerTable {
    pub(crate) fn new(procs: &[ProcInfo], default: &str) -> OwnerTable {
        let table = table(procs, default);
        let instances = instances(&table)
            .into_iter()
            .map(|(d, pid)| (d.to_owned(), pid))
            .collect();
        OwnerTable { table, instances }
    }

    /// ccsession `resolve` for one row: the live session's chain wins when it reaches the
    /// instance holding the record; otherwise the record's data dir is matched to a running
    /// instance.
    pub(crate) fn resolve(&self, data_dir: &str, pid: Option<u32>) -> Option<u32> {
        let data_dir = normpath(data_dir);
        if let Some(pid) = pid
            && let Some((main, d)) = main_ancestor(pid, &self.table)
            && d == data_dir
        {
            return Some(main);
        }
        self.instances.get(data_dir.as_str()).copied()
    }
}

/// `OwnerTable::resolve` against a table built for this one call.
#[cfg(test)]
pub(crate) fn resolve(
    data_dir: &str,
    pid: Option<u32>,
    procs: &[ProcInfo],
    default: &str,
) -> Option<u32> {
    OwnerTable::new(procs, default).resolve(data_dir, pid)
}

/// The default data dir: `<claude_data_root>/Claude`.
pub(crate) fn default_data_dir(root: &Path) -> String {
    normpath(&text(&root.join("Claude")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::ProcPath;
    use std::path::PathBuf;

    const D: &str = "/h/Library/Application Support/Claude";

    fn proc(pid: u32, ppid: u32, args: &[&str], exe: Option<&str>) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            start: None,
            args: args.iter().map(|a| a.to_string()).collect(),
            exe: exe.map(|e| ProcPath {
                path: PathBuf::from(e),
                deleted: false,
            }),
            cwd: None,
        }
    }

    #[test]
    fn mac_main_process_and_data_dir() {
        let app = "/Applications/Claude.app/Contents/MacOS/Claude";
        assert_eq!(main_data_dir_mac(app, D).as_deref(), Some(D));
        assert_eq!(
            main_data_dir_mac(
                &format!("{app} --user-data-dir=/h/Library/Application Support/Claude-2/ --x"),
                D
            )
            .as_deref(),
            Some("/h/Library/Application Support/Claude-2")
        );
        assert_eq!(
            main_data_dir_mac(&format!("{app} --user-data-dir=\"/x/y\""), D).as_deref(),
            Some("/x/y")
        );
        assert_eq!(
            main_data_dir_mac(&format!("{app} --type=renderer"), D),
            None
        );
        assert_eq!(
            main_data_dir_mac(
                "/x/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper",
                D
            ),
            None
        );
        assert_eq!(main_data_dir_mac("", D), None);
    }

    #[test]
    fn linux_main_process_is_the_executable() {
        let d = "/h/.config/Claude";
        let exe = Some(Path::new("/usr/lib/claude-desktop/claude-desktop"));
        // Electron rewrites argv into one string; the executable decides.
        assert_eq!(
            main_data_dir_linux(exe, "claude-desktop claude://claude.ai/epitaxy/x", d).as_deref(),
            Some(d)
        );
        assert_eq!(
            main_data_dir_linux(
                exe,
                "/usr/lib/claude-desktop/claude-desktop --type=zygote",
                d
            ),
            None
        );
        assert_eq!(
            main_data_dir_linux(Some(Path::new("/usr/bin/claude")), "claude", d),
            None
        );
        assert_eq!(
            main_data_dir_linux(None, "/usr/lib/claude-desktop/claude-desktop", d).as_deref(),
            Some(d)
        );
        assert_eq!(
            main_data_dir_linux(exe, "claude-desktop --user-data-dir=/h/.config/Claude-b", d)
                .as_deref(),
            Some("/h/.config/Claude-b")
        );
    }

    #[test]
    fn data_dir_arg_is_lazy_up_to_the_next_flag() {
        assert_eq!(data_dir_arg("x --user-data-dir=/a b --c --d"), Some("/a b"));
        assert_eq!(data_dir_arg("x --user-data-dir=/a"), Some("/a"));
        assert_eq!(data_dir_arg("x --user-data-dir="), None);
        assert_eq!(data_dir_arg("x --user-data-dir=/a\nb"), None);
        assert_eq!(data_dir_arg("x --user-data-dir=/a\n"), Some("/a"));
        assert_eq!(data_dir_arg("x --user-data-dir= --y"), Some(" --y"));
        assert_eq!(
            data_dir_arg("x --user-data-dir=\n --user-data-dir=/b"),
            Some("/b")
        );
    }

    #[test]
    fn resolve_walks_the_chain_then_matches_the_data_dir() {
        let app = "/Applications/Claude.app/Contents/MacOS/Claude";
        let second = format!("{app} --user-data-dir=/h/Library/Application Support/Claude-2");
        let procs = vec![
            proc(1, 0, &["/sbin/launchd"], None),
            proc(100, 1, &[app], None),
            proc(200, 1, &[&second], None),
            proc(201, 200, &["/x/Helpers/disclaimer"], None),
            proc(202, 201, &["claude"], None),
            proc(300, 1, &[app], None),
        ];
        let d2 = "/h/Library/Application Support/Claude-2";
        if cfg!(target_os = "linux") {
            return; // the table reads Linux main processes by executable
        }
        assert_eq!(resolve(d2, Some(202), &procs, D), Some(200));
        // The chain reaches another instance: fall back to the data dir's lowest main pid.
        assert_eq!(resolve(D, Some(202), &procs, D), Some(100));
        assert_eq!(resolve(D, None, &procs, D), Some(100));
        assert_eq!(resolve("/elsewhere", Some(202), &procs, D), None);
        assert_eq!(resolve(D, Some(202), &[], D), None);
    }

    /// Linux end to end: the table finds main processes by executable (Electron rewrites argv),
    /// skips its `--type=` children, walks a CLI's ppid chain to its instance, and falls back to
    /// the lowest main pid for a data dir.
    #[cfg(target_os = "linux")]
    #[test]
    fn linux_resolve_through_the_table() {
        let d = "/h/.config/Claude";
        let d2 = "/h/.config/Claude-work";
        let exe = Some("/usr/lib/claude-desktop/claude-desktop");
        let procs = vec![
            proc(1, 0, &["/sbin/init"], Some("/usr/lib/systemd/systemd")),
            // The default instance: argv rewritten into one string, no --user-data-dir.
            proc(100, 1, &["claude-desktop claude://claude.ai/x"], exe),
            proc(101, 100, &["claude-desktop --type=zygote"], exe),
            proc(102, 101, &["claude-desktop --type=renderer"], exe),
            // A second instance with its own data dir, and a CLI session under it.
            proc(
                200,
                1,
                &[
                    "/usr/lib/claude-desktop/claude-desktop",
                    "--user-data-dir=/h/.config/Claude-work/",
                ],
                exe,
            ),
            proc(201, 200, &["claude-desktop --type=utility"], exe),
            proc(
                202,
                201,
                &["/usr/bin/node", "/usr/bin/claude"],
                Some("/usr/bin/node"),
            ),
            // A later default instance (a restart): the lowest pid wins.
            proc(300, 1, &["claude-desktop"], exe),
            // A terminal session: no desktop ancestor.
            proc(400, 1, &["bash"], Some("/usr/bin/bash")),
            proc(401, 400, &["claude"], Some("/usr/bin/node")),
        ];
        let t = table(&procs, d);
        assert_eq!(t[&100].main_of.as_deref(), Some(d));
        assert_eq!(t[&101].main_of, None);
        assert_eq!(t[&200].main_of.as_deref(), Some(d2));
        assert_eq!(t[&300].main_of.as_deref(), Some(d));
        assert_eq!(main_ancestor(202, &t), Some((200, d2)));
        assert_eq!(main_ancestor(102, &t), Some((100, d)));
        assert_eq!(main_ancestor(401, &t), None);
        assert_eq!(resolve(d2, Some(202), &procs, d), Some(200));
        assert_eq!(resolve(d, Some(202), &procs, d), Some(100));
        assert_eq!(resolve(d, Some(401), &procs, d), Some(100));
        assert_eq!(resolve(d, None, &procs, d), Some(100));
        assert_eq!(resolve("/h/.config/Claude-gone", None, &procs, d), None);
    }

    /// SY-17: owner resolution on the process table as read (argv only for agents) is the same
    /// as on a full read, for this machine's processes plus fake desktop mains.
    #[test]
    fn owners_from_the_process_table_match_a_full_read() {
        use crate::platform::testing::{Fakes, cheap_and_full};
        let fakes = Fakes::spawn();
        let (cheap, full) = cheap_and_full();
        let flat = |procs: &[ProcInfo]| -> Vec<(u32, u32, Option<String>)> {
            table(procs, D)
                .into_iter()
                .map(|(pid, p)| (pid, p.ppid, p.main_of))
                .collect()
        };
        assert_eq!(flat(&cheap), flat(&full));
        let (a, b) = (OwnerTable::new(&cheap, D), OwnerTable::new(&full, D));
        assert_eq!(a.instances, b.instances);
        assert!(
            a.instances.contains_key(D),
            "the fake mains aren't instances"
        );
        let mains: Vec<u32> = a
            .table
            .iter()
            .filter(|(_, p)| p.main_of.is_some())
            .map(|(pid, _)| *pid)
            .collect();
        // macOS: the copy, `sleep` run as its path, and `sh … <its path>`; Linux: the copy and
        // its symlink (`sh`'s readable executable keeps it from being a main there).
        let want = if cfg!(target_os = "linux") { 2 } else { 3 };
        let fake_mains = fakes.pids().iter().filter(|p| mains.contains(p)).count();
        assert_eq!(fake_mains, want);
        let dirs: Vec<&String> = a.instances.keys().collect();
        for pid in cheap.iter().map(|r| Some(r.pid)).chain([None]) {
            for d in &dirs {
                assert_eq!(a.resolve(d, pid), b.resolve(d, pid));
            }
        }
    }
}
