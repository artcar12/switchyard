//! Live files: `<claude_dir>/sessions/<pid>.json`, one per running Claude Code process (ccsession
//! `read_live`, `live_status`, `is_live`, `same_start`).

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::pyjson::{self, Json, get, get_str};
use super::pytext::{asctime_secs, glob1, to_ms};
use crate::constants::SAME_START_TOLERANCE_S;
use crate::model::LiveStatus;
use crate::platform::{Platform, ProcStart};

/// One live file, read.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LiveFile {
    pub id: String,
    pub host_session_id: Option<String>,
    pub pid: u32,
    pub cwd: Option<String>,
    /// The file's `name`.
    pub title: Option<String>,
    pub status: LiveStatus,
    pub waiting_for: Option<String>,
    pub entrypoint: Option<String>,
    pub started: Option<i64>,
    pub status_since: Option<i64>,
}

/// ccsession `live_status`: `shell` (a background shell still running after the turn) is busy;
/// anything not known is unknown.
pub(crate) fn live_status(raw: Option<&str>) -> LiveStatus {
    match raw {
        Some("shell" | "busy") => LiveStatus::Busy,
        Some("waiting") => LiveStatus::Waiting,
        Some("idle") => LiveStatus::Idle,
        _ => LiveStatus::Unknown,
    }
}

/// macOS: Claude Code writes `procStart` as UTC asctime with whole seconds, from the kernel start
/// time truncated to the second; ccsession compares it with `ps -o lstart` within
/// `SAME_START_TOLERANCE_S`. A `procStart` that doesn't parse never matches.
pub(crate) fn same_start_mac(proc_start: &Json, real: Option<ProcStart>) -> bool {
    let (Some(text), Some(ms)) = (proc_start.as_str(), real.and_then(|r| r.epoch_ms)) else {
        return false;
    };
    let Some(secs) = asctime_secs(text) else {
        return false;
    };
    secs.abs_diff(ms.div_euclid(1000)) <= SAME_START_TOLERANCE_S
}

/// Linux (phase 0 R2): `procStart` is `/proc/<pid>/stat` field 22 (start ticks since boot) as a
/// digit string, compared exactly with the process's own field.
pub(crate) fn same_start_linux(proc_start: &Json, real: Option<ProcStart>) -> bool {
    let Some(ticks) = real.and_then(|r| r.ticks) else {
        return false;
    };
    match proc_start {
        Json::Str(s) => *s == ticks.to_string(),
        Json::Int(i) => u64::try_from(*i) == Ok(ticks),
        _ => false,
    }
}

/// ccsession `is_live`: the pid is alive and, when the file has a (truthy) `procStart`, it is this
/// process's start (a mismatch means the pid was reused). No `procStart`: kept on the pid alone.
pub(crate) fn is_live(platform: &dyn Platform, pid: u32, proc_start: Option<&Json>) -> bool {
    if !platform.is_alive(pid) {
        return false;
    }
    let Some(ps) = proc_start.filter(|p| p.truthy()) else {
        return true;
    };
    let real = platform.start_time(pid);
    if cfg!(target_os = "linux") {
        same_start_linux(ps, real)
    } else {
        same_start_mac(ps, real)
    }
}

/// The pid as ccsession's `os.kill(int(pid), 0)` would take it, for the values a live file holds
/// (an integer). Other shapes are dropped here, where ccsession would coerce or raise.
fn pid_of(v: Option<&Json>) -> Option<u32> {
    match v? {
        Json::Int(i) => u32::try_from(*i).ok().filter(|&p| p > 0),
        _ => None,
    }
}

/// What reading the live files ran into.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LiveFailures {
    /// Files that couldn't be read or parsed, or weren't a JSON object (a file being written,
    /// usually). The file's last good content is used.
    pub files: Vec<PathBuf>,
    /// Files skipped for a value: a `pid` that isn't a positive integer, or (for a running pid)
    /// no non-empty string `sessionId`.
    pub skipped: Vec<PathBuf>,
    /// The sessions dir, when it couldn't be listed: the files last read are used.
    pub unreadable: Vec<PathBuf>,
}

/// The last good content of each live file, by path.
pub(crate) type LiveCache = HashMap<PathBuf, Json>;

