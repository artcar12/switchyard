//! macOS: sysctl `kinfo_proc` (pid, ppid, start time, zombie state, `p_comm`; readable for every
//! process, as `ps` uses it), `KERN_PROCARGS2` (argv), `proc_pidpath` (exe), `proc_pidinfo`
//! `PROC_PIDVNODEPATHINFO` (cwd) and `PROC_PIDLISTFDS` + `proc_pidfdinfo`
//! `PROC_PIDFDVNODEPATHINFO` (open files). Measured 2026-10-08 over ~1170 processes: one
//! `KERN_PROC_ALL` 0.5 ms; argv for all 9.9 ms, exe 5.1 ms, cwd 3.0 ms (hence `AGENT_NAMES`).
//!
//! argv, cwd and open files are same-user only (measured 2026-10-08: `PROC_PIDTBSDINFO` and
//! `PROC_PIDVNODEPATHINFO` refused 349 of 1173 processes, all owned by root or `_` service
//! users; sysctl `kinfo_proc` answered all). Refusals yield `None` / empty fields. A zombie's
//! argv and fds can't be read either; `kinfo_proc` tells it apart, and it gets `Some(empty)`.

use std::cell::RefCell;
use std::ffi::{OsString, c_int, c_void};
use std::mem::size_of;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;
use std::sync::OnceLock;

use super::{
    AGENT_NAMES, Glance, Platform, ProcInfo, ProcPath, ProcStart, argv_names_agent, c_pid,
    pid_alive, trim_trailing_empty, wanted,
};

#[derive(Debug, Default, Clone, Copy)]
pub struct MacPlatform;

impl Platform for MacPlatform {
    fn is_alive(&self, pid: u32) -> bool {
        pid_alive(pid)
    }

    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        kinfo(pid).map(|k| k.start)
    }

    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        self.process_table_for(AGENT_NAMES)
    }

    fn process_table_for(&self, names: &[&str]) -> Option<Vec<ProcInfo>> {
        let mut all = all_kinfo()?;
        all.retain(|k| k.pid != 0); // kernel_task: no argv, exe or cwd, and never a session
        all.sort_unstable_by_key(|k| k.pid);
        all.dedup_by_key(|k| k.pid);
        let glances: Vec<Glance> = all
            .iter()
            .map(|k| Glance {
                pid: k.pid,
                start: k.start_us,
                name: k.name().to_vec(),
            })
            .collect();
        let wanted = wanted(glances, names, |i| {
            arguments(all[i])
                .filter(|a| !a.is_empty())
                .map(|a| argv_names_agent(&a, names))
        });
        let rows = all
            .iter()
            .zip(wanted)
            .map(|(k, agent)| ProcInfo {
                pid: k.pid,
                ppid: k.ppid,
                start: Some(k.start),
                args: agent.then(|| arguments(*k)).flatten().unwrap_or_default(),
                exe: agent.then(|| exe(k.pid)).flatten(),
                cwd: agent.then(|| cwd(k.pid)).flatten(),
            })
            .collect();
        Some(rows)
    }

    fn parent_pid(&self, pid: u32) -> Option<u32> {
        kinfo(pid).map(|k| k.ppid)
    }

    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        arguments(kinfo(pid)?)
    }

    fn exe(&self, pid: u32) -> Option<ProcPath> {
        exe(pid)
    }

    fn cwd(&self, pid: u32) -> Option<ProcPath> {
        cwd(pid)
    }

    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        open_files(pid)
    }
}

// ---------------------------------------------------------------- sysctl

/// sysctl(3) read. With `buf` = None, asks for the size needed. Returns the byte count.
fn sysctl(mib: &mut [c_int], buf: Option<&mut [u8]>) -> Option<usize> {
    let (ptr, mut len) = match buf {
        Some(b) => (b.as_mut_ptr().cast::<c_void>(), b.len()),
        None => (ptr::null_mut(), 0),
    };
    let namelen = u32::try_from(mib.len()).ok()?;
    // SAFETY: `mib` holds `namelen` ints; `ptr` is null or valid for `len` writable bytes, and
    // the kernel writes at most `len` bytes and stores the count back into `len`.
    let r = unsafe { libc::sysctl(mib.as_mut_ptr(), namelen, ptr, &mut len, ptr::null_mut(), 0) };
    (r == 0).then_some(len)
}

