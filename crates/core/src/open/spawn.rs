//! Starting the programs Open needs (claude-open, `xdg-open`, `open`, a terminal, the login shell
//! that finds an agent), behind `Spawner` so the routing tests never start anything.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt as _;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Bytes of stdout or stderr kept per stream; the rest is read and dropped.
pub const OUTPUT_CAP: usize = 64 * 1024;

/// How long to wait, after the program exited, for output still in its pipes (a grandchild that
/// inherited them may keep them open for as long as it runs).
const DRAIN_GRACE: Duration = Duration::from_millis(200);

/// A program to start: an absolute path or a name looked up on PATH, its arguments, and variables
/// added to the inherited environment. It inherits Switchyard's working directory and gets no
/// stdin unless `current_dir` and `stdin_file` say otherwise (summary runs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
    /// The working directory to start it in.
    pub cwd: Option<PathBuf>,
    /// A file it reads as its stdin (opened read-only when it starts).
    pub stdin: Option<PathBuf>,
    /// With `OnTimeout::Kill`: end its process group however the run ends, an exit too, so
    /// nothing left in that group outlives it (summary runs). A process that leaves the group
    /// (`setsid`, `setpgid`) is out of reach.
    pub kill_group: bool,
}

impl Cmd {
    pub fn new(program: impl AsRef<OsStr>) -> Cmd {
        Cmd {
            program: program.as_ref().to_owned(),
            args: Vec::new(),
            env: Vec::new(),
            cwd: None,
            stdin: None,
            kill_group: false,
        }
    }

    /// Kill its process group when the run ends, however it ends (`kill_group`).
    pub fn kill_group_at_end(mut self) -> Cmd {
        self.kill_group = true;
        self
    }

    pub fn current_dir(mut self, dir: impl Into<PathBuf>) -> Cmd {
        self.cwd = Some(dir.into());
        self
    }

    pub fn stdin_file(mut self, file: impl Into<PathBuf>) -> Cmd {
        self.stdin = Some(file.into());
        self
    }

    pub fn arg(mut self, a: impl AsRef<OsStr>) -> Cmd {
        self.args.push(a.as_ref().to_owned());
        self
    }

    pub fn env(mut self, k: impl AsRef<OsStr>, v: impl AsRef<OsStr>) -> Cmd {
        self.env
            .push((k.as_ref().to_owned(), v.as_ref().to_owned()));
        self
    }