/// ccsession `read_live`: the live sessions whose process is running.
///
/// Unlike ccsession, a file that can't be parsed (caught mid-write) is read as its last good
/// content, and when the dir can't be listed the files last read are used, so a live session
/// doesn't drop out for one poll.
pub(crate) fn read_live(
    sessions_dir: &Path,
    platform: &dyn Platform,
    cache: &mut LiveCache,
    failures: &mut LiveFailures,
) -> Vec<LiveFile> {
    let mut failed = Vec::new();
    let mut paths = glob1(sessions_dir, "", ".json", false, &mut failed);
    if !failed.is_empty() {
        paths.extend(
            cache
                .keys()
                .filter(|p| !paths.contains(p))
                .cloned()
                .collect::<Vec<_>>(),
        );
        paths.sort();
        failures.unreadable = failed;
    }
    cache.retain(|p, _| paths.contains(p));
    let mut out = Vec::new();
    for path in paths {
        let read = crate::providers::read_regular(&path);
        // Gone since the listing (the read's stat says so), or not a regular file (a FIFO would
        // block): nothing to keep.
        let gone = match &read {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => failures.unreadable.is_empty(),
            Err(e) => crate::providers::not_regular(e),
            Ok(_) => false,
        };
        let fresh = read
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|t| pyjson::loads(&t).ok())
            .filter(Json::is_obj);
        let d = match fresh {
            Some(d) => {
                cache.insert(path.clone(), d);
                &cache[&path]
            }
            None => {
                if gone {
                    cache.remove(&path);
                    continue;
                }
                failures.files.push(path.clone());
                match cache.get(&path) {
                    Some(d) => d,
                    None => continue,
                }
            }
        };
        let d = Some(d);
        let Some(pid) = pid_of(get(d, "pid")) else {
            failures.skipped.push(path);
            continue;
        };
        if !is_live(platform, pid, get(d, "procStart")) {
            continue;
        }
        let Some(id) = get_str(d, "sessionId").filter(|s| !s.is_empty()) else {
            failures.skipped.push(path);
            continue;
        };
        let waiting_for = match get(d, "waitingFor") {
            Some(Json::Str(s)) => Some(s.clone()),
            Some(wf) if wf.truthy() => Some(pyjson::dumps(wf)),
            _ => None,
        };
        let s = |k| get_str(d, k).map(str::to_owned);
        out.push(LiveFile {
            id: id.to_owned(),
            host_session_id: s("hostSessionId"),
            pid,
            cwd: s("cwd"),
            title: s("name"),
            status: live_status(get_str(d, "status")),
            waiting_for,
            entrypoint: s("entrypoint"),
            started: to_ms(get(d, "startedAt")),
            status_since: to_ms(get(d, "statusUpdatedAt"))
                .filter(|&ms| ms != 0)
                .or_else(|| to_ms(get(d, "startedAt"))),
        });
    }
    out
}

/// The most parents `session_of_ancestor` walks through (a cycle in a broken process table can't
/// loop it).
const ANCESTORS_MAX: usize = 64;

/// The Claude Code session that process `pid` runs under (SY-42, `switchyard hold --self`): from
/// `pid` up through its parents, the first process with a live file (`<sessions_dir>/<pid>.json`)
/// that names it and is live (`is_live`), as that file's `sessionId`, which is the session row's
/// id. `None` when no ancestor has one (the walk stops at pid 1, or at a pid whose parent can't
/// be read).
pub fn session_of_ancestor(
    sessions_dir: &Path,
    platform: &dyn Platform,
    pid: u32,
) -> Option<String> {
    let mut at = pid;
    for _ in 0..ANCESTORS_MAX {
        if at <= 1 {
            return None;
        }
        if let Some(id) = live_session_of(sessions_dir, platform, at) {
            return Some(id);
        }
        at = platform.parent_pid(at)?;
    }
    None
}