/// The fields we use from `struct kinfo_proc` (sys/sysctl.h), which libc doesn't bind. Read at
/// fixed offsets of the 648-byte LP64 layout (same on x86_64 and arm64); the
/// `kinfo_offsets_match_proc_bsdinfo` and `zombie_flag_from_kinfo` tests cross-check them.
const KINFO_PROC_SIZE: usize = 648;
const KP_STARTTIME_SEC: usize = 0; // kp_proc.p_un.p_starttime.tv_sec: i64
const KP_STARTTIME_USEC: usize = 8; // kp_proc.p_un.p_starttime.tv_usec: i32
const KP_STAT: usize = 36; // kp_proc.p_stat: char (SZOMB = 5)
const KP_PID: usize = 40; // kp_proc.p_pid: i32
const KP_COMM: usize = 243; // kp_proc.p_comm: char[MAXCOMLEN + 1], NUL-terminated
const COMM_LEN: usize = 17;
const KP_PPID: usize = 560; // kp_eproc.e_ppid: i32

#[derive(Debug, Clone, Copy)]
struct Kinfo {
    pid: u32,
    ppid: u32,
    zombie: bool,
    start: ProcStart,
    /// `p_starttime` in µs, the process's identity with its pid.
    start_us: u64,
    /// `p_comm`: the executable file's name (after symlinks), at most 16 bytes.
    comm: [u8; COMM_LEN],
}

impl Kinfo {
    fn name(&self) -> &[u8] {
        let end = self.comm.iter().position(|&c| c == 0).unwrap_or(COMM_LEN);
        &self.comm[..end]
    }
}

fn parse_kinfo(b: &[u8]) -> Option<Kinfo> {
    let i32_at = |o: usize| Some(i32::from_ne_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let i64_at = |o: usize| Some(i64::from_ne_bytes(b.get(o..o + 8)?.try_into().ok()?));
    let sec = i64_at(KP_STARTTIME_SEC)?;
    let usec = i64::from(i32_at(KP_STARTTIME_USEC)?);
    Some(Kinfo {
        pid: u32::try_from(i32_at(KP_PID)?).ok()?,
        ppid: u32::try_from(i32_at(KP_PPID)?).ok()?,
        zombie: u32::from(*b.get(KP_STAT)?) == libc::SZOMB,
        start: ProcStart {
            epoch_ms: Some(sec * 1000 + usec / 1000),
            ticks: None,
        },
        start_us: u64::try_from(sec * 1_000_000 + usec).unwrap_or_default(),
        comm: b.get(KP_COMM..KP_COMM + COMM_LEN)?.try_into().ok()?,
    })
}

fn kinfo(pid: u32) -> Option<Kinfo> {
    let p = c_pid(pid)?;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, p];
    let mut buf = [0u8; KINFO_PROC_SIZE];
    // A missing pid is not an error to sysctl: it returns 0 bytes.
    let n = sysctl(&mut mib, Some(&mut buf))?;
    if n != KINFO_PROC_SIZE {
        return None;
    }
    parse_kinfo(&buf).filter(|k| k.pid == pid)
}

/// Every process's `kinfo_proc`, in one call (as `ps -A`). None when the sysctl keeps failing.
fn all_kinfo() -> Option<Vec<Kinfo>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL];
    for _ in 0..3 {
        let need = sysctl(&mut mib, None)?;
        // Room for processes started between the two calls; ENOMEM (too small) retries.
        let mut buf = vec![0u8; need + need / 8 + 16 * KINFO_PROC_SIZE];
        if let Some(n) = sysctl(&mut mib, Some(&mut buf)) {
            let (rows, _) = buf[..n].as_chunks::<KINFO_PROC_SIZE>();
            let all: Vec<Kinfo> = rows.iter().filter_map(|r| parse_kinfo(r)).collect();
            return (!all.is_empty()).then_some(all);
        }
    }
    None
}

// ---------------------------------------------------------------- argv

/// `kern.argmax`: the largest `KERN_PROCARGS2` buffer the kernel will fill.
fn argmax() -> usize {
    static ARGMAX: OnceLock<usize> = OnceLock::new();
    *ARGMAX.get_or_init(|| {
        let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
        let mut b = [0u8; 4];
        match sysctl(&mut mib, Some(&mut b)) {
            Some(4) => usize::try_from(i32::from_ne_bytes(b)).unwrap_or(1 << 20),
            _ => 1 << 20,
        }
    })
}

