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
//!
//! `process_table` reads argv, exe and cwd only for processes that may be agents (SY-17): see
//! [`AGENT_NAMES`].

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

// linux.rs is also compiled into the macOS test build so its code is type-checked and its pure
// `/proc` parsers are unit-tested on the Mac; its `/proc`-reading tests only run on Linux.
#[cfg(any(target_os = "linux", test))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod start;
pub mod watch;

pub use start::{Recorded, matches_recorded, recorded_matches, same_start};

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
///
/// `pid`, `ppid` and `start` are filled for every process. `args`, `exe` and `cwd` only for a
/// process that may be an agent (see [`AGENT_NAMES`]); every other row has empty `args` and no
/// `exe` or `cwd`, so read them with the single-pid calls if a non-agent process ever matters.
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

/// The executable names of the processes the providers inspect in the process table, the only
/// rows whose argv, exe and cwd [`Platform::process_table`] reads (SY-17: reading them for every
/// process cost about 20 ms a table on the Mac, most of it argv).
///
/// A row gets them when the kernel's short name for the process (macOS `p_comm`, the executable
/// file's name after symlinks; Linux `comm`, the name it was run by), its argv[0] basename or
/// (Linux) its executable's file name is one of these. argv[0] and the Linux executable are
/// looked at once per process (pid, start and name), the first time a table sees it, so a
/// process run under an agent's name through a symlink or `exec -a` is found too. What is not
/// seen: a process outside this list that rewrites its argv[0] to an agent's name after that
/// first look. Node and Bun are listed for that reason (a script's `process.title`).
///
/// What each caller matches, and so why a name is here:
/// - Claude desktop owner resolution (`claude_code::owner`): the main process, argv[0] ending
///   in `/Contents/MacOS/Claude` (macOS) or the executable `claude-desktop` (Linux). The ppid
///   walk up from a session's pid needs only `ppid`, which every row has.
/// - opencode `live()`: argv[0] basename `opencode` (`opencode.exe` is the npm package's image,
///   which `opencode` symlinks to; R1 opencode.md §4).
/// - agy `live()`: argv[0] basename `agy` (R1 agy.md §4).
///
/// A provider that matches another process lists its name in its manifest's `processes`
/// (`providers::registry`); the engine asks for the enabled providers' names plus `HOST_NAMES`
/// (`Platform::process_table_for`). This is that list for every first-party provider, which
/// `process_table` uses.
pub const AGENT_NAMES: &[&str] = &[
    "Claude",
    "claude-desktop",
    "opencode",
    "opencode.exe",
    "agy",
    "node",
    "bun",
];

/// Names the host always looks at, owned by no provider (plugin design §2): a script that sets
/// its `process.title` to an agent's name after the first look runs under one of these.
pub const HOST_NAMES: &[&str] = &["node", "bun"];

fn is_agent_name(name: &[u8], names: &[&str]) -> bool {
    names.iter().any(|n| n.as_bytes() == name)
}

/// Whether argv names an agent the way the callers read it: argv[0]'s file name (opencode and
/// agy, `Path::file_name`), or the file name ending the joined argv up to its first ` --` (the
/// desktop main rules of `claude_code::owner`, which also take a title-rewritten one-string
/// argv, and even `caffeinate …/Contents/MacOS/Claude`, as a main).
fn argv_names_agent(args: &[String], names: &[&str]) -> bool {
    let argv0 = args
        .first()
        .and_then(|a| Path::new(a).file_name())
        .is_some_and(|n| is_agent_name(n.as_encoded_bytes(), names));
    argv0 || {
        let joined = args.join(" ");
        let head = joined.split(" --").next().unwrap_or_default();
        is_agent_name(head.rsplit('/').next().unwrap_or(head).as_bytes(), names)
    }
}

/// A process as the cheap pass of `process_table` sees it.
#[derive(Clone)]
struct Glance {
    pid: u32,
    /// The start, as a number that differs when the pid is reused (macOS µs, Linux ticks).
    start: u64,
    /// The kernel's short name (macOS `p_comm`, Linux `comm`).
    name: Vec<u8>,
}

