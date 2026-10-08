//! Process information from the OS (spec §3 `trait Platform`, plus the phase 0 additions from
//! spec §12: open files for agy's presence lock, and process start times for the TUI providers'
//! `live()`).
//!
//! macOS: sysctl `kinfo_proc`, `KERN_PROCARGS2`, `proc_pidinfo`/`proc_pidfdinfo`/`proc_pidpath`.
//! Linux: `/proc/<pid>/{stat,status,cmdline,exe,cwd,fd}` and `btime` from `/proc/stat`.
//!
//! Option shapes, the same on both OSes as far as each can tell:
//! - `None`: the process is gone, or the OS refuses to say (another user's process).
//! - `Some(empty)`: the process exists and has none (a zombie's argv and fds, a kernel thread's
//!   argv, a process with no open files).
//!
//! Nothing here panics on processes that vanish mid-read or belong to other users.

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
///   exactly (phase 0 R2). `epoch_ms` is only an estimate there (see the field).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStart {
    /// Wall-clock start, epoch ms.
    ///
    /// macOS: `p_starttime` (µs truncated to ms); always `Some`.
    ///
    /// Linux: `btime` (re-read from `/proc/stat` on each call) + ticks / `CLK_TCK`. The kernel
    /// truncates `btime` to the second and recomputes it from the current wall clock, so the
    /// estimate is up to 1 s early and moves when the clock is stepped (NTP, suspend): never use
    /// it for identity, use `ticks`. `None` when `/proc/stat` has no readable `btime`.
    pub epoch_ms: Option<i64>,
    /// Linux only: `/proc/<pid>/stat` field 22 (clock ticks since boot). The Claude CLI writes this
    /// value as `procStart` in its live files, so Linux compares it exactly (phase 0 R2).
    pub ticks: Option<u64>,
}

/// An executable or working-directory path as the kernel reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcPath {
    /// The path, with Linux's ` (deleted)` suffix removed.
    pub path: PathBuf,
    /// The file or directory was deleted (or replaced, e.g. by a package upgrade) while the
    /// process kept it. Linux only (the kernel's ` (deleted)` suffix; a real name ending in
    /// ` (deleted)` reads the same). macOS keeps reporting the old path and can't tell: `false`.
    pub deleted: bool,
}

/// One row of the process table.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    pub start: Option<ProcStart>,
    /// argv, split. Empty when unreadable or when the process has none.
    pub args: Vec<String>,
    /// Executable. Electron rewrites its argv, so matching the desktop app goes by executable
    /// (phase 0 R2).
    pub exe: Option<ProcPath>,
    /// Working directory. opencode and agy sessions are matched to processes by cwd (phase 0 R1).
    pub cwd: Option<ProcPath>,
}

pub trait Platform: Send + Sync {
    /// Whether `pid` names a running process (EPERM counts as alive; so does a zombie, as for
    /// ccsession). Linux: a thread id that is not its thread group's leader is not a process.
    fn is_alive(&self, pid: u32) -> bool;
    /// When `pid` started, if it is running and readable.
    fn start_time(&self, pid: u32) -> Option<ProcStart>;
    /// Every process the user can see, **sorted ascending by pid** (ccsession's
    /// `owner.instances` keeps the lowest pid per data dir). `None` when the table itself could
    /// not be read, so the caller can keep its previous table; `Some(empty)` never happens on a
    /// working system.
    fn process_table(&self) -> Option<Vec<ProcInfo>>;
    fn parent_pid(&self, pid: u32) -> Option<u32>;
    /// argv of `pid` (macOS: KERN_PROCARGS2; Linux: `/proc/<pid>/cmdline`). Trailing empty
    /// arguments are dropped on both OSes (Chromium-style title rewrites pad with NULs), so the
    /// result matches `ps` up to trailing blanks. macOS: another user's process is `None`.
    fn arguments(&self, pid: u32) -> Option<Vec<String>>;
    /// Executable of `pid`.
    fn exe(&self, pid: u32) -> Option<ProcPath>;
    /// Working directory of `pid` (same-user only on both OSes).
    fn cwd(&self, pid: u32) -> Option<ProcPath>;
    /// Files and directories `pid` holds open as file descriptors (sockets, pipes and the like
    /// are left out), for the agy presence-lock check (phase 0 R1).
    ///
    /// The paths are **kernel-resolved**: symlinks are resolved (macOS `/tmp/x` comes back as
    /// `/private/tmp/x`), so canonicalize the path you compare against. Linux's ` (deleted)`
    /// suffix is removed. This lists open fds, not lock holders: a process that opened a lock
    /// file without taking the lock is listed too.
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

/// This machine's name as ccsessiond takes it (`socket.gethostname().split(".")[0]`): the host
/// name up to its first dot; `localhost` when the OS won't say or the name is empty (rows need a
/// non-empty `machine`).
pub fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer is valid for `len` bytes; gethostname NUL-terminates when the name fits.
    let r = unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) };
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    first_label(if r == 0 { &buf[..end] } else { &[] })
}

