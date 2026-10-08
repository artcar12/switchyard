//! Process information from the OS (spec §3 `trait Platform`, plus the phase 0 additions from
//! spec §12: open files for agy's presence lock, and process start times for the TUI providers'
//! `live()`).
//!
//! macOS: sysctl `kinfo_proc`, `KERN_PROCARGS2`, `proc_pidinfo`/`proc_pidfdinfo`/`proc_pidpath`.
//! Linux: `/proc/<pid>/{stat,cmdline,exe,cwd,fd}` and `btime` from `/proc/stat`.
//!
//! Processes the user may not inspect (other users', or gone mid-read) yield `None` or are
//! left out of the table; nothing here panics on them.

use std::path::PathBuf;

// linux.rs is also compiled into the macOS test build so its code is type-checked and its pure
// `/proc` parsers are unit-tested on the Mac; its `/proc`-reading tests only run on Linux.
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(target_os = "linux")]
pub use linux::LinuxPlatform as NativePlatform;
#[cfg(target_os = "macos")]
pub use macos::MacPlatform as NativePlatform;

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
compile_error!("Switchyard supports macOS and Linux only (spec §2).");

/// When a process started.
///
/// How Claude Code's live files (`~/.claude/sessions/<pid>.json`) write `procStart`, and so how
/// the provider compares it with this value:
///
/// - **macOS:** `procStart` is UTC asctime text with whole seconds, e.g. `"Thu Oct  8 04:17:36
///   2026"`: the kernel start time (`kinfo_proc` `p_starttime`) **truncated** to the second, not
///   rounded. Confirmed 2026-10-08 on 4/4 live files on this Mac: `timegm(procStart)` equalled
///   `p_starttime.tv_sec` exactly, including starts at .64 s and .73 s past the second (rounding
///   would have been off by one). ccsession `reader.same_start` compares that against `ps -o
///   lstart` (also whole seconds) with a 2 s tolerance (`constants::SAME_START_TOLERANCE_S`). So
///   compare `epoch_ms.div_euclid(1000)` with the parsed `procStart`, within the tolerance.
/// - **Linux:** `procStart` is `ticks` as a decimal string (`/proc/<pid>/stat` field 22); compare
///   exactly (phase 0 R2). `epoch_ms` there is derived (`btime` + ticks / `CLK_TCK`), for display
///   and for the TUI providers' stale guards only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStart {
    /// Wall-clock start, epoch ms. macOS: `p_starttime` (µs truncated to ms).
    pub epoch_ms: i64,
    /// Linux only: `/proc/<pid>/stat` field 22 (clock ticks since boot). The Claude CLI writes this
    /// value as `procStart` in its live files, so Linux compares it exactly (phase 0 R2).
    pub ticks: Option<u64>,
}

/// One row of the process table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub start: Option<ProcStart>,
    /// argv, split. Empty when unreadable.
    pub args: Vec<String>,
    /// Executable path (Linux `/proc/<pid>/exe`). Electron rewrites its argv, so matching the
    /// desktop app goes by executable (phase 0 R2).
    pub exe: Option<PathBuf>,
    /// Working directory. opencode and agy sessions are matched to processes by cwd (phase 0 R1).
    pub cwd: Option<PathBuf>,
}

pub trait Platform: Send + Sync {
    /// Whether `pid` names a running process (EPERM counts as alive).
    fn is_alive(&self, pid: u32) -> bool;
    /// When `pid` started, if it is running and readable.
    fn start_time(&self, pid: u32) -> Option<ProcStart>;
    /// Every process the user can see.
    fn process_table(&self) -> Vec<ProcInfo>;
    fn parent_pid(&self, pid: u32) -> Option<u32>;
    /// argv of `pid` (macOS: KERN_PROCARGS2).
    fn arguments(&self, pid: u32) -> Option<Vec<String>>;
    /// Files `pid` holds open, for the agy presence-lock check (phase 0 R1).
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>>;
}

/// The platform this build runs on.
pub fn native() -> NativePlatform {
    NativePlatform
}

/// `pid` as the C `pid_t`, or `None` for 0 and values beyond `i32` (never a real process here;
/// 0 and negatives mean process groups to `kill`).
fn c_pid(pid: u32) -> Option<libc::pid_t> {
    libc::pid_t::try_from(pid).ok().filter(|&p| p > 0)
}