/// First looks at processes whose own name isn't an agent's, by (pid, start, name), sorted by
/// pid: whether their argv (or the Linux executable) named one. `None`: argv couldn't be read
/// (another user's process, a zombie, or one caught mid-exec, whose argv reads empty for a
/// moment), so the next table looks once more before taking that as "no". A new key comes with
/// every new process and every exec (the name changes with the executable); processes gone
/// from the latest table are dropped. The looks hold for the names they were taken against: a
/// table asked for other names (a provider enabled or disabled) starts them again, so a provider
/// enabled while its agent runs matches it at the next table (plugin design §5).
static FIRST_LOOKS: Mutex<(Vec<String>, Looks)> = Mutex::new((Vec::new(), Vec::new()));

type Looks = Vec<(u32, u64, Vec<u8>, Option<bool>)>;

/// Which of `glances` (sorted by pid) get argv, exe and cwd read (see [`AGENT_NAMES`]).
/// `first_look(i)` reads whether `glances[i]` runs under an agent's name (`None`: unreadable);
/// it is called only for a process not seen before, or seen once unreadable.
fn wanted(
    glances: Vec<Glance>,
    names: &[&str],
    first_look: impl FnMut(usize) -> Option<bool>,
) -> Vec<bool> {
    let mut guard = FIRST_LOOKS.lock().unwrap_or_else(PoisonError::into_inner);
    wanted_for(&mut guard, glances, names, first_look)
}

/// `wanted` over `state` (`FIRST_LOOKS`): the names the looks were taken against, and the looks.
fn wanted_for(
    state: &mut (Vec<String>, Looks),
    glances: Vec<Glance>,
    names: &[&str],
    first_look: impl FnMut(usize) -> Option<bool>,
) -> Vec<bool> {
    let (seen_for, looks) = state;
    if seen_for
        .iter()
        .map(String::as_str)
        .ne(names.iter().copied())
    {
        *seen_for = names.iter().map(|n| (*n).to_owned()).collect();
        looks.clear();
    }
    wanted_in(looks, glances, names, first_look)
}

