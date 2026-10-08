//! Finding an agent's CLI (spec §3 Finding `claude`): PATH, then the known install locations,
//! then the user's login shell (`$SHELL -lc 'command -v X'`, no `-i`, 5 s). A terminal started
//! from the desktop session may lack nvm's bin dir on its PATH (phase 0 R3), so the resume script
//! runs the absolute path found here.

use std::ffi::OsString;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::spawn::{Cmd, OnTimeout, Ran, Spawner};

/// How long the login shell gets.
pub const LOGIN_SHELL_WAIT: Duration = Duration::from_secs(5);

/// What the search reads from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindEnv {
    pub home: PathBuf,
    /// `PATH`, as Switchyard was started with it.
    pub path: Option<OsString>,
    /// `SHELL`, the user's login shell.
    pub shell: Option<PathBuf>,
    /// The known dirs outside home (`SYSTEM_DIRS`; tests point them elsewhere).
    pub system_dirs: Vec<PathBuf>,
}

/// The known install dirs outside home, in search order.
pub const SYSTEM_DIRS: [&str; 2] = ["/opt/homebrew/bin", "/usr/local/bin"];

impl FindEnv {
    /// From `PATH` and `SHELL`, with `home` (the config's).
    pub fn from_env(home: PathBuf) -> FindEnv {
        FindEnv {
            home,
            path: std::env::var_os("PATH").filter(|p| !p.is_empty()),
            shell: std::env::var_os("SHELL")
                .filter(|s| !s.is_empty())
                .map(PathBuf::from),
            system_dirs: SYSTEM_DIRS.iter().map(PathBuf::from).collect(),
        }
    }
}

/// Where a path was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Path,
    KnownDir,
    LoginShell,
}

/// A regular file (symlinks followed) with an execute bit.
pub fn is_executable(p: &Path) -> bool {
    std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// A program name the search takes: letters, digits, `.`, `_`, `-`, not starting with `-` or `.`.
/// It goes into the login shell's command line, so nothing else is let through.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '.'])
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The first executable `name` in the `PATH` value's absolute dirs.
pub fn on_path(name: &str, path: Option<&OsString>) -> Option<PathBuf> {
    std::env::split_paths(path?)
        .filter(|d| d.is_absolute())
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

/// The known install dirs, in search order: `~/.local/bin`, `/opt/homebrew/bin`,
/// `/usr/local/bin` (`FindEnv::system_dirs`), each `~/.nvm/versions/node/*/bin` (newest version
/// first), `~/.npm-global/bin`.
pub fn known_dirs(env: &FindEnv) -> Vec<PathBuf> {
    // Without a home (no HOME), only the system dirs.
    let home = Some(&env.home).filter(|h| h.is_absolute());
    let mut dirs: Vec<PathBuf> = home.iter().map(|h| h.join(".local/bin")).collect();
    dirs.extend(env.system_dirs.iter().cloned());
    let Some(home) = home else {
        return dirs;
    };
    let nvm = home.join(".nvm/versions/node");
    let mut versions: Vec<(Vec<u64>, PathBuf)> = std::fs::read_dir(&nvm)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (version_key(&name), e.path().join("bin"))
        })
        .collect();
    // Newest first; names that aren't versions last, by name.
    versions.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    dirs.extend(versions.into_iter().map(|(_, d)| d));
    dirs.push(home.join(".npm-global/bin"));
    dirs
}

/// `v24.15.0` as `[24, 15, 0]`; empty when it isn't a version.
fn version_key(name: &str) -> Vec<u64> {
    name.strip_prefix('v')
        .unwrap_or(name)
        .split('.')
        .map(|p| p.parse::<u64>())
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_default()
}

/// The path the login shell gives for `name`: its last non-empty output line, `command -v`'s
/// answer, when that is an absolute path to an executable. Profiles may print other lines first,
/// which are never taken: for an alias or function `command -v` prints its definition, and an
/// earlier line that happens to be a path (`/usr/local/bin/python3`) isn't `name`.
fn from_login_shell(name: &str, env: &FindEnv, spawner: &dyn Spawner) -> Option<PathBuf> {
    let shell = env.shell.as_ref().filter(|s| s.is_absolute())?;
    let cmd = Cmd::new(shell).arg("-lc").arg(format!("command -v {name}"));
    let Ok(Ran::Exited {
        code: Some(0),
        stdout,
        ..
    }) = spawner.run(&cmd, LOGIN_SHELL_WAIT, OnTimeout::Kill)
    else {
        return None;
    };
    String::from_utf8_lossy(&stdout)
        .lines()
        .map(str::trim)
        .rfind(|l| !l.is_empty())
        .filter(|l| l.starts_with('/'))
        .map(PathBuf::from)
        .filter(|p| is_executable(p))
}