    /// The program and arguments as one line, for logs and test messages.
    pub fn display(&self) -> String {
        std::iter::once(&self.program)
            .chain(&self.args)
            .map(|a| a.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// What to do with a program still running when the wait is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnTimeout {
    /// Kill it (claude-open, the login shell): the answer is "it timed out".
    Kill,
    /// Leave it running, reaped in the background (a terminal or opener that stays in the
    /// foreground): the answer is "still running", which counts as started.
    Leave,
}

/// How a program ended, as far as the wait could tell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    /// It exited: its exit code (`None` when a signal ended it) and what it printed (each stream
    /// clipped to 64 KiB).
    Exited {
        code: Option<i32>,
        stdout: Vec<u8>,
        stderr: Vec<u8>,
    },
    /// Still running when the wait ended: killed (`OnTimeout::Kill`) or left running.
    TimedOut,
}

impl Ran {
    /// An exit with `code` and no output (tests).
    pub fn code(code: i32) -> Ran {
        Ran::Exited {
            code: Some(code),
            stdout: Vec::new(),
            stderr: Vec::new(),
        }
    }
}

/// Starts programs. `SystemSpawner` really does; tests pass a fake that records the `Cmd`s.
pub trait Spawner: Send + Sync {
    /// Start `cmd` with stdin closed (or reading its `stdin` file) and wait up to `wait` for it to
    /// exit. An `Err` means it could
    /// not be started (not found, not executable).
    fn run(&self, cmd: &Cmd, wait: Duration, on_timeout: OnTimeout) -> io::Result<Ran>;
}

/// `Spawner` over `std::process`. Each child gets its own process group, so a signal meant for
/// Switchyard's group (Ctrl-C on a dev build) doesn't reach a terminal it opened.
pub struct SystemSpawner;

impl Spawner for SystemSpawner {
    /// With `OnTimeout::Kill` stdout and stderr are pipes, and a timeout kills the child's whole
    /// process group. With `OnTimeout::Leave` the child may outlive Switchyard (a terminal that
    /// stays in the foreground), so it is never tied to Switchyard's pipes: stdout goes to
    /// /dev/null and stderr to an unlinked temp file, read back if it exits within the wait.
    fn run(&self, cmd: &Cmd, wait: Duration, on_timeout: OnTimeout) -> io::Result<Ran> {
        let mut command = Command::new(&cmd.program);
        let stdin = match &cmd.stdin {
            Some(file) => Stdio::from(std::fs::File::open(file)?),
            None => Stdio::null(),
        };
        command
            .args(&cmd.args)
            .envs(cmd.env.iter().map(|(k, v)| (k, v)))
            .stdin(stdin)
            .process_group(0);
        if let Some(dir) = &cmd.cwd {
            command.current_dir(dir);
        }
        let mut err_file = None;
        match on_timeout {
            OnTimeout::Kill => {
                command.stdout(Stdio::piped()).stderr(Stdio::piped());
            }
            OnTimeout::Leave => {
                let f = unlinked_file()?;
                command
                    .stdout(Stdio::null())
                    .stderr(Stdio::from(f.try_clone()?));
                err_file = Some(f);
            }
        }
        let mut child = command.spawn()?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let deadline = Instant::now() + wait;
        let kill_group = cmd.kill_group && on_timeout == OnTimeout::Kill;
        let exited = loop {
            let done = if kill_group {
                exited_then_group_killed(&mut child)
            } else {
                child.try_wait()
            };
            match done {
                Ok(Some(status)) => break Some(status),
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                // Timed out, or the wait failed: treated as still running.
                Ok(None) | Err(_) => break None,
            }
        };
        if let Some(status) = exited {
            let stderr = match err_file {
                Some(mut f) => read_back(&mut f),
                None => stderr.collect(),
            };
            return Ok(Ran::Exited {
                code: status.code(),
                stdout: stdout.collect(),
                stderr,
            });
        }
        match on_timeout {
            OnTimeout::Kill => {
                if let Ok(pid) = libc::pid_t::try_from(child.id()) {
                    // SAFETY: killpg has no memory preconditions; the group is the child's own
                    // (`process_group(0)`), so nothing outside it is signalled.
                    unsafe { libc::killpg(pid, libc::SIGKILL) };
                }
                let _ = child.kill();
                let _ = child.wait();
            }
            OnTimeout::Leave => reap(child),
        }
        Ok(Ran::TimedOut)
    }
}

/// How long what is left of a run's process group gets after SIGTERM, once the program itself
/// has exited, before SIGKILL.
const GROUP_TERM_GRACE: Duration = Duration::from_millis(2000);

/// The child's exit status once it has exited, after the rest of its process group was ended:
/// the exit is seen without reaping the child (`waitid` with `WNOWAIT`, retried on `EINTR`), so
/// its pid, which is the group's id, can't be reused before the SIGTERM; then it is reaped, and
/// whatever is still in the group gets `GROUP_TERM_GRACE`, then SIGKILL. Only the group: a
/// process that left it (`setsid`, `setpgid`) is not reached. Should `waitid` fail otherwise, the
/// child is reaped with `try_wait` and the group still ended (it can't have been reused while a
/// member lives). `None` while it runs.
fn exited_then_group_killed(child: &mut Child) -> io::Result<Option<std::process::ExitStatus>> {
    let pid: libc::id_t = child.id();
    let group = libc::pid_t::try_from(pid).ok();
    // SAFETY: an all-zero siginfo_t is a valid value for waitid to fill in.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let r = loop {
        // SAFETY: `info` is a valid, writable siginfo_t; WNOWAIT leaves the child to be reaped
        // below.
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        if r != 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
            continue;
        }
        break r;
    };
    if r != 0 {
        let status = child.try_wait()?;
        if status.is_some()
            && let Some(g) = group
        {
            end_group(g, false);
        }
        return Ok(status);
    }
    // SAFETY: waitid filled `info`; si_pid is 0 when the child hasn't exited (WNOHANG).
    if unsafe { info.si_pid() } == 0 {
        return Ok(None);
    }
    if let Some(g) = group {
        // SAFETY: killpg has no memory preconditions; the group is the child's own
        // (`process_group(0)`), and the unreaped child keeps its id from being reused.
        unsafe { libc::killpg(g, libc::SIGTERM) };
    }
    let status = child.wait()?;
    if let Some(g) = group {
        end_group(g, true);
    }
    Ok(Some(status))
}

