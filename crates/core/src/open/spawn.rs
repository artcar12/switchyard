//! Starting the programs Open needs (claude-open, `xdg-open`, `open`, a terminal, the login shell
//! that finds an agent), behind `Spawner` so the routing tests never start anything.

use std::ffi::{OsStr, OsString};
use std::io::{self, Read};
use std::os::unix::process::CommandExt as _;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Bytes of stdout or stderr kept per stream; the rest is read and dropped.
const OUTPUT_CAP: usize = 64 * 1024;

/// How long to wait, after the program exited, for output still in its pipes (a grandchild that
/// inherited them may keep them open for as long as it runs).
const DRAIN_GRACE: Duration = Duration::from_millis(200);

/// A program to start: an absolute path or a name looked up on PATH, its arguments, and variables
/// added to the inherited environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cmd {
    pub program: OsString,
    pub args: Vec<OsString>,
    pub env: Vec<(OsString, OsString)>,
}

impl Cmd {
    pub fn new(program: impl AsRef<OsStr>) -> Cmd {
        Cmd {
            program: program.as_ref().to_owned(),
            args: Vec::new(),
            env: Vec::new(),
        }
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
    /// Start `cmd` with stdin closed and wait up to `wait` for it to exit. An `Err` means it could
    /// not be started (not found, not executable).
    fn run(&self, cmd: &Cmd, wait: Duration, on_timeout: OnTimeout) -> io::Result<Ran>;
}

/// `Spawner` over `std::process`. Each child gets its own process group, so a signal meant for
/// Switchyard's group (Ctrl-C on a dev build) doesn't reach a terminal it opened.
pub struct SystemSpawner;

impl Spawner for SystemSpawner {
    fn run(&self, cmd: &Cmd, wait: Duration, on_timeout: OnTimeout) -> io::Result<Ran> {
        let mut child = Command::new(&cmd.program)
            .args(&cmd.args)
            .envs(cmd.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .spawn()?;
        let stdout = drain(child.stdout.take());
        let stderr = drain(child.stderr.take());
        let deadline = Instant::now() + wait;
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(Ran::Exited {
                    code: status.code(),
                    stdout: stdout.collect(),
                    stderr: stderr.collect(),
                });
            }
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        match on_timeout {
            OnTimeout::Kill => {
                let _ = child.kill();
                let _ = child.wait();
            }
            OnTimeout::Leave => reap(child),
        }
        Ok(Ran::TimedOut)
    }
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

/// A pipe read to its end on its own thread, keeping the first `OUTPUT_CAP` bytes.
struct Drain {
    buf: Arc<Mutex<(Vec<u8>, bool)>>,
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> Drain {
    let buf = Arc::new(Mutex::new((Vec::new(), pipe.is_none())));
    if let Some(mut pipe) = pipe {
        let shared = Arc::clone(&buf);
        let spawned = std::thread::Builder::new()
            .name("switchyard-pipe".into())
            .spawn(move || {
                let mut chunk = [0u8; 8192];
                loop {
                    match pipe.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            let mut b = shared.lock().unwrap_or_else(|p| p.into_inner());
                            let room = OUTPUT_CAP.saturating_sub(b.0.len());
                            b.0.extend_from_slice(&chunk[..n.min(room)]);
                        }
                    }
                }
                shared.lock().unwrap_or_else(|p| p.into_inner()).1 = true;
            });
        if spawned.is_err() {
            buf.lock().unwrap_or_else(|p| p.into_inner()).1 = true;
        }
    }
    Drain { buf }
}

impl Drain {
    /// What was read, once the pipe closed or `DRAIN_GRACE` passed.
    fn collect(self) -> Vec<u8> {
        let deadline = Instant::now() + DRAIN_GRACE;
        loop {
            {
                let b = self.buf.lock().unwrap_or_else(|p| p.into_inner());
                if b.1 || Instant::now() >= deadline {
                    return b.0.clone();
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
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
        let cmd = sh("head -c 100000 /dev/zero; (sleep 3 &) ; exit 0");
        let t = Instant::now();
        let r = SystemSpawner
            .run(&cmd, Duration::from_secs(10), OnTimeout::Kill)
            .unwrap();
        let Ran::Exited { stdout, code, .. } = r else {
            panic!("{r:?}")
        };
        assert_eq!(code, Some(0));
        assert_eq!(stdout.len(), OUTPUT_CAP);
        assert!(t.elapsed() < Duration::from_secs(2), "{:?}", t.elapsed());
    }
}