fn wanted_in(
    looks: &mut Looks,
    glances: Vec<Glance>,
    names: &[&str],
    mut first_look: impl FnMut(usize) -> Option<bool>,
) -> Vec<bool> {
    let mut before = std::mem::take(looks).into_iter().peekable();
    let mut out = Vec::with_capacity(glances.len());
    for (i, g) in glances.into_iter().enumerate() {
        if is_agent_name(&g.name, names) {
            out.push(true);
            continue;
        }
        while before.next_if(|b| b.0 < g.pid).is_some() {}
        let seen = before
            .next_if(|b| b.0 == g.pid && b.1 == g.start && b.2 == g.name)
            .map(|b| b.3);
        let look = match seen {
            Some(Some(agent)) => Some(agent),
            // Unreadable twice, a table apart: not an agent.
            Some(None) => Some(first_look(i).unwrap_or(false)),
            None => first_look(i),
        };
        looks.push((g.pid, g.start, g.name, look));
        out.push(look.unwrap_or(false));
    }
    out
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
    ///
    /// argv, exe and cwd are read only for processes that may be agents ([`AGENT_NAMES`]); the
    /// other rows have empty `args` and no `exe` or `cwd`.
    fn process_table(&self) -> Option<Vec<ProcInfo>>;
    /// `process_table`, reading argv, exe and cwd only for processes under one of `names` (the
    /// enabled providers' `processes` and `HOST_NAMES`). A platform that doesn't filter (a test
    /// fake) answers `process_table`.
    fn process_table_for(&self, names: &[&str]) -> Option<Vec<ProcInfo>> {
        let _ = names;
        self.process_table()
    }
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

/// Helpers for SY-17's equivalence checks (`process_table` against a full read), shared with
/// the providers' tests.
#[cfg(test)]
pub(crate) mod testing {
    use super::{Platform, ProcInfo, native};
    use std::os::unix::process::CommandExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    /// `sleep 30` processes posing as agents; killed, reaped and their files removed on drop.
    ///
    /// - opencode: a `sleep` copy named `opencode` (found by its own name), and `sleep` run as
    ///   `opencode` (argv[0], found on its first look);
    /// - agy: `sleep` run as `agy`;
    /// - the desktop main, macOS: a `sleep` copy at `Fake.app/Contents/MacOS/Claude` run with
    ///   `-- 30`, and `sleep -- 30` run as that path; Linux: a `sleep` copy named
    ///   `claude-desktop`, and the same run through a symlink `claude` (so its name is `claude`
    ///   and only the executable says `claude-desktop`); on both, `sh -c 'read x' <main path>`
    ///   (bash on macOS), which the macOS owner rule also takes for a main (the joined argv ends
    ///   in the main's path).
    pub(crate) struct Fakes {
        kids: Vec<Child>,
        dir: PathBuf,
    }

    impl Fakes {
        pub(crate) fn spawn() -> Fakes {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "switchyard-fake-agents-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let mut f = Fakes {
                kids: Vec::new(),
                dir,
            };
            std::fs::create_dir_all(&f.dir).unwrap();
            let sleep = ["/bin/sleep", "/usr/bin/sleep"]
                .into_iter()
                .map(PathBuf::from)
                .find(|p| p.exists())
                .expect("sleep binary");
            let opencode = f.copy(&sleep, "opencode");
            f.run(Command::new(&opencode).arg("30"));
            f.run(Command::new(&sleep).arg0("opencode").arg("30"));
            f.run(Command::new(&sleep).arg0("agy").arg("30"));
            if cfg!(target_os = "linux") {
                let main = f.copy(&sleep, "claude-desktop");
                f.run(Command::new(&main).arg("30"));
                let link = f.dir.join("claude");
                std::os::unix::fs::symlink(&main, &link).unwrap();
                f.run(Command::new(&link).arg("30"));
            } else {
                let main = f.copy(&sleep, "Fake.app/Contents/MacOS/Claude");
                f.run(Command::new(&main).args(["--", "30"]));
                f.run(Command::new(&sleep).arg0(&main).args(["--", "30"]));
            }
            let main = f.dir.join("Fake.app/Contents/MacOS/Claude");
            // macOS `/bin/sh` is a shim that execs bash after our wait has seen it: run bash.
            let sh = if cfg!(target_os = "linux") {
                "/bin/sh"
            } else {
                "/bin/bash"
            };
            f.run(Command::new(sh).args(["-c", "read x"]).arg(&main));
            f
        }

        pub(crate) fn pids(&self) -> Vec<u32> {
            self.kids.iter().map(Child::id).collect()
        }

        fn copy(&self, from: &Path, rel: &str) -> PathBuf {
            let to = self.dir.join(rel);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::copy(from, &to).unwrap();
            // macOS kills a copied Apple binary at exec unless the copy is re-signed (ad hoc).
            if cfg!(target_os = "macos") {
                let signed = Command::new("codesign")
                    .args(["-s", "-", "-f"])
                    .arg(&to)
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .expect("codesign");
                assert!(signed.success(), "codesign {to:?}");
            }
            to
        }

        fn run(&mut self, cmd: &mut Command) {
            // stdin a pipe that stays open, for `read`.
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            // Exec of a just-written binary can hit ETXTBSY while another test thread's fork
            // still holds the copy's write fd; retry briefly.
            let child = (0..50)
                .find_map(|_| match cmd.spawn() {
                    Err(e) if e.raw_os_error() == Some(libc::ETXTBSY) => {
                        std::thread::sleep(Duration::from_millis(20));
                        None
                    }
                    r => Some(r.expect("spawn a fake agent")),
                })
                .expect("spawn kept failing with ETXTBSY");
            let pid = child.id();
            self.kids.push(child);
            let last = cmd
                .get_args()
                .last()
                .map(|a| a.to_string_lossy().into_owned());
            // Wait for the exec, so tables show the fake rather than the forked test binary.
            let deadline = Instant::now() + Duration::from_secs(5);
            while native().arguments(pid).and_then(|a| a.last().cloned()) != last
                && Instant::now() < deadline
            {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl Drop for Fakes {
        fn drop(&mut self) {
            for k in &mut self.kids {
                let _ = k.kill();
                let _ = k.wait();
            }
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// A process table, and the same rows with argv, exe and cwd read for every process through
    /// the single-pid calls (what `process_table` returned before SY-17: the same reads). Only
    /// processes that a second table read shows unchanged are kept in both, so a process that
    /// starts, exits, execs or moves meanwhile can't fail a comparison.
    pub(crate) fn cheap_and_full() -> (Vec<ProcInfo>, Vec<ProcInfo>) {
        let p = native();
        let cheap = p.process_table().expect("process table");
        let full: Vec<ProcInfo> = cheap
            .iter()
            .map(|r| ProcInfo {
                args: p.arguments(r.pid).unwrap_or_default(),
                exe: p.exe(r.pid),
                cwd: p.cwd(r.pid),
                ..r.clone()
            })
            .collect();
        let again = p.process_table().expect("process table");
        let steady = |r: &ProcInfo| {
            again
                .binary_search_by_key(&r.pid, |a| a.pid)
                .is_ok_and(|i| again[i] == *r)
        };
        cheap
            .into_iter()
            .zip(full)
            .filter(|(c, _)| steady(c))
            .unzip()
    }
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
        use std::os::unix::process::CommandExt;
        let p = native();
        let me = std::process::id();
        // `sleep` run as `agy`: an agent's row, argv, exe and cwd read (by argv[0], its first
        // look). The test binary itself is not an agent.
        let kid = Sleeper::spawn_with(|c| {
            c.arg0("agy");
        });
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
        assert!(mine.args.is_empty() && mine.exe.is_none() && mine.cwd.is_none());

        let row = table.iter().find(|r| r.pid == pid).expect("child row");
        assert_eq!(row.ppid, me);
        assert_eq!(row.start, p.start_time(pid));
        assert!(row.start.is_some());
        assert_eq!(row.args, ["agy", "30"]);
        assert_eq!(Some(row.args.clone()), p.arguments(pid));
        assert_eq!(row.exe, p.exe(pid));
        assert!(row.exe.is_some());
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(row.cwd.as_ref().map(|c| canon(&c.path)), Some(canon(&cwd)));
    }

    /// SY-17's equivalence check: against a full read (argv, exe and cwd of every process, as
    /// `process_table` did before), every row is either identical or a non-agent's row with the
    /// three left out. Covers the real processes on this machine and fake agents run both
    /// under an agent's file name and under another file name with an agent's argv[0].
    #[test]
    fn process_table_matches_a_full_read_for_every_agent() {
        let fakes = testing::Fakes::spawn();
        let control = Sleeper::spawn();
        let (cheap, full) = testing::cheap_and_full();
        assert_eq!(cheap.len(), full.len());
        let mut agents = 0;
        for (c, f) in cheap.iter().zip(&full) {
            let agent = argv_names_agent(&f.args, AGENT_NAMES)
                || f.exe
                    .as_ref()
                    .and_then(|e| e.path.file_name())
                    .is_some_and(|n| is_agent_name(n.as_encoded_bytes(), AGENT_NAMES));
            if agent {
                agents += 1;
                assert_eq!(c, f, "an agent's row differs from the full read");
            } else if c != f {
                let stripped = ProcInfo {
                    args: Vec::new(),
                    exe: None,
                    cwd: None,
                    ..f.clone()
                };
                assert_eq!(
                    c, &stripped,
                    "pid {}: neither the full row nor stripped",
                    f.pid
                );
            }
        }
        for pid in fakes.pids() {
            let c = cheap.iter().find(|r| r.pid == pid).expect("fake's row");
            assert!(
                !c.args.is_empty() && c.exe.is_some() && c.cwd.is_some(),
                "{c:?}"
            );
        }
        assert!(agents >= fakes.pids().len());
        let c = cheap.iter().find(|r| r.pid == control.pid()).unwrap();
        assert!(
            c.args.is_empty() && c.exe.is_none(),
            "a non-agent's argv was read"
        );
    }

    #[test]
    fn agent_names_and_argv0() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        for yes in [
            &["opencode", "-s", "x"][..],
            &["/usr/local/bin/opencode"],
            &["/a/node_modules/opencode-ai/bin/opencode.exe"],
            &["agy", "--conversation=x"],
            &["/Applications/Claude.app/Contents/MacOS/Claude"],
            &["/usr/lib/claude-desktop/claude-desktop --enable-features=x"],
            &["node", "/x/cli.js"],
            &["/a/opencode/."],
            // The owner rules read the joined argv up to its first ` --`.
            &[
                "caffeinate",
                "-i",
                "/Applications/Claude.app/Contents/MacOS/Claude",
            ],
            &["sudo", "/usr/bin/claude-desktop", "--x"],
        ] {
            assert!(argv_names_agent(&v(yes), AGENT_NAMES), "{yes:?}");
        }
        for no in [
            &[][..],
            &[""],
            &["sleep", "opencode"],
            &[
                "/Applications/Claude.app/Contents/Frameworks/Claude Helper.app/Contents/MacOS/Claude Helper",
            ],
            &["python3", "opencode-mcp-server"],
            &["claude"],
            &["sudo", "/usr/bin/claude-desktop", "x", "--y"],
        ] {
            assert!(!argv_names_agent(&v(no), AGENT_NAMES), "{no:?}");
        }
    }

    #[test]
    fn first_looks_are_kept_per_process_and_dropped_with_it() {
        let g = |pid, start, name: &str| Glance {
            pid,
            start,
            name: name.as_bytes().to_vec(),
        };
        let mut looks = Looks::new();
        let mut run = |glances: &[Glance], answer: Option<bool>| {
            let mut looked = Vec::new();
            let got = wanted_in(&mut looks, glances.to_vec(), AGENT_NAMES, |i| {
                looked.push(glances[i].pid);
                answer
            });
            (got, looked)
        };
        let t1 = [g(1, 1, "opencode"), g(2, 1, "sh"), g(3, 1, "x")];
        // An agent's own name needs no look.
        assert_eq!(run(&t1, Some(true)), (vec![true, true, true], vec![2, 3]));
        // Seen before: the verdicts are kept, no new look.
        assert_eq!(run(&t1, Some(false)), (vec![true, true, true], vec![]));
        // A new start (pid reused) or a new name (exec) is a new process; pid 3 is gone.
        let t2 = [g(2, 2, "sh"), g(4, 1, "y")];
        assert_eq!(run(&t2, Some(false)), (vec![false, false], vec![2, 4]));
        let t3 = [g(2, 2, "zsh"), g(3, 1, "x")];
        assert_eq!(run(&t3, None), (vec![false, false], vec![2, 3]));
        // Unreadable: looked at once more, the next table.
        assert_eq!(run(&t3, Some(true)), (vec![true, true], vec![2, 3]));
        // Unreadable twice: "no" is kept.
        let t4 = [g(2, 2, "zsh"), g(5, 1, "kthread")];
        assert_eq!(run(&t4, None), (vec![true, false], vec![5]));
        assert_eq!(run(&t4, None), (vec![true, false], vec![5]));
        assert_eq!(run(&t4, Some(true)), (vec![true, false], vec![]));
        assert_eq!(looks.len(), 2, "only the latest table's processes are kept");
    }

    #[test]
    fn other_names_start_the_first_looks_again() {
        let glances = || {
            vec![Glance {
                pid: 7,
                start: 1,
                name: b"x".to_vec(),
            }]
        };
        let mut state = (Vec::new(), Looks::new());
        let mut looked = 0;
        let mut run = |names: &[&str], answer: bool| {
            wanted_for(&mut state, glances(), names, |_| {
                looked += 1;
                Some(answer)
            })
        };
        // Not an agent while opencode is off; looked at again once it is on.
        assert_eq!(run(&["agy"], false), vec![false]);
        assert_eq!(run(&["agy"], true), vec![false]);
        assert_eq!(run(&["agy", "opencode"], true), vec![true]);
        assert_eq!(looked, 2);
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

    /// SY-17's measurement: the median of 51 `process_table` reads after one warm-up read, and
    /// that first read. Run in release: `cargo test -p switchyard-core --release --lib
    /// process_table_read_cost -- --ignored --nocapture`. Counts and timings only.
    #[test]
    #[ignore = "a measurement, not a check"]
    fn process_table_read_cost() {
        let p = native();
        let t = Instant::now();
        let table = p.process_table().expect("process table");
        let rows = table.len();
        let read = table
            .iter()
            .filter(|r| r.exe.is_some() || !r.args.is_empty())
            .count();
        let first = t.elapsed();
        let mut ms: Vec<f64> = (0..51)
            .map(|_| {
                let t = Instant::now();
                p.process_table().expect("process table");
                t.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        ms.sort_by(f64::total_cmp);
        eprintln!(
            "process_table: {rows} rows ({read} with argv or exe); first read {:.2} ms; median of 51 {:.2} ms (min {:.2}, \
             max {:.2})",
            first.as_secs_f64() * 1000.0,
            ms[25],
            ms[0],
            ms[50]
        );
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
