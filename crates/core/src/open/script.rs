//! The self-deleting resume script (phase 0 R3, "Command builder"). Switchyard never hands a
//! terminal a shell string: it writes a small `/bin/sh` script that `cd`s to the session's cwd and
//! `exec`s the resume argv, and gives the terminal the script's path as its only argument. The
//! only escaping is POSIX single-quoting, on raw bytes.

use std::fmt;
use std::fs;
use std::io::{self, Write as _};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{
    DirBuilderExt as _, MetadataExt as _, OpenOptionsExt as _, PermissionsExt,
};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// Why a script can't be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScriptError {
    /// A word holds a NUL byte, which no argv or path can carry.
    Nul { word: &'static str },
    /// No program to run.
    EmptyArgv,
    /// argv[0] isn't an absolute path (R3: the terminal's PATH may lack the agent).
    RelativeProgram,
}

impl fmt::Display for ScriptError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScriptError::Nul { word } => write!(f, "the {word} contains a NUL byte"),
            ScriptError::EmptyArgv => f.write_str("there is no command to run"),
            ScriptError::RelativeProgram => f.write_str("the agent's path isn't absolute"),
        }
    }
}

impl std::error::Error for ScriptError {}

/// POSIX single-quoting: `'` + the bytes with each `'` as `'\''` + `'`. Every byte but NUL
/// (rejected by the builder) stands for itself inside single quotes, newlines, `$`, backticks and
/// non-UTF-8 bytes included.
pub fn quote(word: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(word.len() + 2);
    out.push(b'\'');
    for &b in word {
        if b == b'\'' {
            out.extend_from_slice(b"'\\''");
        } else {
            out.push(b);
        }
    }
    out.push(b'\'');
    out
}

/// The resume script, as R3's builder: `cd` first (on failure the script deletes itself, says so
/// and waits for Return, so the window doesn't vanish), then delete itself, then `exec` the argv
/// with every word quoted. argv[0] must be absolute.
pub fn resume_script(cwd: &[u8], argv: &[&[u8]]) -> Result<Vec<u8>, ScriptError> {
    let (program, _) = argv.split_first().ok_or(ScriptError::EmptyArgv)?;
    if cwd.contains(&0) {
        return Err(ScriptError::Nul {
            word: "working directory",
        });
    }
    if argv.iter().any(|w| w.contains(&0)) {
        return Err(ScriptError::Nul { word: "command" });
    }
    if !program.starts_with(b"/") {
        return Err(ScriptError::RelativeProgram);
    }
    let q = quote(cwd);
    let mut s = Vec::new();
    s.extend_from_slice(b"#!/bin/sh\n");
    s.extend_from_slice(b"# Switchyard resume script (generated; deletes itself when run)\n");
    s.extend_from_slice(b"cd -- ");
    s.extend_from_slice(&q);
    s.extend_from_slice(
        b" || { rm -f -- \"$0\"; printf 'switchyard: cannot cd to %s (press Return)\\n' ",
    );
    s.extend_from_slice(&q);
    s.extend_from_slice(b"; read _; exit 1; }\n");
    s.extend_from_slice(b"rm -f -- \"$0\"\n");
    s.extend_from_slice(b"exec");
    for w in argv {
        s.push(b' ');
        s.extend_from_slice(&quote(w));
    }
    s.push(b'\n');
    Ok(s)
}

/// A session id as a file-name part: ASCII letters, digits, `.`, `_` and `-` kept, anything else
/// `_`, at most 80 bytes; `session` when nothing is left.
pub fn file_part(id: &str) -> String {
    let s: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    if s.is_empty() { "session".into() } else { s }
}

/// A resume script this old never ran: its terminal didn't start (R3's slowest start, a cold
/// iTerm behind a first-run dialog, took about 111 s). Each write removes such scripts first.
pub const STALE_SCRIPT: Duration = Duration::from_secs(10 * 60);

/// Write `body` as `<dir>/resume-<id>.<ext>`, mode 0700, never over an existing file (a counter is
/// added on a clash). `dir` is made 0700 if missing; an existing one must be a real directory of
/// this user's (not a symlink), and is set to 0700. Scripts there older than `STALE_SCRIPT` are
/// removed first, so ones that never ran don't pile up (and don't use up the 100 names).
pub fn write_script(dir: &Path, id: &str, ext: &str, body: &[u8]) -> io::Result<PathBuf> {
    private_dir(dir)?;
    remove_stale(dir, SystemTime::now());
    let stem = format!("resume-{}", file_part(id));
    for n in 0..100 {
        let name = match n {
            0 => format!("{stem}.{ext}"),
            n => format!("{stem}-{n}.{ext}"),
        };
        let path = dir.join(name);
        let opened = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o700)
            .open(&path);
        match opened {
            Ok(mut f) => {
                let written = f
                    .write_all(body)
                    .and_then(|()| f.set_permissions(fs::Permissions::from_mode(0o700)));
                if let Err(e) = written {
                    let _ = fs::remove_file(&path);
                    return Err(e);
                }
                return Ok(path);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "100 resume scripts for this session are waiting to run",
    ))
}