thread_local! {
    /// One `argmax`-sized `KERN_PROCARGS2` buffer per thread, allocated and zeroed once.
    static ARGBUF: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// argv of the process `k` describes. Same-user only (others give EINVAL/EPERM → None); a
/// zombie has none (→ Some(empty)).
fn arguments(k: Kinfo) -> Option<Vec<String>> {
    let p = c_pid(k.pid)?;
    let read = ARGBUF.with_borrow_mut(|buf| {
        if buf.len() != argmax() {
            buf.resize(argmax(), 0);
        }
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, p];
        let n = sysctl(&mut mib, Some(buf))?;
        parse_procargs2(&buf[..n])
    });
    match read {
        Some(args) => Some(args),
        None if k.zombie => Some(Vec::new()),
        None => None,
    }
}

/// `KERN_PROCARGS2` layout: `int argc`, the exec path, NUL padding, then argc NUL-terminated
/// strings (then the environment, which is ignored). Exactly argc strings are read, empty ones
/// included (an empty argv[0] is legal); trailing empty ones are then dropped to match Linux.
///
/// The kernel pads the exec path (with its NUL) to a multiple of 8 bytes (xnu
/// `exec_extract_strings`; measured 2026-10-08: 30/30 processes over 10 path lengths, with empty
/// and non-empty argv[0]), so argv starts there even when argv[0] is empty. `ps`'s "skip every
/// NUL" would swallow an empty argv[0] and read an environment entry as the last argument.
/// If the padding isn't all NUL there (never seen), fall back to skipping NULs.
fn parse_procargs2(b: &[u8]) -> Option<Vec<String>> {
    let argc = usize::try_from(i32::from_ne_bytes(b.get(..4)?.try_into().ok()?)).ok()?;
    let rest = &b[4..];
    let path_end = rest.iter().position(|&c| c == 0)?;
    let aligned = (path_end + 1).next_multiple_of(8);
    let start = match rest.get(path_end..aligned) {
        Some(pad) if pad.iter().all(|&c| c == 0) => aligned,
        _ => rest[path_end..]
            .iter()
            .position(|&c| c != 0)
            .map_or(rest.len(), |i| path_end + i),
    };
    let mut args = Vec::with_capacity(argc.min(4096));
    let mut tail = &rest[start..];
    for _ in 0..argc {
        if tail.is_empty() {
            break;
        }
        let end = tail.iter().position(|&c| c == 0).unwrap_or(tail.len());
        args.push(String::from_utf8_lossy(&tail[..end]).into_owned());
        tail = tail.get(end + 1..).unwrap_or_default();
    }
    Some(trim_trailing_empty(args))
}

// ---------------------------------------------------------------- exe, cwd

fn path_from(bytes: impl IntoIterator<Item = u8>) -> Option<PathBuf> {
    let v: Vec<u8> = bytes.into_iter().take_while(|&c| c != 0).collect();
    (!v.is_empty()).then(|| PathBuf::from(OsString::from_vec(v)))
}

/// `vip_path` (libc splits `char[MAXPATHLEN]` into 32×32) as a path.
fn vip_path(v: &libc::vnode_info_path) -> Option<PathBuf> {
    path_from(v.vip_path.iter().flatten().map(|&c| c as u8))
}

/// macOS can't tell a deleted exe or cwd from a live one: the kernel keeps the old name.
fn proc_path(path: PathBuf) -> ProcPath {
    ProcPath {
        path,
        deleted: false,
    }
}

fn exe(pid: u32) -> Option<ProcPath> {
    let p = c_pid(pid)?;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let cap = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is valid for `cap` writable bytes; proc_pidpath writes at most that many.
    let n = unsafe { libc::proc_pidpath(p, buf.as_mut_ptr().cast(), cap) };
    let n = usize::try_from(n).ok().filter(|&n| n > 0)?;
    path_from(buf[..n].iter().copied()).map(proc_path)
}

fn cwd(pid: u32) -> Option<ProcPath> {
    let p = c_pid(pid)?;
    // SAFETY: proc_vnodepathinfo is plain integers and char arrays; all-zero is a valid value.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = c_int::try_from(size_of::<libc::proc_vnodepathinfo>()).ok()?;
    let n = pidinfo(
        p,
        libc::PROC_PIDVNODEPATHINFO,
        ptr::from_mut(&mut info).cast(),
        size,
    )?;
    if n != size as usize {
        return None;
    }
    vip_path(&info.pvi_cdir).map(proc_path)
}

