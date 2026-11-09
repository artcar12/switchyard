//! Change notifications for folders (SY-44.11; plugin design §5 Host services): the engine indexes
//! a reader when something under its read roots changed instead of every `INDEX_POLL`. FSEvents
//! on macOS (one stream per reader, delivered on its own dispatch queue), inotify on Linux (a
//! watch per folder, new folders added as they appear; written to the design, checked in
//! SY-44.9), nothing elsewhere.
//!
//! A watch reports only that something changed under one of its roots, and which root. It never
//! says what changed: the reader's own scan finds that, as on the timer. `Lost` means the watch
//! can no longer be trusted (a root was moved or deleted, the kernel ran out of watches); the
//! engine then goes back to the timer for that reader and tries a new watch later.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// What a watch tells its sink.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Something changed under `roots[i]` (or, events having been dropped, may have).
    Changed(usize),
    /// The watch stopped being complete: why.
    Lost(String),
}

pub type Sink = Arc<dyn Fn(Event) + Send + Sync>;

/// A running watch; dropping it stops it (no event is delivered after `drop` returns).
pub struct Watch {
    _imp: imp::Stream,
}

impl Watch {
    /// Watch every folder under each of `roots` (each an existing folder on a file system that
    /// sends notifications), events coalesced over `latency`. `Err` says why it can't: the
    /// caller polls instead.
    pub fn new(roots: &[PathBuf], latency: Duration, sink: Sink) -> Result<Watch, String> {
        if roots.is_empty() {
            return Err("no folders to watch".into());
        }
        for r in roots {
            usable(r)?;
        }
        Ok(Watch {
            _imp: imp::Stream::new(roots, latency, sink)?,
        })
    }
}