/// End what is left of process group `group` once its leader is reaped: SIGTERM (unless `termed`
/// already), up to `GROUP_TERM_GRACE` for it to empty, then SIGKILL.
fn end_group(group: libc::pid_t, termed: bool) {
    // SAFETY: killpg has no memory preconditions; the group is a run's own, and its id isn't
    // reused while any member lives.
    if !termed && unsafe { libc::killpg(group, libc::SIGTERM) } != 0 {
        return;
    }
    let deadline = Instant::now() + GROUP_TERM_GRACE;
    // SAFETY: as above; signal 0 only checks that a member is left.
    while unsafe { libc::killpg(group, 0) } == 0 {
        if Instant::now() >= deadline {
            // SAFETY: as above.
            unsafe { libc::killpg(group, libc::SIGKILL) };
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A new temp file, already unlinked: only the open handles reach it. `mkstemp` picks an
/// unpredictable name and creates it exclusively (0600), trying other names on a clash, so
/// another user of a shared temp dir can neither guess the name in advance nor block it.
fn unlinked_file() -> io::Result<std::fs::File> {
    use std::os::fd::FromRawFd as _;
    use std::os::unix::ffi::OsStrExt as _;
    let template = std::env::temp_dir().join(".switchyard-stderr-XXXXXXXXXX");
    let mut buf = template.as_os_str().as_bytes().to_vec();
    if buf.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the temp dir's path holds a NUL byte",
        ));
    }
    buf.push(0);
    // SAFETY: `buf` is a writable NUL-terminated template ending in X's, as mkstemp requires; it
    // only rewrites the X's in place.
    let fd = unsafe { libc::mkstemp(buf.as_mut_ptr().cast()) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: mkstemp returned a new descriptor that nothing else owns.
    let f = unsafe { std::fs::File::from_raw_fd(fd) };
    buf.pop();
    std::fs::remove_file(std::ffi::OsStr::from_bytes(&buf))?;
    Ok(f)
}

/// The first `OUTPUT_CAP` bytes of `f`, from its start.
fn read_back(f: &mut std::fs::File) -> Vec<u8> {
    use std::io::{Seek as _, SeekFrom};
    let mut out = Vec::new();
    if f.seek(SeekFrom::Start(0)).is_ok() {
        let _ = f.by_ref().take(OUTPUT_CAP as u64).read_to_end(&mut out);
    }
    out
}

/// Wait for a child left running, on its own thread, so it doesn't stay a zombie.
fn reap(mut child: Child) {
    let spawned = std::thread::Builder::new()
        .name("switchyard-reap".into())
        .spawn(move || {
            let _ = child.wait();
        });
    // No thread: the child stays a zombie until Switchyard exits, which harms nothing else.
    drop(spawned);
}

/// How often a drain thread looks at its stop flag while the pipe has nothing to read.
const DRAIN_POLL_MS: libc::c_int = 20;

/// A pipe read on its own thread, keeping the first `OUTPUT_CAP` bytes, until it closes or the
/// `Drain` is collected or dropped. A grandchild that inherited the pipe (a daemon a login
/// profile starts) may hold it open for as long as it runs; the thread doesn't wait for that: it
/// stops, and closes its end, once the run is over.
struct Drain {
    shared: Arc<DrainState>,
}

#[derive(Default)]
struct DrainState {
    /// What was read, and whether the reading is over (the pipe closed, failed, or was stopped).
    buf: Mutex<(Vec<u8>, bool)>,
    stop: AtomicBool,
}

fn drain<P: Read + AsRawFd + Send + 'static>(pipe: Option<P>) -> Drain {
    let shared = Arc::new(DrainState::default());
    let Some(mut pipe) = pipe else {
        shared.buf.lock().unwrap_or_else(|p| p.into_inner()).1 = true;
        return Drain { shared };
    };
    let state = Arc::clone(&shared);
    let spawned = std::thread::Builder::new()
        .name("switchyard-pipe".into())
        .spawn(move || {
            let mut chunk = [0u8; 8192];
            while !state.stop.load(Ordering::Relaxed) {
                let mut fds = libc::pollfd {
                    fd: pipe.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                };
                // SAFETY: one valid pollfd, for a descriptor this thread owns.
                let ready = unsafe { libc::poll(&mut fds, 1, DRAIN_POLL_MS) };
                if ready < 0 {
                    if io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                        continue;
                    }
                    // poll itself failed: stop rather than risk a read that blocks.
                    break;
                }
                if ready == 0 {
                    continue;
                }
                // Readable, closed (POLLHUP) or failed: the read says which, without blocking.
                match pipe.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let mut b = state.buf.lock().unwrap_or_else(|p| p.into_inner());
                        let room = OUTPUT_CAP.saturating_sub(b.0.len());
                        b.0.extend_from_slice(&chunk[..n.min(room)]);
                    }
                }
            }
            state.buf.lock().unwrap_or_else(|p| p.into_inner()).1 = true;
            // `pipe` is dropped here: the read end closes.
        });
    if spawned.is_err() {
        shared.buf.lock().unwrap_or_else(|p| p.into_inner()).1 = true;
    }
    Drain { shared }
}