// ---------------------------------------------------------------- open files

/// `proc_pidinfo` that tells an error from an empty answer: libproc returns 0 for both, and
/// only errno differs. `buf` must be null (size query) or valid for `size` writable bytes.
fn pidinfo(pid: libc::pid_t, flavor: c_int, buf: *mut c_void, size: c_int) -> Option<usize> {
    // SAFETY: __error returns this thread's errno slot; clearing it is always allowed.
    unsafe { *libc::__error() = 0 };
    // SAFETY: the caller guarantees `buf` is null or valid for `size` writable bytes.
    let n = unsafe { libc::proc_pidinfo(pid, flavor, 0, buf, size) };
    match usize::try_from(n) {
        Ok(0) if std::io::Error::last_os_error().raw_os_error() != Some(0) => None,
        Ok(n) => Some(n),
        Err(_) => None,
    }
}

/// `proc_pidfdinfo` flavor and result (sys/proc_info.h); libc binds neither.
const PROC_PIDFDVNODEPATHINFO: c_int = 2;

#[repr(C)]
struct ProcFileInfo {
    fi_openflags: u32,
    fi_status: u32,
    fi_offset: libc::off_t,
    fi_type: i32,
    fi_guardflags: u32,
}

#[repr(C)]
struct VnodeFdInfoWithPath {
    pfi: ProcFileInfo,
    pvip: libc::vnode_info_path,
}

const _: () = assert!(size_of::<VnodeFdInfoWithPath>() == 1200);