/// The `sessionId` of `pid`'s live file, when it has one that names it and is live.
fn live_session_of(sessions_dir: &Path, platform: &dyn Platform, pid: u32) -> Option<String> {
    let path = sessions_dir.join(format!("{pid}.json"));
    let bytes = crate::providers::read_regular(&path).ok()?;
    let d = pyjson::loads(&String::from_utf8(bytes).ok()?).ok()?;
    let d = Some(&d);
    if pid_of(get(d, "pid")) != Some(pid) || !is_live(platform, pid, get(d, "procStart")) {
        return None;
    }
    get_str(d, "sessionId")
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(t: &str) -> Json {
        pyjson::loads(t).unwrap()
    }

    fn start(ms: i64, ticks: Option<u64>) -> Option<ProcStart> {
        Some(ProcStart {
            epoch_ms: Some(ms),
            ticks,
        })
    }

    #[test]
    fn mac_proc_start_is_asctime_within_tolerance() {
        // 2026-10-01T12:00:00Z
        let real = start(1_790_856_000_730, None);
        assert!(same_start_mac(&j(r#""Thu Oct  1 12:00:00 2026""#), real));
        assert!(same_start_mac(&j(r#""Thu Oct  1 12:00:02 2026""#), real));
        assert!(!same_start_mac(&j(r#""Thu Oct  1 12:00:03 2026""#), real));
        assert!(same_start_mac(&j(r#""Thu Oct  1 11:59:58 2026""#), real));
        assert!(!same_start_mac(&j(r#""Thu Oct  1 11:00:00 2026""#), real));
        assert!(!same_start_mac(&j(r#""123456""#), real));
        assert!(!same_start_mac(&j("1790856000"), real));
        assert!(!same_start_mac(&j(r#""Thu Oct  1 12:00:00 2026""#), None));
    }

    #[test]
    fn linux_proc_start_is_field_22_exactly() {
        let real = start(1_790_856_000_000, Some(4_242_424));
        assert!(same_start_linux(&j(r#""4242424""#), real));
        assert!(same_start_linux(&j("4242424"), real));
        assert!(!same_start_linux(&j(r#""4242425""#), real));
        assert!(!same_start_linux(&j(r#""04242424""#), real));
        assert!(!same_start_linux(&j(r#"" 4242424""#), real));
        assert!(!same_start_linux(&j(r#""Thu Oct  1 12:00:00 2026""#), real));
        assert!(!same_start_linux(&j(r#""4242424""#), start(0, None)));
    }

    /// A process table: each pid's parent, and which pids run.
    struct Procs(HashMap<u32, u32>);

    impl Platform for Procs {
        fn is_alive(&self, pid: u32) -> bool {
            self.0.contains_key(&pid)
        }
        fn start_time(&self, _pid: u32) -> Option<ProcStart> {
            None
        }
        fn process_table(&self) -> Option<Vec<crate::platform::ProcInfo>> {
            None
        }
        fn parent_pid(&self, pid: u32) -> Option<u32> {
            self.0.get(&pid).copied()
        }
        fn arguments(&self, _pid: u32) -> Option<Vec<String>> {
            None
        }
        fn exe(&self, _pid: u32) -> Option<crate::platform::ProcPath> {
            None
        }
        fn cwd(&self, _pid: u32) -> Option<crate::platform::ProcPath> {
            None
        }
        fn open_files(&self, _pid: u32) -> Option<Vec<PathBuf>> {
            None
        }
    }

    #[test]
    fn the_session_is_found_through_the_parent_processes() {
        let dir = std::env::temp_dir().join(format!("switchyard-ancestor-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file =
            |pid: u32, body: &str| std::fs::write(dir.join(format!("{pid}.json")), body).unwrap();
        // hold (50) <- shell (40) <- claude (30) <- terminal (20) <- launchd (1); 60 is gone.
        let procs = Procs(HashMap::from([
            (50, 40),
            (40, 30),
            (30, 20),
            (20, 1),
            (1, 0),
        ]));
        assert_eq!(session_of_ancestor(&dir, &procs, 50), None, "no live file");
        file(
            30,
            r#"{"pid": 30, "sessionId": "s-held", "status": "busy"}"#,
        );
        assert_eq!(
            session_of_ancestor(&dir, &procs, 50).as_deref(),
            Some("s-held")
        );
        // The nearest one wins (a Claude session inside another's shell).
        file(40, r#"{"pid": 40, "sessionId": "s-inner"}"#);
        assert_eq!(
            session_of_ancestor(&dir, &procs, 50).as_deref(),
            Some("s-inner")
        );
        // A file for another pid, an empty id, a dead pid or a reused one (procStart doesn't
        // match) don't count.
        file(40, r#"{"pid": 41, "sessionId": "s-inner"}"#);
        assert_eq!(
            session_of_ancestor(&dir, &procs, 50).as_deref(),
            Some("s-held")
        );
        file(40, r#"{"pid": 40, "sessionId": ""}"#);
        assert_eq!(
            session_of_ancestor(&dir, &procs, 50).as_deref(),
            Some("s-held")
        );
        file(
            40,
            r#"{"pid": 40, "sessionId": "s-inner", "procStart": "Thu Oct  1 12:00:00 2026"}"#,
        );
        assert_eq!(
            session_of_ancestor(&dir, &procs, 50).as_deref(),
            Some("s-held")
        );
        file(30, "not json");
        assert_eq!(session_of_ancestor(&dir, &procs, 50), None);
        file(60, r#"{"pid": 60, "sessionId": "s-gone"}"#);
        assert_eq!(session_of_ancestor(&dir, &procs, 60), None, "not running");
        // A parent loop ends.
        let looped = Procs(HashMap::from([(7, 8), (8, 7)]));
        assert_eq!(session_of_ancestor(&dir, &looped, 7), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn statuses() {
        assert_eq!(live_status(Some("shell")), LiveStatus::Busy);
        assert_eq!(live_status(Some("waiting")), LiveStatus::Waiting);
        assert_eq!(live_status(Some("idle")), LiveStatus::Idle);
        assert_eq!(live_status(Some("busy")), LiveStatus::Busy);
        assert_eq!(live_status(Some("error")), LiveStatus::Unknown);
        assert_eq!(live_status(None), LiveStatus::Unknown);
    }
}