/// The name up to its first dot, or `localhost` when that is empty.
fn first_label(name: &[u8]) -> String {
    let name = String::from_utf8_lossy(name);
    match name.split('.').next() {
        Some(l) if !l.is_empty() => l.to_owned(),
        _ => "localhost".to_owned(),
    }
}

/// Drops trailing empty arguments (NUL padding after a rewritten process title).
fn trim_trailing_empty(mut args: Vec<String>) -> Vec<String> {
    while args.last().is_some_and(String::is_empty) {
        args.pop();
    }
    args
}

#[cfg(test)]
mod tests {
    //! Real-process tests: this test process and spawned `sleep` children, on both OSes.

    use super::*;
    use std::fs::File;
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    /// A `sleep 30` child whose stdin is an open temp file. Killed and reaped on drop, and the
    /// file removed, so a failing assertion leaves nothing behind.
    struct Sleeper {
        child: Child,
        file: PathBuf,
    }

    impl Sleeper {
        fn spawn() -> Sleeper {
            Sleeper::spawn_with(|_| {})
        }

        fn spawn_with(tweak: impl FnOnce(&mut Command)) -> Sleeper {
            static N: AtomicU32 = AtomicU32::new(0);
            let file = std::env::temp_dir().join(format!(
                "switchyard-platform-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::write(&file, b"held open by the child as stdin\n").unwrap();
            let mut cmd = Command::new("sleep");
            cmd.arg("30")
                .stdin(File::open(&file).unwrap())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            tweak(&mut cmd);
            let child = cmd.spawn().unwrap();
            // spawn() can return before the kernel has finished the exec: for a moment
            // /proc/<pid>/cmdline and comm still show the test binary. Wait for `sleep 30`.
            let deadline = Instant::now() + Duration::from_secs(5);
            while native()
                .arguments(child.id())
                .and_then(|a| a.last().cloned())
                .as_deref()
                != Some("30")
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(5));
            }
            Sleeper { child, file }
        }

        fn pid(&self) -> u32 {
            self.child.id()
        }

        /// SIGKILL without reaping: the child becomes a zombie until drop.
        fn kill_only(&mut self) {
            self.child.kill().unwrap();
        }

        /// Kill and reap; returns the now-free pid.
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

    fn table() -> Vec<ProcInfo> {
        native().process_table().expect("process table")
    }

