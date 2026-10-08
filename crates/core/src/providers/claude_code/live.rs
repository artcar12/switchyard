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
