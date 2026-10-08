//! Linux: `/proc/<pid>/{stat,cmdline,exe,cwd,fd}` and `btime` from `/proc/stat`. Start time is
//! `stat` field 22 (ticks since boot), compared exactly with the live file's `procStart`
//! (phase 0 R2).
//!
//! `exe`, `cwd` and `fd/` are readable only for the user's own processes; others give `None`.
//!
//! Also compiled into the macOS test build (see `platform/mod.rs`), hence the dead-code allowance
//! off Linux.
#![cfg_attr(not(target_os = "linux"), allow(dead_code))]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use super::{Platform, ProcInfo, ProcStart, c_pid, pid_alive};

#[derive(Debug, Default, Clone, Copy)]
pub struct LinuxPlatform;

impl Platform for LinuxPlatform {
    fn is_alive(&self, pid: u32) -> bool {
        pid_alive(pid)
    }

    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        stat(pid).map(|s| proc_start(s.starttime))
    }

    fn process_table(&self) -> Vec<ProcInfo> {
        let Ok(dir) = fs::read_dir("/proc") else {
            return Vec::new();
        };
        let mut out: Vec<ProcInfo> = dir
            .filter_map(|e| e.ok()?.file_name().to_str()?.parse::<u32>().ok())
            .filter_map(|pid| {
                // A process that exits mid-scan has no stat: leave it out.
                let s = stat(pid)?;
                Some(ProcInfo {
                    pid,
                    ppid: s.ppid,
                    start: Some(proc_start(s.starttime)),
                    args: cmdline(pid).unwrap_or_default(),
                    exe: link(&proc_path(pid, "exe")),
                    cwd: link(&proc_path(pid, "cwd")),
                })
            })
            .collect();
        out.sort_unstable_by_key(|r| r.pid);
        out
    }

    fn parent_pid(&self, pid: u32) -> Option<u32> {
        stat(pid).map(|s| s.ppid)
    }

    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        cmdline(pid)
    }

    /// Targets of `/proc/<pid>/fd/*` that are paths. Sockets, pipes and anon inodes
    /// (`socket:[…]`, `pipe:[…]`, `anon_inode:…`) are skipped; a deleted file keeps the kernel's
    /// ` (deleted)` suffix.
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        let dir = fs::read_dir(proc_path(pid, "fd")).ok()?;
        Some(
            dir.filter_map(|e| link(&e.ok()?.path()))
                .filter(|p| p.is_absolute())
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

/// `btime` from `/proc/stat`: boot time, epoch seconds.
fn parse_btime(s: &str) -> Option<i64> {
    s.lines()
        .find_map(|l| l.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()
}

fn btime() -> Option<i64> {
    static BTIME: OnceLock<Option<i64>> = OnceLock::new();
    *BTIME.get_or_init(|| parse_btime(&fs::read_to_string("/proc/stat").ok()?))
}

fn clk_tck() -> u64 {
    static HZ: OnceLock<u64> = OnceLock::new();
    // SAFETY: sysconf only reads a system constant.
    *HZ.get_or_init(|| {
        let n = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        u64::try_from(n).ok().filter(|&n| n > 0).unwrap_or(100)
    })
}

/// `ticks` is authoritative (it is what Claude writes as `procStart`); `epoch_ms` is derived from
/// whole-second `btime`, so it can be off by up to a second.
fn proc_start(ticks: u64) -> ProcStart {
    let since_boot_ms =
        i64::try_from(u128::from(ticks) * 1000 / u128::from(clk_tck())).unwrap_or(i64::MAX);
    ProcStart {
        epoch_ms: btime().unwrap_or(0) * 1000 + since_boot_ms,
        ticks: Some(ticks),
    }
}

fn cmdline(pid: u32) -> Option<Vec<String>> {
    c_pid(pid)?;
    Some(split_cmdline(&fs::read(proc_path(pid, "cmdline")).ok()?))
}

/// NUL-separated argv, with the trailing NUL. Empty for kernel threads and zombies. A process
/// that rewrote its title (Electron, phase 0 R2) may give one NUL-free string: kept as is.
fn split_cmdline(b: &[u8]) -> Vec<String> {
    let b = b.strip_suffix(b"\0").unwrap_or(b);
    if b.is_empty() {
        return Vec::new();
    }
    b.split(|&c| c == 0)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect()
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
    fn btime_and_cmdline_parsing() {
        let s = "cpu  1 2 3\nintr 5\nctxt 9\nbtime 1791400000\nprocesses 77\n";
        assert_eq!(parse_btime(s), Some(1_791_400_000));
        assert_eq!(parse_btime("cpu 1\n"), None);
        assert_eq!(split_cmdline(b"sleep\x0030\x00"), ["sleep", "30"]);
        assert_eq!(split_cmdline(b"a\x00\x00b\x00"), ["a", "", "b"]);
        assert_eq!(
            split_cmdline(b"/usr/lib/app --type=x"),
            ["/usr/lib/app --type=x"]
        );
        assert!(split_cmdline(b"").is_empty());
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
        let dir = std::env::temp_dir().join(format!("switchyard-comm-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("a) (b c");
        fs::copy(sleep, &exe).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        // Exec of a just-written binary can hit ETXTBSY while another test thread's fork still
        // holds the copy's write fd; retry briefly.
        let mut child = (0..50)
            .find_map(|_| match Command::new(&exe).arg("30").spawn() {
                Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => {
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    None
                }
                r => Some(r.unwrap()),
            })
            .expect("spawn kept failing with ETXTBSY");
        let pid = child.id();

        let raw = fs::read_to_string(proc_path(pid, "stat")).unwrap();
        let p = LinuxPlatform;
        let got = (p.start_time(pid), p.parent_pid(pid));
        let _ = child.kill();
        let _ = child.wait();
        let _ = fs::remove_dir_all(&dir);

        let (start, ppid) = got;
        assert_eq!(ppid, Some(std::process::id()));
        let ticks = start.expect("start time").ticks.expect("ticks");
        // Independently: split on the comm we know, then field 22 is the 20th after it.
        let (_, after) = raw.split_once("(a) (b c) ").expect("comm as named");
        let field22 = after.split_whitespace().nth(22 - 3).unwrap();
        assert_eq!(ticks.to_string(), field22);
    }
}
