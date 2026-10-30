//! Linux: `/proc/<pid>/{stat,status,cmdline,exe,cwd,fd}` and `btime` from `/proc/stat`. Start
//! time is `stat` field 22 (ticks since boot), compared exactly with the live file's `procStart`
//! (phase 0 R2).
//!
//! `exe`, `cwd` and `fd/` are readable only for the user's own processes; others give `None`.
//! `/proc/<tid>` also answers for non-leader thread ids, which `process_table` never lists, so
//! the per-pid calls check `Tgid` first and treat such ids as no process.
//!
//! Also compiled into the macOS test build (see `platform/mod.rs`), hence the dead-code allowance
//! off Linux.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::{
    AGENT_NAMES, Glance, Platform, ProcInfo, ProcPath, ProcStart, argv_names_agent, c_pid,
    is_agent_name, pid_alive, trim_trailing_empty, wanted,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxPlatform;

impl Platform for LinuxPlatform {
    fn is_alive(&self, pid: u32) -> bool {
        // An unreadable status (hidepid, or a race with exit) leaves the answer to kill(2).
        pid_alive(pid) && tgid(pid).is_none_or(|t| t == pid)
    }

    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        leader(pid)?;
        stat(pid).map(|s| proc_start(s.starttime, btime()))
    }

    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        self.process_table_for(AGENT_NAMES)
    }

    fn process_table_for(&self, names: &[&str]) -> Option<Vec<ProcInfo>> {
        let dir = fs::read_dir("/proc").ok()?;
        let boot = btime(); // once per table: every row uses the same estimate
        // /proc lists thread group leaders only, so no Tgid check is needed here.
        let mut all: Vec<(u32, Stat, Vec<u8>)> = dir
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| {
                // A process that exits mid-scan has no stat: leave it out.
                c_pid(pid)?;
                let raw = fs::read(proc_path(pid, "stat")).ok()?;
                Some((pid, parse_stat(&raw)?, parse_comm(&raw)?.to_vec()))
            })
            .collect();
        all.sort_unstable_by_key(|(pid, ..)| *pid);
        let glances: Vec<Glance> = all
            .iter()
            .map(|(pid, s, comm)| Glance {
                pid: *pid,
                start: s.starttime,
                name: comm.clone(),
            })
            .collect();
        // `comm` is the name the process was run by (a symlink's, not its target's), so the
        // first look also checks the executable: the desktop main is matched by it (R2).
        let wanted = wanted(glances, names, |i| {
            let pid = all[i].0;
            let exe = link(&proc_path(pid, "exe")).is_some_and(|e| {
                let e = strip_deleted(e).path;
                e.file_name()
                    .is_some_and(|n| is_agent_name(n.as_bytes(), names))
            });
            if exe {
                return Some(true);
            }
            cmdline(pid)
                .filter(|a| !a.is_empty())
                .map(|a| argv_names_agent(&a, names))
        });
        let out: Vec<ProcInfo> = all
            .into_iter()
            .zip(wanted)
            .map(|((pid, s, _), agent)| ProcInfo {
                pid,
                ppid: s.ppid,
                start: Some(proc_start(s.starttime, boot)),
                args: agent.then(|| cmdline(pid)).flatten().unwrap_or_default(),
                exe: agent
                    .then(|| link(&proc_path(pid, "exe")).map(strip_deleted))
                    .flatten(),
                cwd: agent
                    .then(|| link(&proc_path(pid, "cwd")).map(strip_deleted))
                    .flatten(),
            })
            .collect();
        (!out.is_empty()).then_some(out)
    }

    fn parent_pid(&self, pid: u32) -> Option<u32> {
        leader(pid)?;
        stat(pid).map(|s| s.ppid)
    }

    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        leader(pid)?;
        cmdline(pid)
    }

    fn exe(&self, pid: u32) -> Option<ProcPath> {
        leader(pid)?;
        link(&proc_path(pid, "exe")).map(strip_deleted)
    }

    fn cwd(&self, pid: u32) -> Option<ProcPath> {
        leader(pid)?;
        link(&proc_path(pid, "cwd")).map(strip_deleted)
    }

    /// Targets of `/proc/<pid>/fd/*` that are paths. Sockets, pipes and anon inodes
    /// (`socket:[…]`, `pipe:[…]`, `anon_inode:…`) are skipped; ` (deleted)` is stripped.
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        leader(pid)?;
        let dir = match fs::read_dir(proc_path(pid, "fd")) {
            Ok(dir) => dir,
            // An exiting process or a zombie has dropped its memory and file table, and the
            // kernel then refuses its fd directory (EACCES) even to its owner. So a refusal on a
            // process we own means "no open files" (`Some(empty)`, as on macOS); a refusal on
            // another user's process means unknown. (The state isn't `Z` yet during exit, so it
            // can't be the test.)
            Err(_) => {
                use std::os::unix::fs::MetadataExt;
                stat(pid)?;
                let owner = fs::metadata(proc_path(pid, "")).ok()?.uid();
                // SAFETY: geteuid has no preconditions and cannot fail.
                return (owner == unsafe { libc::geteuid() }).then(Vec::new);
            }
        };
        Some(
            dir.filter_map(|e| link(&e.ok()?.path()))
                .filter(|p| p.is_absolute())
                .map(|p| strip_deleted(p).path)
                .collect(),
        )
    }
}