impl Drain {
    /// What was read, once the pipe closed or `DRAIN_GRACE` passed; the thread then stops.
    fn collect(self) -> Vec<u8> {
        let deadline = Instant::now() + DRAIN_GRACE;
        loop {
            {
                let b = self.shared.buf.lock().unwrap_or_else(|p| p.into_inner());
                if b.1 || Instant::now() >= deadline {
                    return b.0.clone();
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Drain {
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `/bin/sh -c <script>`: harmless programs only, never an opener or a terminal.
    fn sh(script: &str) -> Cmd {
        Cmd::new("/bin/sh").arg("-c").arg(script)
    }

    #[test]
    fn exit_code_and_output_come_back() {
        let r = SystemSpawner
            .run(
                &sh("printf out; printf err >&2; exit 3"),
                Duration::from_secs(10),
                OnTimeout::Kill,
            )
            .unwrap();
        assert_eq!(
            r,
            Ran::Exited {
                code: Some(3),
                stdout: b"out".to_vec(),
                stderr: b"err".to_vec()
            }
        );
    }

    #[test]
    fn env_is_added_and_stdin_is_closed() {
        let cmd = sh("read x; printf '%s:%s' \"$SY_TEST\" \"$x\"").env("SY_TEST", "1");
        let r = SystemSpawner
            .run(&cmd, Duration::from_secs(10), OnTimeout::Kill)
            .unwrap();
        let Ran::Exited { stdout, .. } = r else {
            panic!("{r:?}")
        };
        assert_eq!(stdout, b"1:");
    }

    /// How long the tests' background `sleep`s run: far longer than `gone` waits, so one that
    /// survives is still there when the wait ends.
    const BACKGROUND_SLEEP: &str = "sleep 300";

    /// Whether `pid` is gone, waiting up to 60 s (an orphan killed is reaped by init; a SIGKILL
    /// waits for an `execve` that may stall for seconds, SY-36). One still there is killed with
    /// the rest of its process group, so a failing test leaves nothing running.
    fn gone(pid: libc::pid_t) -> bool {
        let deadline = Instant::now() + Duration::from_secs(60);
        while Instant::now() < deadline {
            // SAFETY: signal 0 only checks that the process exists.
            if unsafe { libc::kill(pid, 0) } != 0 {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        // SAFETY: getpgid/getpgrp have no memory preconditions; the group is the one a run gave
        // the sleep (`process_group(0)`), never the test's own, and holds only what the test started.
        unsafe {
            let group = libc::getpgid(pid);
            if group > 0 && group != libc::getpgrp() {
                libc::killpg(group, libc::SIGKILL);
            }
            libc::kill(pid, libc::SIGKILL);
        }
        false
    }

    /// Waits tried in turn by `time_out_after_pid_file`. On a busy Mac starting `/bin/sh` alone
    /// sometimes takes 3–5 s (SY-36), so one short wait can end before the script has done
    /// anything. The longest stays well under `BACKGROUND_SLEEP`, so it still ends in a timeout.
    const PID_FILE_WAITS: [Duration; 4] = [
        Duration::from_millis(300),
        Duration::from_secs(2),
        Duration::from_secs(10),
        Duration::from_secs(20),
    ];

    /// Runs `cmd`, a script that writes a background job's pid to `pid_file` and then keeps
    /// running, until it times out (`OnTimeout::Kill`) after writing it: each wait in
    /// `PID_FILE_WAITS` in turn, and returns the pid it wrote. A run killed before then started
    /// nothing outside its group, so trying again leaves nothing behind.
    fn time_out_after_pid_file(cmd: &Cmd, pid_file: &std::path::Path) -> libc::pid_t {
        for wait in PID_FILE_WAITS {
            let _ = std::fs::remove_file(pid_file);
            let r = SystemSpawner.run(cmd, wait, OnTimeout::Kill).unwrap();
            assert_eq!(r, Ran::TimedOut);
            // Missing, or empty when the kill came between `>` and the write.
            let written = std::fs::read_to_string(pid_file).ok();
            if let Some(pid) = written.and_then(|p| p.trim().parse().ok()) {
                return pid;
            }
        }
        panic!("{} never wrote {}", cmd.display(), pid_file.display());
    }

    #[test]
    fn a_kill_group_run_leaves_nothing_running_after_an_exit_or_a_timeout() {
        let dir = std::env::temp_dir().join(format!("switchyard-group-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pid_file = dir.join("pid");
        let background = format!(
            "{BACKGROUND_SLEEP} </dev/null >/dev/null 2>&1 & echo $! > '{}'",
            pid_file.display()
        );
        let bg_pid = || -> libc::pid_t {
            std::fs::read_to_string(&pid_file)
                .unwrap()
                .trim()
                .parse()
                .unwrap()
        };
        // An exit returns at once, so the wait is long: a slow start must not make it a timeout.
        let exit_wait = Duration::from_secs(60);
        for (tag, code) in [("exit 0", 0), ("exit 3", 3)] {
            let _ = std::fs::remove_file(&pid_file);
            let r = SystemSpawner
                .run(
                    &sh(&format!("{background}; {tag}")).kill_group_at_end(),
                    exit_wait,
                    OnTimeout::Kill,
                )
                .unwrap();
            assert!(
                matches!(r, Ran::Exited { code: Some(c), .. } if c == code),
                "{tag}: {r:?}"
            );
            assert!(gone(bg_pid()), "{tag}: the background sleep still runs");
        }
        let pid = time_out_after_pid_file(
            &sh(&format!("{background}; {BACKGROUND_SLEEP}")).kill_group_at_end(),
            &pid_file,
        );
        assert!(gone(pid), "timeout: the background sleep still runs");
        // Without it, an exit leaves the background job running (as Open's calls expect).
        let _ = std::fs::remove_file(&pid_file);
        let r = SystemSpawner
            .run(
                &sh(&format!("{background}; exit 0")),
                exit_wait,
                OnTimeout::Kill,
            )
            .unwrap();
        assert!(matches!(r, Ran::Exited { .. }));
        let pid = bg_pid();
        // SAFETY: signal 0 only checks that the process exists.
        assert_eq!(unsafe { libc::kill(pid, 0) }, 0);
        // SAFETY: the sleep this test started.
        unsafe { libc::kill(pid, libc::SIGKILL) };
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn stdin_can_come_from_a_file_and_the_cwd_can_be_set() {
        let dir = std::env::temp_dir().join(format!("switchyard-stdin-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let input = dir.join("in.txt");
        std::fs::write(&input, "from the file").unwrap();
        let cmd = sh("printf '%s|' \"$(pwd -P)\"; cat")
            .current_dir(&dir)
            .stdin_file(&input);
        let r = SystemSpawner
            .run(&cmd, Duration::from_secs(10), OnTimeout::Kill)
            .unwrap();
        let Ran::Exited { stdout, code, .. } = r else {
            panic!("{r:?}")
        };
        assert_eq!(code, Some(0));
        assert_eq!(
            String::from_utf8(stdout).unwrap(),
            format!("{}|from the file", dir.display())
        );
        // A stdin file that isn't there: not started.
        let missing = sh("cat").stdin_file(dir.join("nope"));
        let e = SystemSpawner
            .run(&missing, Duration::from_secs(1), OnTimeout::Kill)
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::NotFound);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_slow_program_times_out_and_is_killed_or_left() {
        let t = Instant::now();
        let r = SystemSpawner
            .run(&sh("sleep 5"), Duration::from_millis(100), OnTimeout::Kill)
            .unwrap();
        assert_eq!(r, Ran::TimedOut);
        assert!(t.elapsed() < Duration::from_secs(4));
        let r = SystemSpawner
            .run(&sh("sleep 1"), Duration::from_millis(50), OnTimeout::Leave)
            .unwrap();
        assert_eq!(r, Ran::TimedOut);
    }

    #[test]
    fn a_left_program_is_off_switchyards_pipes_but_its_stderr_comes_back() {
        let r = SystemSpawner
            .run(
                &sh("printf out; printf 'no app' >&2; exit 1"),
                Duration::from_secs(10),
                OnTimeout::Leave,
            )
            .unwrap();
        assert_eq!(
            r,
            Ran::Exited {
                code: Some(1),
                stdout: Vec::new(),
                stderr: b"no app".to_vec()
            }
        );
    }

    #[test]
    fn a_timeout_kills_the_whole_group() {
        let dir = std::env::temp_dir().join(format!("switchyard-killpg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let pidfile = dir.join("pid");
        let script = format!(
            "{BACKGROUND_SLEEP} & echo $! > '{}'; wait",
            pidfile.display()
        );
        let pid = time_out_after_pid_file(&sh(&script), &pidfile);
        assert!(gone(pid), "grandchild {pid} survived");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A daemon a login profile starts may inherit stdout and run for days: the reading thread
    /// stops once the program exited (after `DRAIN_GRACE`) and closes its end, so the daemon's
    /// next write fails instead of being read by a thread that never ends.
    #[test]
    fn the_reader_stops_and_closes_the_pipe_after_the_program_exits() {
        let dir = std::env::temp_dir().join(format!("switchyard-drain-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (slept, mark) = (dir.join("slept"), dir.join("epipe"));
        let script = format!(
            "trap '' PIPE; (sleep 3; : > '{}'; echo late || : > '{}') & printf early; exit 0",
            slept.display(),
            mark.display()
        );
        let r = SystemSpawner
            .run(&sh(&script), Duration::from_secs(60), OnTimeout::Kill)
            .unwrap();
        // Back before the background sleep ended, however slowly the shell started.
        assert!(!slept.exists(), "the run waited for the pipe to close");
        let Ran::Exited { stdout, code, .. } = r else {
            panic!("{r:?}")
        };
        assert_eq!((code, stdout), (Some(0), b"early".to_vec()));
        // Generous: starting `sleep` can stall too (SY-36); the loop ends once the mark is there.
        let deadline = Instant::now() + Duration::from_secs(60);
        while !mark.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(mark.exists(), "the late write still had a reader");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_stderr_file_is_private_and_unlinked() {
        use std::io::{Seek as _, Write as _};
        use std::os::unix::fs::MetadataExt as _;
        let mut a = unlinked_file().unwrap();
        let b = unlinked_file().unwrap();
        let (ma, mb) = (a.metadata().unwrap(), b.metadata().unwrap());
        assert_eq!((ma.nlink(), mb.nlink()), (0, 0));
        assert_eq!(ma.mode() & 0o777, 0o600);
        assert_ne!(ma.ino(), mb.ino());
        a.write_all(b"no app").unwrap();
        a.seek(io::SeekFrom::End(0)).unwrap();
        assert_eq!(read_back(&mut a), b"no app");
    }

    #[test]
    fn a_missing_program_is_an_error() {
        let r = SystemSpawner.run(
            &Cmd::new("/nonexistent/switchyard-test"),
            Duration::from_secs(1),
            OnTimeout::Kill,
        );
        assert_eq!(r.unwrap_err().kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn output_is_capped_and_a_grandchild_holding_the_pipe_doesnt_block() {
        let dir = std::env::temp_dir().join(format!("switchyard-cap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let slept = dir.join("slept");
        let cmd = sh(&format!(
            "head -c 100000 /dev/zero; (sleep 3; : > '{}') & exit 0",
            slept.display()
        ));
        let r = SystemSpawner
            .run(&cmd, Duration::from_secs(60), OnTimeout::Kill)
            .unwrap();
        // Back before the grandchild's sleep ended, however slowly the shell started.
        assert!(!slept.exists(), "the run waited for the grandchild");
        let Ran::Exited { stdout, code, .. } = r else {
            panic!("{r:?}")
        };
        assert_eq!(code, Some(0));
        assert_eq!(stdout.len(), OUTPUT_CAP);
        // The grandchild is done before its dir goes.
        let deadline = Instant::now() + Duration::from_secs(60);
        while !slept.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