/// Find `name` (see the module docs). `None` when no step finds it, or the name isn't one the
/// search takes (`valid_name`).
pub fn find_agent(name: &str, env: &FindEnv, spawner: &dyn Spawner) -> Option<(PathBuf, Source)> {
    if !valid_name(name) {
        return None;
    }
    if let Some(p) = on_path(name, env.path.as_ref()) {
        return Some((p, Source::Path));
    }
    if let Some(p) = known_dirs(env)
        .into_iter()
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
    {
        return Some((p, Source::KnownDir));
    }
    from_login_shell(name, env, spawner).map(|p| (p, Source::LoginShell))
}

#[cfg(test)]
pub(crate) mod tests {
    use std::fs;
    use std::io;
    use std::sync::Mutex;

    use super::*;

    /// A temp dir, removed on drop.
    pub(crate) struct Dir(pub PathBuf);

    impl Dir {
        pub(crate) fn new(tag: &str) -> Dir {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "switchyard-find-{}-{}-{tag}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }

        /// An executable file at `rel` (never run).
        pub(crate) fn exe(&self, rel: &str) -> PathBuf {
            let p = self.0.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, "#!/bin/sh\nexit 0\n").unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
            p
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Records each command and answers with the next canned result (exit 0, no output when
    /// none is left).
    #[derive(Default)]
    pub(crate) struct FakeSpawner {
        pub ran: Mutex<Vec<(Cmd, Duration, OnTimeout)>>,
        pub answers: Mutex<Vec<io::Result<Ran>>>,
    }

    impl FakeSpawner {
        pub(crate) fn answering(answers: Vec<io::Result<Ran>>) -> FakeSpawner {
            FakeSpawner {
                ran: Mutex::default(),
                answers: Mutex::new(answers.into_iter().rev().collect()),
            }
        }

        pub(crate) fn cmds(&self) -> Vec<Cmd> {
            self.ran
                .lock()
                .unwrap()
                .iter()
                .map(|r| r.0.clone())
                .collect()
        }
    }

    impl Spawner for FakeSpawner {
        fn run(&self, cmd: &Cmd, wait: Duration, on_timeout: OnTimeout) -> io::Result<Ran> {
            self.ran
                .lock()
                .unwrap()
                .push((cmd.clone(), wait, on_timeout));
            self.answers
                .lock()
                .unwrap()
                .pop()
                .unwrap_or(Ok(Ran::code(0)))
        }
    }

    fn env(home: &Path, path: Option<&Path>, shell: Option<&str>) -> FindEnv {
        FindEnv {
            home: home.to_path_buf(),
            path: path.map(|p| p.as_os_str().to_owned()),
            shell: shell.map(PathBuf::from),
            system_dirs: vec![home.join("sys")],
        }
    }

    #[test]
    fn path_comes_first_then_known_dirs_then_the_login_shell() {
        let d = Dir::new("order");
        let home = d.0.join("home");
        let bin = d.0.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let fake = FakeSpawner::default();
        // Nowhere, no shell: not found, nothing run.
        let e = env(&home, Some(&bin), None);
        assert_eq!(find_agent("claude", &e, &fake), None);
        assert!(fake.cmds().is_empty());
        // Known dirs: the newest nvm version wins over older ones, ~/.local/bin over nvm.
        let old = d.exe("home/.nvm/versions/node/v9.11.0/bin/claude");
        let new = d.exe("home/.nvm/versions/node/v24.15.0/bin/claude");
        assert_eq!(
            find_agent("claude", &e, &fake),
            Some((new, Source::KnownDir))
        );
        fs::remove_file(d.0.join("home/.nvm/versions/node/v24.15.0/bin/claude")).unwrap();
        assert_eq!(
            find_agent("claude", &e, &fake),
            Some((old, Source::KnownDir))
        );
        let local = d.exe("home/.local/bin/claude");
        assert_eq!(
            find_agent("claude", &e, &fake),
            Some((local, Source::KnownDir))
        );
        // PATH first.
        let on = d.exe("bin/claude");
        assert_eq!(find_agent("claude", &e, &fake), Some((on, Source::Path)));
        assert!(fake.cmds().is_empty());
    }

    #[test]
    fn the_login_shell_is_asked_last_and_only_for_an_absolute_executable() {
        let d = Dir::new("shell");
        let found = d.exe("deep/opencode");
        let out = format!("profile noise\n{}\n", found.display()).into_bytes();
        let fake = FakeSpawner::answering(vec![Ok(Ran::Exited {
            code: Some(0),
            stdout: out,
            stderr: Vec::new(),
        })]);
        let e = env(&d.0.join("home"), None, Some("/bin/zsh"));
        assert_eq!(
            find_agent("opencode", &e, &fake),
            Some((found.clone(), Source::LoginShell))
        );
        let ran = fake.ran.lock().unwrap().clone();
        assert_eq!(ran.len(), 1);
        assert_eq!(
            ran[0].0,
            Cmd::new("/bin/zsh").arg("-lc").arg("command -v opencode")
        );
        assert_eq!((ran[0].1, ran[0].2), (LOGIN_SHELL_WAIT, OnTimeout::Kill));
        // Only the last non-empty line counts: an alias after a profile line that prints some
        // other executable's path is not found, not that path.
        let python = d.exe("usr/local/bin/python3");
        let noisy = format!("{}\nalias agy='npx agy'\n\n", python.display()).into_bytes();
        let fake = FakeSpawner::answering(vec![Ok(Ran::Exited {
            code: Some(0),
            stdout: noisy,
            stderr: vec![],
        })]);
        assert_eq!(find_agent("agy", &e, &fake), None);
        let trailing = format!("{}\n\n  \n", found.display()).into_bytes();
        let fake = FakeSpawner::answering(vec![Ok(Ran::Exited {
            code: Some(0),
            stdout: trailing,
            stderr: vec![],
        })]);
        assert_eq!(
            find_agent("opencode", &e, &fake),
            Some((found.clone(), Source::LoginShell))
        );
        // An alias, a missing file, a relative path, a failure, a timeout: not found.
        for answer in [
            Ok(Ran::Exited {
                code: Some(0),
                stdout: b"bin/agy\n".to_vec(),
                stderr: vec![],
            }),
            Ok(Ran::Exited {
                code: Some(0),
                stdout: b"alias agy='x'\n".to_vec(),
                stderr: vec![],
            }),
            Ok(Ran::Exited {
                code: Some(0),
                stdout: b"/nonexistent/agy\n".to_vec(),
                stderr: vec![],
            }),
            Ok(Ran::code(1)),
            Ok(Ran::TimedOut),
            Err(io::Error::from(io::ErrorKind::NotFound)),
        ] {
            let fake = FakeSpawner::answering(vec![answer]);
            assert_eq!(find_agent("agy", &e, &fake), None);
        }
        // A relative SHELL isn't run.
        let fake = FakeSpawner::default();
        assert_eq!(
            find_agent("agy", &env(&d.0, None, Some("zsh")), &fake),
            None
        );
        assert!(fake.cmds().is_empty());
    }

    #[test]
    fn names_that_could_inject_are_refused() {
        let fake = FakeSpawner::default();
        let e = env(Path::new("/nonexistent"), None, Some("/bin/sh"));
        for bad in ["", "-x", ".hidden", "a b", "a;id", "$(id)", "a/b", "日本"] {
            assert!(!valid_name(bad), "{bad}");
            assert_eq!(find_agent(bad, &e, &fake), None);
        }
        assert!(fake.cmds().is_empty());
        assert!(valid_name("claude") && valid_name("x-terminal-emulator"));
    }

    #[test]
    fn known_dirs_are_in_spec_order() {
        let d = Dir::new("known");
        fs::create_dir_all(d.0.join(".nvm/versions/node/v20.1.0")).unwrap();
        fs::create_dir_all(d.0.join(".nvm/versions/node/v22.0.0")).unwrap();
        fs::create_dir_all(d.0.join(".nvm/versions/node/system")).unwrap();
        let e = FindEnv {
            system_dirs: SYSTEM_DIRS.iter().map(PathBuf::from).collect(),
            ..FindEnv::from_env(d.0.clone())
        };
        let dirs = known_dirs(&e);
        let rel: Vec<String> = dirs
            .iter()
            .map(|p| {
                p.strip_prefix(&d.0).map_or_else(
                    |_| p.display().to_string(),
                    |r| format!("~/{}", r.display()),
                )
            })
            .collect();
        assert_eq!(
            rel,
            [
                "~/.local/bin",
                "/opt/homebrew/bin",
                "/usr/local/bin",
                "~/.nvm/versions/node/v22.0.0/bin",
                "~/.nvm/versions/node/v20.1.0/bin",
                "~/.nvm/versions/node/system/bin",
                "~/.npm-global/bin",
            ]
        );
        let homeless = FindEnv {
            home: PathBuf::new(),
            ..e
        };
        assert_eq!(known_dirs(&homeless), homeless.system_dirs);
    }

    #[test]
    fn executables_only() {
        let d = Dir::new("exec");
        let plain = d.0.join("plain");
        fs::write(&plain, "x").unwrap();
        assert!(!is_executable(&plain));
        assert!(!is_executable(&d.0));
        assert!(is_executable(&d.exe("x")));
        let path: OsString = format!("relative:{}", d.0.display()).into();
        assert_eq!(on_path("x", Some(&path)), Some(d.0.join("x")));
        assert_eq!(on_path("plain", Some(&path)), None);
        assert_eq!(on_path("x", None), None);
    }
}
