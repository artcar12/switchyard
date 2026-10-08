//! macOS: sysctl `kinfo_proc` (pid, ppid, start time; readable for every process, as `ps` uses
//! it), `KERN_PROCARGS2` (argv), `proc_pidpath` (exe), `proc_pidinfo` `PROC_PIDVNODEPATHINFO`
//! (cwd) and `PROC_PIDLISTFDS` + `proc_pidfdinfo` `PROC_PIDFDVNODEPATHINFO` (open files).
//!
//! argv, cwd and open files are same-user only (measured 2026-10-08: `PROC_PIDTBSDINFO` and
//! `PROC_PIDVNODEPATHINFO` refused 349 of 1173 processes, all owned by root or `_` service
//! users; sysctl `kinfo_proc` answered all). Refusals yield `None` / empty fields.

use std::ffi::{OsString, c_int, c_void};
use std::mem::size_of;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr;
use std::sync::OnceLock;

use super::{Platform, ProcInfo, ProcStart, c_pid, pid_alive};

#[derive(Debug, Default, Clone, Copy)]
pub struct MacPlatform;

impl Platform for MacPlatform {
    fn is_alive(&self, pid: u32) -> bool {
        pid_alive(pid)
    }

    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        kinfo(pid).map(|k| k.start)
    }

    fn process_table(&self) -> Vec<ProcInfo> {
        let mut argbuf = Vec::new();
        all_kinfo()
            .into_iter()
            .filter(|k| k.pid != 0) // kernel_task: no argv, exe or cwd, and never a session
            .map(|k| ProcInfo {
                pid: k.pid,
                ppid: k.ppid,
                start: Some(k.start),
                args: procargs2(k.pid, &mut argbuf).unwrap_or_default(),
                exe: exe(k.pid),
                cwd: cwd(k.pid),
            })
            .collect()
    }

    fn parent_pid(&self, pid: u32) -> Option<u32> {
        kinfo(pid).map(|k| k.ppid)
    }

    fn arguments(&self, pid: u32) -> Option<Vec<String>> {
        procargs2(pid, &mut Vec::new())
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
/// `kinfo_offsets_match_proc_bsdinfo` test cross-checks them against `proc_bsdinfo`.
const KINFO_PROC_SIZE: usize = 648;
const KP_STARTTIME_SEC: usize = 0; // kp_proc.p_un.p_starttime.tv_sec: i64
const KP_STARTTIME_USEC: usize = 8; // kp_proc.p_un.p_starttime.tv_usec: i32
const KP_PID: usize = 40; // kp_proc.p_pid: i32
const KP_PPID: usize = 560; // kp_eproc.e_ppid: i32

#[derive(Debug, Clone, Copy)]
struct Kinfo {
    pid: u32,
    ppid: u32,
    start: ProcStart,
}

fn parse_kinfo(b: &[u8]) -> Option<Kinfo> {
    let i32_at = |o: usize| Some(i32::from_ne_bytes(b.get(o..o + 4)?.try_into().ok()?));
    let i64_at = |o: usize| Some(i64::from_ne_bytes(b.get(o..o + 8)?.try_into().ok()?));
    let sec = i64_at(KP_STARTTIME_SEC)?;
    let usec = i64::from(i32_at(KP_STARTTIME_USEC)?);
    Some(Kinfo {
        pid: u32::try_from(i32_at(KP_PID)?).ok()?,
        ppid: u32::try_from(i32_at(KP_PPID)?).ok()?,
        start: ProcStart {
            epoch_ms: sec * 1000 + usec / 1000,
            ticks: None,
        },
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

/// Every process's `kinfo_proc`, in one call (as `ps -A`).
fn all_kinfo() -> Vec<Kinfo> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL];
    for _ in 0..3 {
        let Some(need) = sysctl(&mut mib, None) else {
            return Vec::new();
        };
        // Room for processes started between the two calls; ENOMEM (too small) retries.
        let mut buf = vec![0u8; need + need / 8 + 16 * KINFO_PROC_SIZE];
        if let Some(n) = sysctl(&mut mib, Some(&mut buf)) {
            let (rows, _) = buf[..n].as_chunks::<KINFO_PROC_SIZE>();
            return rows.iter().filter_map(|r| parse_kinfo(r)).collect();
        }
    }
    Vec::new()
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

/// argv of `pid` via `KERN_PROCARGS2`, reusing `buf` across calls. Same-user processes only
/// (others give EINVAL/EPERM → None).
fn procargs2(pid: u32, buf: &mut Vec<u8>) -> Option<Vec<String>> {
    let p = c_pid(pid)?;
    buf.resize(argmax(), 0);
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, p];
    let n = sysctl(&mut mib, Some(buf))?;
    parse_procargs2(&buf[..n])
}

/// `KERN_PROCARGS2` layout: `int argc`, the exec path, NUL padding, then argc NUL-terminated
/// strings (then the environment, which is ignored).
fn parse_procargs2(b: &[u8]) -> Option<Vec<String>> {
    let argc = usize::try_from(i32::from_ne_bytes(b.get(..4)?.try_into().ok()?)).ok()?;
    let rest = &b[4..];
    let path_end = rest.iter().position(|&c| c == 0)?;
    let start = rest[path_end..].iter().position(|&c| c != 0)? + path_end;
    Some(
        rest[start..]
            .split(|&c| c == 0)
            .take(argc)
            .map(|a| String::from_utf8_lossy(a).into_owned())
            .collect(),
    )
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

fn exe(pid: u32) -> Option<PathBuf> {
    let p = c_pid(pid)?;
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let cap = u32::try_from(buf.len()).ok()?;
    // SAFETY: `buf` is valid for `cap` writable bytes; proc_pidpath writes at most that many.
    let n = unsafe { libc::proc_pidpath(p, buf.as_mut_ptr().cast(), cap) };
    let n = usize::try_from(n).ok().filter(|&n| n > 0)?;
    path_from(buf[..n].iter().copied())
}

fn cwd(pid: u32) -> Option<PathBuf> {
    let p = c_pid(pid)?;
    // SAFETY: proc_vnodepathinfo is plain integers and char arrays; all-zero is a valid value.
    let mut info: libc::proc_vnodepathinfo = unsafe { std::mem::zeroed() };
    let size = c_int::try_from(size_of::<libc::proc_vnodepathinfo>()).ok()?;
    // SAFETY: `info` is valid for `size` writable bytes.
    let n = unsafe {
        libc::proc_pidinfo(
            p,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            ptr::from_mut(&mut info).cast(),
            size,
        )
    };
    if n != size {
        return None;
    }
    vip_path(&info.pvi_cdir)
}

// ---------------------------------------------------------------- open files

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
/// skipped). None when the fd list is unreadable (gone, another user's, or no fds at all:
/// libproc returns 0 for both).
fn open_files(pid: u32) -> Option<Vec<PathBuf>> {
    let p = c_pid(pid)?;
    let entry = size_of::<libc::proc_fdinfo>();
    // SAFETY: a null buffer asks for the byte size the fd list needs.
    let need = unsafe { libc::proc_pidinfo(p, libc::PROC_PIDLISTFDS, 0, ptr::null_mut(), 0) };
    let need = usize::try_from(need).ok().filter(|&n| n > 0)?;
    let cap = need / entry + 16; // room for fds opened between the two calls
    let mut fds = vec![
        libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0
        };
        cap
    ];
    let bytes = c_int::try_from(cap * entry).ok()?;
    // SAFETY: `fds` is valid for `bytes` writable bytes; the kernel writes whole entries.
    let got =
        unsafe { libc::proc_pidinfo(p, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), bytes) };
    let got = usize::try_from(got).ok().filter(|&n| n > 0)?;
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
    use std::process::Command;

    fn bsdinfo(pid: u32) -> libc::proc_bsdinfo {
        // SAFETY: proc_bsdinfo is plain integers and char arrays; all-zero is valid.
        let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
        let size = size_of::<libc::proc_bsdinfo>() as c_int;
        // SAFETY: `info` is valid for `size` writable bytes.
        let n = unsafe {
            libc::proc_pidinfo(
                pid as c_int,
                libc::PROC_PIDTBSDINFO,
                0,
                ptr::from_mut(&mut info).cast(),
                size,
            )
        };
        assert_eq!(n, size);
        info
    }

    #[test]
    fn kinfo_offsets_match_proc_bsdinfo() {
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        for pid in [std::process::id(), child.id()] {
            let k = kinfo(pid).unwrap();
            let b = bsdinfo(pid);
            assert_eq!(k.pid, b.pbi_pid);
            assert_eq!(k.ppid, b.pbi_ppid);
            let ms = b.pbi_start_tvsec as i64 * 1000 + b.pbi_start_tvusec as i64 / 1000;
            assert_eq!(k.start.epoch_ms, ms);
        }
        child.kill().unwrap();
        child.wait().unwrap();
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
        let mut child = Command::new("sleep").arg("30").spawn().unwrap();
        for pid in [std::process::id(), child.id()] {
            let out = Command::new("ps")
                .args(["-o", "lstart=", "-p", &pid.to_string()])
                .env("TZ", "UTC0")
                .env("LC_ALL", "C")
                .output()
                .unwrap();
            let lstart = String::from_utf8(out.stdout).unwrap();
            let ms = kinfo(pid).unwrap().start.epoch_ms;
            assert_eq!(asctime_utc(ms.div_euclid(1000)), lstart.trim(), "pid {pid}");
        }
        child.kill().unwrap();
        child.wait().unwrap();
    }

    #[test]
    fn procargs2_parsing() {
        let mut b = 2i32.to_ne_bytes().to_vec();
        b.extend_from_slice(b"/bin/x\0\0\0\0x\0a b\0HOME=/h\0");
        assert_eq!(parse_procargs2(&b), Some(vec!["x".into(), "a b".into()]));
        let mut b = 0i32.to_ne_bytes().to_vec();
        b.extend_from_slice(b"/bin/x\0\0ENV=1\0");
        assert_eq!(parse_procargs2(&b), Some(vec![]));
        assert_eq!(parse_procargs2(b"\x01\0"), None);
    }
}