fn proc_path(pid: u32, leaf: &str) -> PathBuf {
    PathBuf::from(format!("/proc/{pid}/{leaf}"))
}

fn link(p: &Path) -> Option<PathBuf> {
    fs::read_link(p).ok()
}

/// The kernel appends ` (deleted)` to the link target of an unlinked file or directory (an
/// upgraded binary, a removed worktree).
fn strip_deleted(p: PathBuf) -> ProcPath {
    const SUFFIX: &[u8] = b" (deleted)";
    match p.as_os_str().as_bytes().strip_suffix(SUFFIX) {
        Some(kept) if !kept.is_empty() => ProcPath {
            path: PathBuf::from(OsString::from_vec(kept.to_vec())),
            deleted: true,
        },
        _ => ProcPath {
            path: p,
            deleted: false,
        },
    }
}

/// `Tgid` from `/proc/<pid>/status`, or None when unreadable.
fn tgid(pid: u32) -> Option<u32> {
    c_pid(pid)?;
    parse_tgid(&fs::read_to_string(proc_path(pid, "status")).ok()?)
}

fn parse_tgid(status: &str) -> Option<u32> {
    status
        .lines()
        .find_map(|l| l.strip_prefix("Tgid:"))?
        .trim()
        .parse()
        .ok()
}

/// `Some(())` when `pid` is a thread group leader (a process, not another thread's id).
fn leader(pid: u32) -> Option<()> {
    (tgid(pid)? == pid).then_some(())
}

/// The `/proc/<pid>/stat` fields we use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stat {
    ppid: u32,
    /// Field 22: start time in clock ticks since boot.
    starttime: u64,
}

fn stat(pid: u32) -> Option<Stat> {
    c_pid(pid)?;
    parse_stat(&fs::read(proc_path(pid, "stat")).ok()?)
}

/// Parses `pid (comm) state ppid … starttime …`. `comm` may hold spaces, parentheses and
/// non-UTF-8 bytes, so fields are counted from the **last** `)`.
fn parse_stat(b: &[u8]) -> Option<Stat> {
    let close = b.iter().rposition(|&c| c == b')')?;
    let rest = std::str::from_utf8(&b[close + 1..]).ok()?;
    // rest[0] is field 3 (state), so field n is rest[n - 3].
    let f: Vec<&str> = rest.split_ascii_whitespace().collect();
    Some(Stat {
        ppid: f.get(4 - 3)?.parse().ok()?,
        starttime: f.get(22 - 3)?.parse().ok()?,
    })
}

/// `comm` from a `/proc/<pid>/stat` line: between the first `(` and the last `)`.
fn parse_comm(b: &[u8]) -> Option<&[u8]> {
    let open = b.iter().position(|&c| c == b'(')?;
    let close = b.iter().rposition(|&c| c == b')')?;
    b.get(open + 1..close)
}