/// Paths of `pid`'s open vnode fds (files and directories; sockets, pipes and the like are
/// skipped). None when the fd list is refused (gone, another user's); Some(empty) for a zombie
/// or a process with no such fds.
fn open_files(pid: u32) -> Option<Vec<PathBuf>> {
    let p = c_pid(pid)?;
    let refused = || kinfo(pid).filter(|k| k.zombie).map(|_| Vec::new());
    let entry = size_of::<libc::proc_fdinfo>();
    let Some(need) = pidinfo(p, libc::PROC_PIDLISTFDS, ptr::null_mut(), 0) else {
        return refused();
    };
    let cap = need / entry + 16; // room for fds opened between the two calls
    let mut fds = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        cap
    ];
    let bytes = c_int::try_from(cap * entry).ok()?;
    let Some(got) = pidinfo(p, libc::PROC_PIDLISTFDS, fds.as_mut_ptr().cast(), bytes) else {
        return refused();
    };
    fds.truncate(got / entry);

    let size = c_int::try_from(size_of::<VnodeFdInfoWithPath>()).ok()?;
    let mut out = Vec::new();
    for fd in fds
        .iter()
        .filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32)
    {
        // SAFETY: VnodeFdInfoWithPath is plain integers and char arrays; all-zero is valid.
        let mut info: VnodeFdInfoWithPath = unsafe { std::mem::zeroed() };
        // SAFETY: `info` is valid for `size` writable bytes.
        let n = unsafe {
            libc::proc_pidfdinfo(
                p,
                fd.proc_fd,
                PROC_PIDFDVNODEPATHINFO,
                ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        // Short or zero: the fd was closed meanwhile.
        if n == size {
            out.extend(vip_path(&info.pvip));
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command};

    /// Kills and reaps the child on drop, so a failing assertion leaves no `sleep` behind.
    struct Reap(Child);

    impl Drop for Reap {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn sleeper() -> Reap {
        Reap(Command::new("sleep").arg("30").spawn().unwrap())
    }

    fn bsdinfo(pid: u32) -> libc::proc_bsdinfo {
        // SAFETY: proc_bsdinfo is plain integers and char arrays; all-zero is valid.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = size_of::<libc::proc_bsdinfo>() as c_int;
        let n = pidinfo(
            pid as c_int,
            libc::PROC_PIDTBSDINFO,
            ptr::from_mut(&mut info).cast(),
            size,
        );
        assert_eq!(n, Some(size as usize));
        info
    }

    #[test]
    fn kinfo_offsets_match_proc_bsdinfo() {
        let kid = sleeper();
        for pid in [std::process::id(), kid.0.id()] {
            let k = kinfo(pid).unwrap();
            let b = bsdinfo(pid);
            assert_eq!(k.pid, b.pbi_pid);
            assert_eq!(k.ppid, b.pbi_ppid);
            // p_comm: the executable's file name, truncated to MAXCOMLEN (16) bytes.
            let exe = exe(pid).unwrap().path;
            let file = exe.file_name().unwrap().as_encoded_bytes();
            assert_eq!(k.name(), &file[..file.len().min(16)]);
            assert!(!k.zombie);
            let ms = b.pbi_start_tvsec as i64 * 1000 + b.pbi_start_tvusec as i64 / 1000;
            assert_eq!(k.start.epoch_ms, Some(ms));
        }
    }

    #[test]
    fn zombie_flag_from_kinfo() {
        let mut kid = sleeper();
        let pid = kid.0.id();
        kid.0.kill().unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while !kinfo(pid).unwrap().zombie && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(kinfo(pid).unwrap().zombie);
    }

    /// `secs` (UTC) as C asctime without the newline: `"Thu Oct  8 04:17:36 2026"`.
    fn asctime_utc(secs: i64) -> String {
        const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
        const MONTHS: [&str; 12] = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
        // Civil-from-days (H. Hinnant).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!(
            "{} {} {:2} {:02}:{:02}:{:02} {}",
            DAYS[days.rem_euclid(7) as usize],
            MONTHS[(m - 1) as usize],
            d,
            rem / 3600,
            rem % 3600 / 60,
            rem % 60,
            y
        )
    }

    #[test]
    fn asctime_formatter_is_right() {
        assert_eq!(asctime_utc(0), "Thu Jan  1 00:00:00 1970");
        assert_eq!(asctime_utc(1_791_433_056), "Thu Oct  8 04:17:36 2026");
    }

    /// The procStart relationship: Claude writes asctime(gmtime(start truncated to the second)),
    /// which is what `ps -o lstart` prints in UTC. Check our start time renders the same.
    #[test]
    fn start_time_truncated_to_seconds_is_ps_lstart_in_utc() {
        let kid = sleeper();
        for pid in [std::process::id(), kid.0.id()] {
            let out = Command::new("ps")
                .args(["-o", "lstart=", "-p", &pid.to_string()])
                .env("TZ", "UTC0")
                .env("LC_ALL", "C")
                .output()
                .unwrap();
            let lstart = String::from_utf8(out.stdout).unwrap();
            let ms = kinfo(pid).unwrap().start.epoch_ms.unwrap();
            assert_eq!(asctime_utc(ms.div_euclid(1000)), lstart.trim(), "pid {pid}");
        }
    }

    fn procargs(argc: i32, body: &[u8]) -> Option<Vec<String>> {
        let mut b = argc.to_ne_bytes().to_vec();
        b.extend_from_slice(body);
        parse_procargs2(&b)
    }

    #[test]
    fn procargs2_parsing() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // "/bin/x" + NUL padding to 8 bytes, then argv, then the environment.
        assert_eq!(
            procargs(2, b"/bin/x\0\0x\0a b\0HOME=/h\0"),
            Some(v(&["x", "a b"]))
        );
        assert_eq!(procargs(0, b"/bin/x\0\0ENV=1\0"), Some(v(&[])));
        // An empty argv[0] right after the padding is an argument, not more padding, so argc
        // stops before the environment.
        assert_eq!(
            procargs(2, b"/bin/x\0\0\0\x330\0ENV=1\0"),
            Some(v(&["", "30"]))
        );
        assert_eq!(
            procargs(2, b"/bin/sleep\0\0\0\0\0\0\0\x330\0A=1\0"),
            Some(v(&["", "30"]))
        );
        // Empty args inside argv are kept and counted against argc.
        assert_eq!(
            procargs(3, b"/bin/x\0\0x\0\0y\0ENV=1\0"),
            Some(v(&["x", "", "y"]))
        );
        // Trailing empty args are dropped, and argc stops the read before the env.
        assert_eq!(procargs(3, b"/bin/x\0\0x\0\0\0ENV=1\0"), Some(v(&["x"])));
        // Every argument empty, nothing after the padding.
        assert_eq!(procargs(2, b"/bin/x\0\0\0\0"), Some(v(&[])));
        // Truncated padding: fall back to skipping NULs.
        assert_eq!(procargs(1, b"/bin/x\0x"), Some(v(&["x"])));
        assert_eq!(parse_procargs2(b"\x01\0"), None);
    }
}