/// `kill(pid, 0)`, as ccsession's `pid_alive`: success or EPERM (another user's process) is alive.
/// A zombie (exited, not yet reaped) still counts as alive, as it does for ccsession.
fn pid_alive(pid: u32) -> bool {
    let Some(p) = c_pid(pid) else { return false };
    // SAFETY: signal 0 delivers nothing; the kernel only checks that the pid exists and whether
    // we may signal it.
    let r = unsafe { libc::kill(p, 0) };
    r == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

#[cfg(test)]
mod tests {
    //! Real-process tests: this test process and a spawned `sleep` child, on both OSes.

    use super::*;
    use std::fs::File;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A `sleep 30` child whose stdin is an open temp file. Killed and reaped on drop, and the
    /// file removed, so a failing assertion leaves nothing behind.
    struct Sleeper {
        child: Child,
        file: PathBuf,
    }

    impl Sleeper {
        fn spawn() -> Sleeper {
            static N: AtomicU32 = AtomicU32::new(0);
            let file = std::env::temp_dir().join(format!(
                "switchyard-platform-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::write(&file, b"held open by the child as stdin\n").unwrap();
            let child = Command::new("sleep")
                .arg("30")
                .stdin(File::open(&file).unwrap())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            Sleeper { child, file }
        }

        fn pid(&self) -> u32 {
            self.child.id()
        }

        fn stop(mut self) -> u32 {
            let pid = self.pid();
            self.child.kill().unwrap();
            self.child.wait().unwrap();
            pid
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_file(&self.file);
        }
    }

    fn now_ms() -> i64 {
        let d = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap();
        i64::try_from(d.as_millis()).unwrap()
    }

    fn canon(p: &Path) -> PathBuf {
        std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
    }

    #[test]
    fn this_process_is_alive_with_a_stable_start() {
        let p = native();
        let me = std::process::id();
        assert!(p.is_alive(me));
        let a = p.start_time(me).expect("own start time");
        let b = p.start_time(me).expect("own start time");
        assert_eq!(a, b, "start time must not drift between calls");
        assert!(a.epoch_ms <= now_ms(), "started in the future: {a:?}");
        assert!(
            a.epoch_ms > now_ms() - 3_600_000,
            "started over an hour ago: {a:?}"
        );
        assert_eq!(a.ticks.is_some(), cfg!(target_os = "linux"));
    }

    #[test]
    fn this_process_arguments_round_trip() {
        let want: Vec<String> = std::env::args_os()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert_eq!(native().arguments(std::process::id()), Some(want));
    }

    #[test]
    fn child_is_alive_with_parent_args_and_stable_start() {
        let p = native();
        let me = std::process::id();
        let kid = Sleeper::spawn();
        let pid = kid.pid();
        assert!(p.is_alive(pid));
        assert_eq!(p.parent_pid(pid), Some(me));
        assert_eq!(
            p.arguments(pid),
            Some(vec!["sleep".to_string(), "30".to_string()])
        );
        let a = p.start_time(pid).expect("child start time");
        assert_eq!(p.start_time(pid), Some(a));
        let mine = p.start_time(me).unwrap();
        assert!(a.epoch_ms >= mine.epoch_ms - 1000, "{a:?} before {mine:?}");
        assert!(a.epoch_ms <= now_ms() + 1000, "{a:?}");
        if let (Some(kt), Some(mt)) = (a.ticks, mine.ticks) {
            assert!(kt >= mt);
        }
    }

    #[test]
    fn process_table_agrees_with_the_single_pid_calls() {
        let p = native();
        let me = std::process::id();
        let kid = Sleeper::spawn();
        let pid = kid.pid();
        let table = p.process_table();
        assert!(table.len() > 2, "table has {} rows", table.len());

        let mine = table.iter().find(|r| r.pid == me).expect("own row");
        assert_eq!(mine.start, p.start_time(me));
        assert_eq!(Some(mine.ppid), p.parent_pid(me));
        assert_eq!(Some(mine.args.clone()), p.arguments(me));
        let exe = std::env::current_exe().unwrap();
        assert_eq!(mine.exe.as_deref().map(canon), Some(canon(&exe)));
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(mine.cwd.as_deref().map(canon), Some(canon(&cwd)));

        let row = table.iter().find(|r| r.pid == pid).expect("child row");
        assert_eq!(row.ppid, me);
        assert_eq!(row.start, p.start_time(pid));
        assert!(row.start.is_some());
        assert_eq!(row.args, ["sleep", "30"]);
        let kid_exe = row.exe.as_deref().expect("child exe");
        assert_eq!(kid_exe.file_name().unwrap(), "sleep", "{kid_exe:?}");
        assert_eq!(row.cwd.as_deref().map(canon), Some(canon(&cwd)));

        let mut pids: Vec<u32> = table.iter().map(|r| r.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!(pids.len(), table.len(), "duplicate pids in the table");
    }

    #[test]
    fn open_files_lists_a_file_held_by_the_child_and_by_us() {
        let p = native();
        let kid = Sleeper::spawn();
        let want = canon(&kid.file);
        let files = p.open_files(kid.pid()).expect("child's open files");
        assert!(
            files.iter().any(|f| canon(f) == want),
            "{want:?} not in {files:?}"
        );

        let ours = std::env::temp_dir().join(format!(
            "switchyard-platform-test-own-{}",
            std::process::id()
        ));
        let held = File::create(&ours).unwrap();
        let files = p.open_files(std::process::id()).expect("own open files");
        let want = canon(&ours);
        let found = files.iter().any(|f| canon(f) == want);
        drop(held);
        let _ = std::fs::remove_file(&ours);
        assert!(found, "{want:?} not in {files:?}");
    }

    #[test]
    fn a_reaped_child_is_gone() {
        let p = native();
        let pid = Sleeper::spawn().stop();
        assert!(!p.is_alive(pid));
        assert_eq!(p.start_time(pid), None);
        assert_eq!(p.parent_pid(pid), None);
        assert_eq!(p.arguments(pid), None);
        assert_eq!(p.open_files(pid), None);
        assert!(p.process_table().iter().all(|r| r.pid != pid));
    }

    #[test]
    fn impossible_pids_are_not_alive() {
        let p = native();
        for pid in [0, u32::MAX, i32::MAX as u32] {
            assert!(!p.is_alive(pid), "{pid}");
            assert_eq!(p.start_time(pid), None, "{pid}");
            assert_eq!(p.arguments(pid), None, "{pid}");
        }
    }

    #[test]
    fn other_users_processes_do_not_panic() {
        // pid 1 is root's (launchd / init): readable in part or not at all, never a panic.
        let p = native();
        assert!(p.is_alive(1));
        let _ = p.start_time(1);
        let _ = p.parent_pid(1);
        let _ = p.arguments(1);
        let _ = p.open_files(1);
        assert!(p.process_table().iter().any(|r| r.pid == 1));
    }
}