/// `btime` from `/proc/stat`: boot time, epoch seconds.
fn parse_btime(s: &str) -> Option<i64> {
    s.lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

/// Read on every call, not cached: the kernel recomputes it when the wall clock is stepped.
fn btime() -> Option<i64> {
    parse_btime(&fs::read_to_string("/proc/stat").ok()?)
}

fn clk_tck() -> u64 {
    static HZ: OnceLock<u64> = OnceLock::new();
    *HZ.get_or_init(|| {
        // SAFETY: sysconf only reads a system constant.
        let n = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        u64::try_from(n).ok().filter(|&n| n > 0).unwrap_or(100)
    })
}

/// `ticks` is authoritative (it is what Claude writes as `procStart`); `epoch_ms` is an estimate
/// (see `ProcStart::epoch_ms`), None without a `btime`.
fn proc_start(ticks: u64, btime: Option<i64>) -> ProcStart {
    let since_boot_ms = i64::try_from(u128::from(ticks) * 1000 / u128::from(clk_tck())).ok();
    ProcStart {
        epoch_ms: btime
            .zip(since_boot_ms)
            .and_then(|(b, s)| b.checked_mul(1000)?.checked_add(s)),
        ticks: Some(ticks),
    }
}

fn cmdline(pid: u32) -> Option<Vec<String>> {
    c_pid(pid)?;
    Some(split_cmdline(&fs::read(proc_path(pid, "cmdline")).ok()?))
}

/// NUL-separated argv. Empty for kernel threads and zombies. A process that rewrote its title
/// (Chromium/Electron, phase 0 R2) may give one NUL-free string padded with NULs: the padding
/// goes, the string is kept as is. Trailing empty arguments are dropped (as on macOS).
fn split_cmdline(b: &[u8]) -> Vec<String> {
    let end = b.iter().rposition(|&c| c != 0).map_or(0, |i| i + 1);
    if end == 0 {
        return Vec::new();
    }
    trim_trailing_empty(
        b[..end]
            .split(|&c| c == 0)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stat_parsing_survives_spaces_and_parens_in_comm() {
        let tail = "S 4242 4242 4242 0 -1 4194304 100 0 0 0 1 2 0 0 20 0 1 0 987654 1000 10";
        for comm in ["sleep", "a b", "x) (y", "((", "))", ") 1 2 3 (", ""] {
            let line = format!("4243 ({comm}) {tail}\n");
            assert_eq!(
                parse_stat(line.as_bytes()),
                Some(Stat {
                    ppid: 4242,
                    starttime: 987_654
                }),
                "comm {comm:?}"
            );
        }
        let mut raw = b"7 (\xff\xfe) ".to_vec();
        raw.extend_from_slice(tail.as_bytes());
        assert_eq!(parse_stat(&raw).map(|s| s.starttime), Some(987_654));
        assert_eq!(parse_stat(b"7 (x) S 1 2"), None);
        assert_eq!(parse_stat(b"garbage"), None);
    }

    #[test]
    fn btime_and_tgid_parsing() {
        let s = "cpu  1 2 3\nintr 5\nctxt 9\nbtime 1791400000\nprocesses 77\n";
        assert_eq!(parse_btime(s), Some(1_791_400_000));
        assert_eq!(parse_btime("cpu 1\n"), None);
        let status =
            "Name:\tsleep\nUmask:\t0022\nState:\tS (sleeping)\nTgid:\t4242\nNgid:\t0\nPid:\t4243\n";
        assert_eq!(parse_tgid(status), Some(4242));
        assert_eq!(parse_tgid("Name:\tx\n"), None);
    }

    #[test]
    fn epoch_estimate_is_none_without_btime() {
        let hz = clk_tck();
        let s = proc_start(5 * hz, Some(1_000));
        assert_eq!(s.epoch_ms, Some(1_005_000));
        assert_eq!(s.ticks, Some(5 * hz));
        assert_eq!(proc_start(5 * hz, None).epoch_ms, None);
        assert_eq!(proc_start(u64::MAX, Some(i64::MAX)).epoch_ms, None);
    }

    #[test]
    fn cmdline_splitting() {
        assert_eq!(split_cmdline(b"sleep\x0030\x00"), ["sleep", "30"]);
        assert_eq!(split_cmdline(b"a\x00\x00b\x00"), ["a", "", "b"]);
        assert_eq!(split_cmdline(b"a\x00b\x00\x00\x00"), ["a", "b"]);
        // A rewritten title: one string, NUL padding after it.
        let mut title = b"/usr/lib/app --type=renderer --x".to_vec();
        title.resize(title.len() + 40, 0);
        assert_eq!(split_cmdline(&title), ["/usr/lib/app --type=renderer --x"]);
        assert_eq!(
            split_cmdline(b"/usr/lib/app --type=x"),
            ["/usr/lib/app --type=x"]
        );
        assert!(split_cmdline(b"").is_empty());
        assert!(split_cmdline(b"\x00\x00").is_empty());
    }

    #[test]
    fn deleted_suffix_is_stripped() {
        assert_eq!(
            strip_deleted("/usr/lib/claude-desktop/claude-desktop (deleted)".into()),
            ProcPath {
                path: "/usr/lib/claude-desktop/claude-desktop".into(),
                deleted: true
            }
        );
        assert_eq!(
            strip_deleted("/home/u/wt".into()),
            ProcPath {
                path: "/home/u/wt".into(),
                deleted: false
            }
        );
        assert!(!strip_deleted(" (deleted)".into()).deleted);
    }

    /// Kills and reaps the child and removes its directory on drop, so a failing assertion
    /// leaves nothing behind.
    #[cfg(target_os = "linux")]
    struct Cleanup {
        child: Option<std::process::Child>,
        dir: PathBuf,
    }

    #[cfg(target_os = "linux")]
    impl Drop for Cleanup {
        fn drop(&mut self) {
            if let Some(c) = self.child.as_mut() {
                let _ = c.kill();
                let _ = c.wait();
            }
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    /// A real process whose comm has spaces and parentheses: a copy of `sleep` under such a name.
    #[cfg(target_os = "linux")]
    #[test]
    fn real_process_with_spaces_and_parens_in_comm() {
        use std::os::unix::fs::PermissionsExt;
        use std::process::Command;

        let sleep = ["/usr/bin/sleep", "/bin/sleep"]
            .into_iter()
            .find(|p| Path::new(p).exists())
            .expect("sleep binary");
        let mut guard = Cleanup {
            child: None,
            dir: std::env::temp_dir().join(format!("switchyard-comm-{}", std::process::id())),
        };
        fs::create_dir_all(&guard.dir).unwrap();
        let exe = guard.dir.join("a) (b c");
        fs::copy(sleep, &exe).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        // Exec of a just-written binary can hit ETXTBSY while another test thread's fork still
        // holds the copy's write fd; retry briefly.
        let child = (0..50)
            .find_map(|_| match Command::new(&exe).arg("30").spawn() {
                Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                }
                r => Some(r.unwrap()),
            })
            .expect("spawn kept failing with ETXTBSY");
        let pid = child.id();
        guard.child = Some(child);

        // The exec may not have finished when spawn() returns; wait for the new comm.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let raw = loop {
            let raw = fs::read_to_string(proc_path(pid, "stat")).unwrap();
            if raw.contains("(a) (b c) ") || std::time::Instant::now() > deadline {
                break raw;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        let p = LinuxPlatform;
        assert_eq!(p.parent_pid(pid), Some(std::process::id()));
        let ticks = p.start_time(pid).expect("start time").ticks.expect("ticks");
        // Independently: split on the comm we know, then field 22 is the 20th after it.
        let (_, after) = raw.split_once("(a) (b c) ").expect("comm as named");
        let field22 = after.split_whitespace().nth(22 - 3).unwrap();
        assert_eq!(ticks.to_string(), field22);
    }

    /// A non-leader thread id answers under /proc/<tid> but is not a process.
    #[cfg(target_os = "linux")]
    #[test]
    fn thread_ids_are_not_processes() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
        let t = std::thread::spawn(move || {
            // SAFETY: gettid has no preconditions.
            tx.send(unsafe { libc::gettid() }).unwrap();
            let _ = done_rx.recv();
        });
        let tid = u32::try_from(rx.recv().unwrap()).unwrap();
        let p = LinuxPlatform;
        let answers = (
            p.is_alive(tid),
            p.start_time(tid),
            p.parent_pid(tid),
            p.arguments(tid),
            p.exe(tid),
            p.open_files(tid),
        );
        drop(done_tx);
        t.join().unwrap();
        assert_ne!(tid, std::process::id());
        assert_eq!(answers, (false, None, None, None, None, None));
    }
}