/// Remove this user's resume scripts (`resume-*` regular files) in `dir` last modified
/// `STALE_SCRIPT` or more before `now`. Failures are ignored: a script left behind only costs a
/// name.
fn remove_stale(dir: &Path, now: SystemTime) {
    // SAFETY: geteuid has no preconditions and can't fail.
    let me = unsafe { libc::geteuid() };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if !entry.file_name().as_bytes().starts_with(b"resume-") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let stale = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .is_some_and(|age| age >= STALE_SCRIPT);
        if meta.is_file() && meta.uid() == me && stale {
            let _ = fs::remove_file(entry.path());
        }
    }
}

/// Make `dir` (0700) or check the one there: a directory, not a symlink, owned by this user.
fn private_dir(dir: &Path) -> io::Result<()> {
    match fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)
    {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    let meta = fs::symlink_metadata(dir)?;
    // SAFETY: geteuid has no preconditions and can't fail.
    let me = unsafe { libc::geteuid() };
    if !meta.is_dir() || meta.uid() != me {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            format!("{} isn't a private directory of this user's", dir.display()),
        ));
    }
    if meta.mode() & 0o777 != 0o700 {
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// `resume_script` for OS strings (paths and argv as they come).
pub fn resume_script_os(
    cwd: &std::ffi::OsStr,
    argv: &[std::ffi::OsString],
) -> Result<Vec<u8>, ScriptError> {
    let words: Vec<&[u8]> = argv.iter().map(|w| w.as_bytes()).collect();
    resume_script(cwd.as_bytes(), &words)
}

#[cfg(test)]
mod tests {
    use std::process::Command;

    use super::*;

    #[test]
    fn quoting_follows_posix_single_quotes() {
        assert_eq!(quote(b"plain"), b"'plain'");
        assert_eq!(quote(b""), b"''");
        assert_eq!(quote(b"it's"), b"'it'\\''s'");
        assert_eq!(quote(b"''"), b"''\\'''\\'''");
        assert_eq!(quote(b"$HOME `id` \"q\"\n*"), b"'$HOME `id` \"q\"\n*'");
        assert_eq!(quote(b"\xff\xfe"), b"'\xff\xfe'");
    }

    #[test]
    fn the_script_matches_r3() {
        let s =
            resume_script(b"/p/cwd it's", &[b"/bin/claude", b"--resume", b"0f3c-it's"]).unwrap();
        let want = "#!/bin/sh\n\
            # Switchyard resume script (generated; deletes itself when run)\n\
            cd -- '/p/cwd it'\\''s' || { rm -f -- \"$0\"; printf 'switchyard: cannot cd to %s (press Return)\\n' '/p/cwd it'\\''s'; read _; exit 1; }\n\
            rm -f -- \"$0\"\n\
            exec '/bin/claude' '--resume' '0f3c-it'\\''s'\n";
        assert_eq!(String::from_utf8(s).unwrap(), want);
    }

    #[test]
    fn nul_relative_and_empty_are_refused() {
        assert_eq!(
            resume_script(b"/a\0b", &[b"/bin/x"]),
            Err(ScriptError::Nul {
                word: "working directory"
            })
        );
        assert_eq!(
            resume_script(b"/a", &[b"/bin/x", b"id\0"]),
            Err(ScriptError::Nul { word: "command" })
        );
        assert_eq!(
            resume_script(b"/a", &[b"claude", b"--resume"]),
            Err(ScriptError::RelativeProgram)
        );
        assert_eq!(resume_script(b"/a", &[]), Err(ScriptError::EmptyArgv));
    }

    #[test]
    fn file_parts_are_safe() {
        assert_eq!(file_part("0f3c2a8e-1b2d"), "0f3c2a8e-1b2d");
        assert_eq!(file_part("../x/$(id)\n"), ".._x___id__");
        assert_eq!(file_part(""), "session");
        assert_eq!(file_part(&"a".repeat(200)).len(), 80);
        assert_eq!(file_part("日本"), "__");
    }

    /// A temp dir, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir()
                .join(format!("switchyard-script-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The hostile cwds and ids R3 tested, plus newlines and non-UTF-8 bytes.
    const HOSTILE: &[&[u8]] = &[
        b"cwd it's \"q\" $HOME `id` (x) * ?",
        "ü-日本 dir".as_bytes(),
        b"line\nbreak",
        b"tab\there; rm -rf ~",
        b"\xff\xfe raw",
        b"-dash",
        b"''",
        b"\\back\\slash",
    ];

    /// Run a generated script with `/bin/sh` directly (no terminal), with argv[0] a tiny script
    /// that prints its cwd and arguments, and check both come through byte for byte and the
    /// script deleted itself.
    #[test]
    fn hostile_cwds_and_ids_reach_the_program_byte_for_byte() {
        use std::os::unix::ffi::OsStrExt as _;
        let dir = Dir::new("hostile");
        let echo = dir.0.join("echo agent");
        fs::write(
            &echo,
            "#!/bin/sh\npwd -P\nfor a in \"$@\"; do printf '[%s]\\n' \"$a\"; done\n",
        )
        .unwrap();
        fs::set_permissions(&echo, fs::Permissions::from_mode(0o700)).unwrap();
        for (i, word) in HOSTILE.iter().enumerate() {
            let cwd = dir
                .0
                .join(std::ffi::OsStr::from_bytes(&[b"c-", *word].concat()));
            // APFS refuses names that aren't UTF-8: the id still goes through, in a plain cwd.
            let cwd = match fs::create_dir_all(&cwd) {
                Ok(()) => cwd,
                Err(_) => {
                    let plain = dir.0.join(format!("c-plain-{i}"));
                    fs::create_dir_all(&plain).unwrap();
                    plain
                }
            };
            let program = echo.as_os_str().as_bytes();
            let script = resume_script(
                cwd.as_os_str().as_bytes(),
                &[program, b"--resume", word, b""],
            )
            .unwrap();
            let path = write_script(&dir.0.join("scripts"), "id", "sh", &script).unwrap();
            let out = Command::new("/bin/sh").arg(&path).output().unwrap();
            assert!(out.status.success(), "case {i}");
            let real = fs::canonicalize(&cwd).unwrap();
            let mut want = real.as_os_str().as_bytes().to_vec();
            want.push(b'\n');
            for a in [b"--resume".as_slice(), word, b""] {
                want.push(b'[');
                want.extend_from_slice(a);
                want.extend_from_slice(b"]\n");
            }
            assert_eq!(out.stdout, want, "case {i}");
            assert!(!path.exists(), "case {i}: the script deleted itself");
        }
    }

    #[test]
    fn a_missing_cwd_deletes_the_script_and_says_so() {
        let dir = Dir::new("nocwd");
        let script = resume_script(b"/nonexistent/sy dir", &[b"/bin/echo", b"x"]).unwrap();
        let path = write_script(&dir.0, "id", "sh", &script).unwrap();
        let out = Command::new("/bin/sh")
            .arg(&path)
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(1));
        assert!(
            String::from_utf8_lossy(&out.stdout)
                .contains("switchyard: cannot cd to /nonexistent/sy dir (press Return)")
        );
        assert!(!path.exists());
    }

    #[test]
    fn scripts_that_never_ran_are_removed_after_ten_minutes() {
        let dir = Dir::new("stale");
        let scripts = dir.0.join("switchyard");
        let age = |p: &Path, secs: u64| {
            let t = SystemTime::now() - Duration::from_secs(secs);
            fs::File::options()
                .write(true)
                .open(p)
                .unwrap()
                .set_modified(t)
                .unwrap();
        };
        // 100 waiting scripts for one session: no name is left.
        for _ in 0..100 {
            write_script(&scripts, "s", "sh", b"x").unwrap();
        }
        let e = write_script(&scripts, "s", "sh", b"x").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists);
        // Once they are stale, the next write clears them and takes the first name again.
        for entry in fs::read_dir(&scripts).unwrap() {
            age(&entry.unwrap().path(), STALE_SCRIPT.as_secs() + 1);
        }
        // A recent script of another session, and a file that isn't a script, stay.
        let fresh = write_script(&scripts, "other", "sh", b"y").unwrap();
        age(&fresh, STALE_SCRIPT.as_secs() - 60);
        let other = scripts.join("notes.txt");
        fs::write(&other, "z").unwrap();
        age(&other, STALE_SCRIPT.as_secs() * 2);
        let p = write_script(&scripts, "s", "sh", b"x").unwrap();
        assert_eq!(p.file_name().unwrap(), "resume-s.sh");
        let mut left: Vec<_> = fs::read_dir(&scripts)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        left.sort();
        assert_eq!(left, ["notes.txt", "resume-other.sh", "resume-s.sh"]);
    }

    #[test]
    fn scripts_are_private_and_never_overwritten() {
        let dir = Dir::new("write");
        let scripts = dir.0.join("switchyard");
        let a = write_script(&scripts, "a/b", "command", b"one").unwrap();
        let b = write_script(&scripts, "a/b", "command", b"two").unwrap();
        assert_eq!(a.file_name().unwrap(), "resume-a_b.command");
        assert_eq!(b.file_name().unwrap(), "resume-a_b-1.command");
        assert_eq!(fs::read(&a).unwrap(), b"one");
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&a), mode(&scripts)), (0o700, 0o700));
        // A loose dir is tightened; a symlink in its place is refused.
        fs::set_permissions(&scripts, fs::Permissions::from_mode(0o755)).unwrap();
        write_script(&scripts, "c", "sh", b"x").unwrap();
        assert_eq!(mode(&scripts), 0o700);
        let link = dir.0.join("link");
        std::os::unix::fs::symlink(&scripts, &link).unwrap();
        let e = write_script(&link, "d", "sh", b"x").unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::PermissionDenied);
    }
}