/// Why `root` can't be watched, if it can't: it isn't a folder, or it's on a file system that
/// doesn't send notifications (a network mount).
pub fn usable(root: &Path) -> Result<(), String> {
    match std::fs::metadata(root) {
        Ok(m) if m.is_dir() => {}
        Ok(_) => return Err(format!("{} isn't a folder", root.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(format!("{} isn't there yet", root.display()));
        }
        Err(e) => return Err(format!("{}: {}", root.display(), e.kind())),
    }
    if !local(root) {
        return Err(format!(
            "{} is on a file system that doesn't send changes",
            root.display()
        ));
    }
    Ok(())
}

/// Whether `root` is on a local file system (one that sends change notifications).
#[cfg(target_os = "macos")]
fn local(root: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(root.as_os_str().as_bytes()) else {
        return false;
    };
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is a NUL-terminated path and `st` has room for a `statfs`.
    if unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: filled by the call above, which returned 0.
    let st = unsafe { st.assume_init() };
    st.f_flags & libc::MNT_LOCAL as u32 != 0
}

/// Whether `root` is on a local file system: not one of the network or FUSE types inotify can't
/// see other machines' (or the daemon's) writes on.
#[cfg(target_os = "linux")]
fn local(root: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    const REMOTE: &[u32] = &[
        0x6969,     // NFS
        0xff534d42, // CIFS
        0xfe534d42, // SMB2
        0x517b,     // SMB
        0x65735546, // FUSE
        0x01021997, // 9P
    ];
    let Ok(c) = std::ffi::CString::new(root.as_os_str().as_bytes()) else {
        return false;
    };
    let mut st = std::mem::MaybeUninit::<libc::statfs>::uninit();
    // SAFETY: `c` is a NUL-terminated path and `st` has room for a `statfs`.
    if unsafe { libc::statfs(c.as_ptr(), st.as_mut_ptr()) } != 0 {
        return false;
    }
    // SAFETY: filled by the call above, which returned 0.
    // `f_type`'s type differs by target (i64, i32, u32); the magics are 32-bit, so compare the
    // low 32 bits (a negative i32 such as CIFS's matches too).
    #[allow(clippy::unnecessary_cast)]
    let kind = unsafe { st.assume_init() }.f_type as u32;
    !REMOTE.contains(&kind)
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn local(_: &Path) -> bool {
    false
}

#[cfg(target_os = "macos")]
mod imp {
    //! FSEvents through CoreServices, the stream scheduled on a serial dispatch queue of its own.

    use super::{Event, Sink};
    use std::ffi::{c_char, c_void};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    type CFRef = *const c_void;
    type Stream_ = *mut c_void;
    type Queue = *mut c_void;

    #[repr(C)]
    struct Context {
        version: isize,
        info: *mut c_void,
        retain: *const c_void,
        release: *const c_void,
        copy_description: *const c_void,
    }

    type Callback = extern "C" fn(Stream_, *mut c_void, usize, *mut c_void, *const u32, *const u64);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFTypeArrayCallBacks: c_void;
        fn CFStringCreateWithBytes(
            alloc: CFRef,
            bytes: *const u8,
            len: isize,
            encoding: u32,
            external: u8,
        ) -> CFRef;
        fn CFArrayCreate(alloc: CFRef, values: *const CFRef, n: isize, cb: *const c_void) -> CFRef;
        fn CFRelease(r: CFRef);
    }

    #[link(name = "CoreServices", kind = "framework")]
    unsafe extern "C" {
        fn FSEventStreamCreate(
            alloc: CFRef,
            cb: Callback,
            ctx: *const Context,
            paths: CFRef,
            since: u64,
            latency: f64,
            flags: u32,
        ) -> Stream_;
        fn FSEventStreamSetDispatchQueue(s: Stream_, q: Queue);
        fn FSEventStreamStart(s: Stream_) -> u8;
        fn FSEventStreamStop(s: Stream_);
        fn FSEventStreamInvalidate(s: Stream_);
        fn FSEventStreamRelease(s: Stream_);
    }

    unsafe extern "C" {
        fn dispatch_queue_create(label: *const c_char, attr: *const c_void) -> Queue;
        fn dispatch_sync_f(q: Queue, ctx: *mut c_void, f: extern "C" fn(*mut c_void));
        fn dispatch_release(q: Queue);
    }

    const UTF8: u32 = 0x0800_0100;
    const SINCE_NOW: u64 = u64::MAX;
    const WATCH_ROOT: u32 = 0x04;
    /// Event flags meaning events were coalesced or dropped: everything may have changed.
    const MUST_SCAN_SUBDIRS: u32 = 0x01;
    const USER_DROPPED: u32 = 0x02;
    const KERNEL_DROPPED: u32 = 0x04;
    const ROOT_CHANGED: u32 = 0x20;
    const UNMOUNT: u32 = 0x80;

    /// What the callback gets: the sink and the roots, as bytes with a trailing `/`.
    struct Info {
        sink: Sink,
        roots: Vec<Vec<u8>>,
    }

    pub struct Stream {
        stream: Stream_,
        queue: Queue,
        info: *mut Info,
        /// `FSEventStreamStart` succeeded (only a started stream is stopped).
        started: bool,
    }

    // SAFETY: the stream and queue are used only from `drop`, which owns them; the callback runs
    // on the queue and reads `info` only, which is `Send + Sync` (`Sink` is).
    unsafe impl Send for Stream {}

    extern "C" fn callback(
        _: Stream_,
        info: *mut c_void,
        n: usize,
        paths: *mut c_void,
        flags: *const u32,
        _: *const u64,
    ) {
        // SAFETY: `info` is the `Info` this stream was created with, alive until `drop` has
        // drained the queue; `paths` and `flags` hold `n` entries (FSEvents' contract).
        let info = unsafe { &*(info as *const Info) };
        let paths = unsafe { std::slice::from_raw_parts(paths as *const *const c_char, n) };
        let flags = unsafe { std::slice::from_raw_parts(flags, n) };
        let mut hit = vec![false; info.roots.len()];
        for (p, f) in paths.iter().zip(flags) {
            if f & (ROOT_CHANGED | UNMOUNT) != 0 {
                (info.sink)(Event::Lost(
                    "a watched folder was moved, deleted or unmounted".into(),
                ));
                return;
            }
            // SAFETY: each entry is a NUL-terminated path.
            let mut p = unsafe { std::ffi::CStr::from_ptr(*p) }.to_bytes().to_vec();
            if p.last() != Some(&b'/') {
                p.push(b'/');
            }
            // Every root that holds it (a root inside another, both). Events dropped or
            // coalesced above the roots (their path can be a parent, or `/`), or a path under
            // none of them, may be any root's.
            let mut any = false;
            if f & (MUST_SCAN_SUBDIRS | USER_DROPPED | KERNEL_DROPPED) == 0 {
                for (i, r) in info.roots.iter().enumerate() {
                    if p.starts_with(r) {
                        hit[i] = true;
                        any = true;
                    }
                }
            }
            if !any {
                hit.iter_mut().for_each(|h| *h = true);
            }
        }
        for (i, h) in hit.into_iter().enumerate() {
            if h {
                (info.sink)(Event::Changed(i));
            }
        }
    }

    extern "C" fn noop(_: *mut c_void) {}

    fn with_slash(p: &Path) -> Vec<u8> {
        let mut b = p.as_os_str().as_bytes().to_vec();
        if b.last() != Some(&b'/') {
            b.push(b'/');
        }
        b
    }

    impl Stream {
        pub fn new(roots: &[PathBuf], latency: Duration, sink: Sink) -> Result<Stream, String> {
            // FSEvents reports real paths: the roots are compared in their canonical form.
            let real: Vec<PathBuf> = roots
                .iter()
                .map(|r| std::fs::canonicalize(r).unwrap_or_else(|_| r.clone()))
                .collect();
            let info = Box::into_raw(Box::new(Info {
                sink,
                roots: real.iter().map(|r| with_slash(r)).collect(),
            }));
            // SAFETY: plain CoreFoundation calls on values made here; every object created is
            // released on every path out.
            unsafe {
                let strings: Vec<CFRef> = real
                    .iter()
                    .map(|r| {
                        let b = r.as_os_str().as_bytes();
                        CFStringCreateWithBytes(
                            std::ptr::null(),
                            b.as_ptr(),
                            b.len() as isize,
                            UTF8,
                            0,
                        )
                    })
                    .collect();
                if strings.iter().any(|s| s.is_null()) {
                    strings
                        .iter()
                        .filter(|s| !s.is_null())
                        .for_each(|s| CFRelease(*s));
                    drop(Box::from_raw(info));
                    return Err("a folder name isn't valid text".into());
                }
                let array = CFArrayCreate(
                    std::ptr::null(),
                    strings.as_ptr(),
                    strings.len() as isize,
                    &kCFTypeArrayCallBacks,
                );
                for s in &strings {
                    CFRelease(*s);
                }
                if array.is_null() {
                    drop(Box::from_raw(info));
                    return Err("can't make the folder list".into());
                }
                let ctx = Context {
                    version: 0,
                    info: info as *mut c_void,
                    retain: std::ptr::null(),
                    release: std::ptr::null(),
                    copy_description: std::ptr::null(),
                };
                let stream = FSEventStreamCreate(
                    std::ptr::null(),
                    callback,
                    &ctx,
                    array,
                    SINCE_NOW,
                    latency.as_secs_f64(),
                    WATCH_ROOT,
                );
                CFRelease(array);
                if stream.is_null() {
                    drop(Box::from_raw(info));
                    return Err("FSEvents refused the stream".into());
                }
                let queue = dispatch_queue_create(c"switchyard.watch".as_ptr(), std::ptr::null());
                if queue.is_null() {
                    FSEventStreamRelease(stream);
                    drop(Box::from_raw(info));
                    return Err("can't make a dispatch queue".into());
                }
                FSEventStreamSetDispatchQueue(stream, queue);
                let mut out = Stream {
                    stream,
                    queue,
                    info,
                    started: true,
                };
                if FSEventStreamStart(stream) == 0 {
                    // `drop` invalidates and frees it all (no stop: it never started).
                    out.started = false;
                    return Err("FSEvents didn't start the stream".into());
                }
                Ok(out)
            }
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            // SAFETY: the objects `new` made; after stop and invalidate no callback is queued,
            // and the empty `dispatch_sync_f` waits out one already running, so `info` is free.
            unsafe {
                if self.started {
                    FSEventStreamStop(self.stream);
                }
                FSEventStreamInvalidate(self.stream);
                dispatch_sync_f(self.queue, std::ptr::null_mut(), noop);
                FSEventStreamRelease(self.stream);
                dispatch_release(self.queue);
                drop(Box::from_raw(self.info));
            }
        }
    }
}

#[cfg(target_os = "linux")]
mod imp {
    //! inotify, one watch per folder (inotify isn't recursive), read on a thread of its own that
    //! adds a watch for each folder made under a root. Events are gathered over `latency` before
    //! they're told. Written to the design; checked on Linux in SY-44.9.

    use super::{Event, Sink};
    use std::collections::HashMap;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    const MASK: u32 = libc::IN_CREATE
        | libc::IN_DELETE
        | libc::IN_MODIFY
        | libc::IN_CLOSE_WRITE
        | libc::IN_MOVED_FROM
        | libc::IN_MOVED_TO
        | libc::IN_ATTRIB
        | libc::IN_DELETE_SELF
        | libc::IN_MOVE_SELF
        | libc::IN_ONLYDIR;

    /// The most folders one watch covers; past it the watch is refused, and the reader polls.
    const FOLDERS_MAX: usize = 65_536;

    pub struct Stream {
        stop: Arc<AtomicBool>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    struct State {
        fd: i32,
        /// Watch descriptor: (its folder, the root it's under).
        wds: HashMap<i32, (PathBuf, usize)>,
    }

    impl State {
        fn add(&mut self, dir: &Path, root: usize) -> Result<(), String> {
            let mut stack = vec![dir.to_path_buf()];
            while let Some(d) = stack.pop() {
                if self.wds.len() >= FOLDERS_MAX {
                    return Err(format!("more than {FOLDERS_MAX} folders to watch"));
                }
                let Ok(c) = std::ffi::CString::new(d.as_os_str().as_bytes()) else {
                    continue;
                };
                // SAFETY: `fd` is this state's inotify descriptor and `c` a NUL-terminated path.
                let wd = unsafe { libc::inotify_add_watch(self.fd, c.as_ptr(), MASK) };
                if wd < 0 {
                    let e = std::io::Error::last_os_error();
                    if e.raw_os_error() == Some(libc::ENOSPC) {
                        return Err("the system's inotify watch limit is reached".into());
                    }
                    // Gone since it was listed, or unreadable: the scan reports those.
                    continue;
                }
                self.wds.insert(wd, (d.clone(), root));
                if let Ok(rd) = std::fs::read_dir(&d) {
                    for e in rd.flatten() {
                        if e.file_type().is_ok_and(|t| t.is_dir()) {
                            stack.push(e.path());
                        }
                    }
                }
            }
            Ok(())
        }
    }

    impl Drop for State {
        fn drop(&mut self) {
            // SAFETY: the descriptor this state opened, closed once.
            unsafe { libc::close(self.fd) };
        }
    }

    impl Stream {
        pub fn new(roots: &[PathBuf], latency: Duration, sink: Sink) -> Result<Stream, String> {
            // SAFETY: no arguments but flags.
            let fd = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
            if fd < 0 {
                return Err(format!("inotify: {}", std::io::Error::last_os_error()));
            }
            let mut st = State {
                fd,
                wds: HashMap::new(),
            };
            let roots: Vec<PathBuf> = roots.to_vec();
            for (i, r) in roots.iter().enumerate() {
                st.add(r, i)?;
            }
            let stop = Arc::new(AtomicBool::new(false));
            let theirs = Arc::clone(&stop);
            let thread = std::thread::Builder::new()
                .name("switchyard-watch".into())
                .spawn(move || run(st, roots, latency, sink, theirs))
                .map_err(|e| format!("can't start the watch thread: {e}"))?;
            Ok(Stream {
                stop,
                thread: Some(thread),
            })
        }
    }

    fn run(
        mut st: State,
        roots: Vec<PathBuf>,
        latency: Duration,
        sink: Sink,
        stop: Arc<AtomicBool>,
    ) {
        let mut buf = vec![0u8; 64 * 1024];
        let mut hit = vec![false; roots.len()];
        let mut first: Option<Instant> = None;
        while !stop.load(Ordering::Relaxed) {
            let mut pfd = libc::pollfd {
                fd: st.fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid `pollfd`; a 200 ms wait so `stop` is seen.
            unsafe { libc::poll(&mut pfd, 1, 200) };
            loop {
                // SAFETY: reads into `buf`, at most its length.
                let n = unsafe { libc::read(st.fd, buf.as_mut_ptr().cast(), buf.len()) };
                if n <= 0 {
                    break;
                }
                let mut at = 0usize;
                while at + std::mem::size_of::<libc::inotify_event>() <= n as usize {
                    // SAFETY: the kernel wrote whole events; the header is read unaligned.
                    let ev: libc::inotify_event =
                        unsafe { std::ptr::read_unaligned(buf.as_ptr().add(at).cast()) };
                    let name_at = at + std::mem::size_of::<libc::inotify_event>();
                    let name = &buf[name_at..name_at + ev.len as usize];
                    let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
                    at = name_at + ev.len as usize;
                    // Events were dropped, folders made meanwhile have no watch: the engine polls
                    // and starts a new watch over the whole tree.
                    if ev.mask & libc::IN_Q_OVERFLOW != 0 {
                        sink(Event::Lost("the inotify queue overflowed".into()));
                        return;
                    }
                    let Some((dir, root)) = st.wds.get(&ev.wd).cloned() else {
                        continue;
                    };
                    if ev.mask
                        & (libc::IN_DELETE_SELF
                            | libc::IN_MOVE_SELF
                            | libc::IN_UNMOUNT
                            | libc::IN_IGNORED)
                        != 0
                        && roots.contains(&dir)
                    {
                        sink(Event::Lost(format!(
                            "{} was moved, deleted or unmounted",
                            dir.display()
                        )));
                        return;
                    }
                    if ev.mask & libc::IN_IGNORED != 0 {
                        st.wds.remove(&ev.wd);
                    }
                    if ev.mask & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0
                        && ev.mask & libc::IN_ISDIR != 0
                    {
                        let sub = dir.join(std::ffi::OsStr::from_bytes(name));
                        if let Err(e) = st.add(&sub, root) {
                            sink(Event::Lost(e));
                            return;
                        }
                    }
                    // Every root that holds it (a root inside another shares its folders' watches).
                    let path = dir.join(std::ffi::OsStr::from_bytes(name));
                    for (i, r) in roots.iter().enumerate() {
                        if path.starts_with(r) {
                            hit[i] = true;
                        }
                    }
                    first.get_or_insert_with(Instant::now);
                }
            }
            if first.is_some_and(|t| t.elapsed() >= latency) {
                first = None;
                for (i, h) in hit.iter_mut().enumerate() {
                    if std::mem::take(h) {
                        sink(Event::Changed(i));
                    }
                }
            }
        }
    }

    impl Drop for Stream {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod imp {
    use super::Sink;
    use std::path::PathBuf;
    use std::time::Duration;

    pub struct Stream;

    impl Stream {
        pub fn new(_: &[PathBuf], _: Duration, _: Sink) -> Result<Stream, String> {
            Err("no change notifications on this OS".into())
        }
    }
}

#[cfg(all(test, any(target_os = "macos", target_os = "linux")))]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::Instant;

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sy-watch-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::canonicalize(&d).unwrap()
    }

    fn wait_for(got: &Mutex<Vec<Event>>, want: &Event) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if got.lock().unwrap().contains(want) {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_write_under_a_root_is_told_with_its_root_and_a_lost_root_says_so() {
        let t = tmp("roots");
        let (a, b) = (t.join("a"), t.join("b"));
        std::fs::create_dir_all(a.join("deep/er")).unwrap();
        std::fs::create_dir_all(&b).unwrap();
        let got = Arc::new(Mutex::new(Vec::new()));
        let theirs = Arc::clone(&got);
        let w = Watch::new(
            &[a.clone(), b.clone()],
            Duration::from_millis(50),
            Arc::new(move |e| theirs.lock().unwrap().push(e)),
        )
        .unwrap();
        std::fs::write(a.join("deep/er/x.jsonl"), "{}\n").unwrap();
        assert!(
            wait_for(&got, &Event::Changed(0)),
            "{:?}",
            got.lock().unwrap()
        );
        assert!(!got.lock().unwrap().contains(&Event::Changed(1)));
        std::fs::write(b.join("y"), "1").unwrap();
        assert!(wait_for(&got, &Event::Changed(1)));
        std::fs::remove_dir_all(&b).unwrap();
        assert!(got_lost(&got), "{:?}", got.lock().unwrap());
        drop(w);
        // Nothing after drop.
        let n = got.lock().unwrap().len();
        std::fs::write(a.join("z"), "1").unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(got.lock().unwrap().len(), n);
        let _ = std::fs::remove_dir_all(&t);
    }

    fn got_lost(got: &Mutex<Vec<Event>>) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if got
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, Event::Lost(_)))
            {
                return true;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        false
    }

    #[test]
    fn a_missing_root_or_a_file_is_refused_with_a_reason() {
        let t = tmp("refused");
        std::fs::write(t.join("f"), "1").unwrap();
        let sink: Sink = Arc::new(|_| {});
        let e = Watch::new(
            &[t.join("nope")],
            Duration::from_millis(50),
            Arc::clone(&sink),
        )
        .err()
        .unwrap();
        assert!(e.contains("isn't there yet"), "{e}");
        let e = Watch::new(&[t.join("f")], Duration::from_millis(50), Arc::clone(&sink))
            .err()
            .unwrap();
        assert!(e.contains("isn't a folder"), "{e}");
        assert!(Watch::new(&[], Duration::from_millis(50), sink).is_err());
        let _ = std::fs::remove_dir_all(&t);
    }
}