    #[test]
    fn this_process_is_alive_with_a_stable_start() {
        let p = native();
        let me = std::process::id();
        assert!(p.is_alive(me));
        let a = p.start_time(me).expect("own start time");
        let b = p.start_time(me).expect("own start time");
        assert_eq!(a, b, "start time must not drift between calls");
        let ms = a.epoch_ms.expect("epoch ms");
        assert!(ms <= now_ms(), "started in the future: {a:?}");
        assert!(ms > now_ms() - 3_600_000, "started over an hour ago: {a:?}");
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
    fn this_process_exe_and_cwd() {
        let p = native();
        let me = std::process::id();
        let exe = p.exe(me).expect("own exe");
        assert_eq!(canon(&exe.path), canon(&std::env::current_exe().unwrap()));
        assert!(!exe.deleted);
        let cwd = p.cwd(me).expect("own cwd");
        assert_eq!(canon(&cwd.path), canon(&std::env::current_dir().unwrap()));
        assert!(!cwd.deleted);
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
        let exe = p.exe(pid).expect("child exe");
        assert_eq!(exe.path.file_name().unwrap(), "sleep", "{exe:?}");
        let a = p.start_time(pid).expect("child start time");
        assert_eq!(p.start_time(pid), Some(a));
        let mine = p.start_time(me).unwrap();
        let (kid_ms, my_ms) = (a.epoch_ms.unwrap(), mine.epoch_ms.unwrap());
        assert!(kid_ms >= my_ms - 1000, "{a:?} before {mine:?}");
        assert!(kid_ms <= now_ms() + 1000, "{a:?}");
        if let (Some(kt), Some(mt)) = (a.ticks, mine.ticks) {
            assert!(kt >= mt);
        }
    }

    #[test]
    fn empty_argv0_round_trips() {
        use std::os::unix::process::CommandExt;
        let mut kid = Sleeper::spawn_with(|c| {
            c.arg0("");
        });
        let got = native().arguments(kid.pid());
        kid.kill_only();
        assert_eq!(got, Some(vec![String::new(), "30".to_string()]));
    }

    #[test]
    fn process_table_agrees_with_the_single_pid_calls() {
        let p = native();
        let me = std::process::id();
        let kid = Sleeper::spawn();
        let pid = kid.pid();
        let table = table();
        assert!(table.len() > 2, "table has {} rows", table.len());
        assert!(
            table.windows(2).all(|w| w[0].pid < w[1].pid),
            "table not sorted by pid, or has duplicates"
        );

        let mine = table.iter().find(|r| r.pid == me).expect("own row");
        assert_eq!(mine.start, p.start_time(me));
        assert_eq!(Some(mine.ppid), p.parent_pid(me));
        assert_eq!(Some(mine.args.clone()), p.arguments(me));
        assert_eq!(mine.exe, p.exe(me));
        assert_eq!(mine.cwd, p.cwd(me));

        let row = table.iter().find(|r| r.pid == pid).expect("child row");
        assert_eq!(row.ppid, me);
        assert_eq!(row.start, p.start_time(pid));
        assert!(row.start.is_some());
        assert_eq!(row.args, ["sleep", "30"]);
        assert_eq!(row.exe, p.exe(pid));
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(row.cwd.as_ref().map(|c| canon(&c.path)), Some(canon(&cwd)));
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
    fn a_zombie_is_alive_with_empty_argv_and_fds() {
        let p = native();
        let mut kid = Sleeper::spawn();
        let pid = kid.pid();
        kid.kill_only();
        // SIGKILL is asynchronous: wait for the zombie shape.
        let deadline = Instant::now() + Duration::from_secs(5);
        while p.arguments(pid) != Some(vec![]) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(p.is_alive(pid));
        assert_eq!(p.arguments(pid), Some(vec![]));
        assert_eq!(p.open_files(pid), Some(vec![]));
        assert_eq!(p.parent_pid(pid), Some(std::process::id()));
        assert!(p.start_time(pid).is_some());
        drop(kid);
    }

    #[test]
    fn a_reaped_child_is_gone() {
        let p = native();
        let pid = Sleeper::spawn().stop();
        assert!(!p.is_alive(pid));
        assert_eq!(p.start_time(pid), None);
        assert_eq!(p.parent_pid(pid), None);
        assert_eq!(p.arguments(pid), None);
        assert_eq!(p.exe(pid), None);
        assert_eq!(p.cwd(pid), None);
        assert_eq!(p.open_files(pid), None);
        assert!(table().iter().all(|r| r.pid != pid));
    }

    #[test]
    fn impossible_pids_are_not_alive() {
        let p = native();
        for pid in [0, u32::MAX, i32::MAX as u32] {
            assert!(!p.is_alive(pid), "{pid}");
            assert_eq!(p.start_time(pid), None, "{pid}");
            assert_eq!(p.arguments(pid), None, "{pid}");
            assert_eq!(p.exe(pid), None, "{pid}");
            assert_eq!(p.open_files(pid), None, "{pid}");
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
        let _ = p.exe(1);
        let _ = p.cwd(1);
        let _ = p.open_files(1);
        assert!(table().iter().any(|r| r.pid == 1));
    }

    #[test]
    fn host_name_is_the_first_label() {
        let h = host_name();
        assert!(!h.is_empty());
        assert!(!h.contains('.') && !h.contains('\0'), "{h:?}");
        assert_eq!(first_label(b"box.example.org"), "box");
        for empty in [&b""[..], b".local", b"."] {
            assert_eq!(first_label(empty), "localhost");
        }
    }

    #[test]
    fn trailing_empty_args_are_dropped() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            trim_trailing_empty(v(&["a", "", "b", "", ""])),
            v(&["a", "", "b"])
        );
        assert_eq!(trim_trailing_empty(v(&["", ""])), v(&[]));
    }
}
