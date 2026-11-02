//! The two same-start checks (plugin design §5 Host services), kept apart because they are
//! different rules:
//!
//! - [`same_start`] compares two reads of a process's start the host made itself, exactly (agy
//!   and opencode check a table row against a fresh read; `switchyard emit --agent-parent` in P7).
//! - [`recorded_matches`] compares a start an agent wrote down (Claude Code's `procStart`) with
//!   the host's read: whole seconds within `SAME_START_TOLERANCE_S` on macOS, exact ticks on
//!   Linux (see [`ProcStart`]).
//!
//! Merging them would let a reused pid pass the exact check within 2 s, or fail every Claude live
//! session on macOS. Plugins reach both through host services (`proc.same_start`,
//! `proc.matches_recorded`).

use super::{Platform, ProcStart};
use crate::constants::SAME_START_TOLERANCE_S;

/// A process start as an agent recorded it: the text or number it wrote.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Recorded<'a> {
    Text(&'a str),
    Int(i64),
}

/// Whether two host reads of a process's start are the same process start: Linux start ticks
/// when both have them (the epoch estimate moves with the clock), else the epoch ms (macOS
/// `p_starttime`, µs truncated to ms).
pub fn same_start(a: ProcStart, b: ProcStart) -> bool {
    match (a.ticks, b.ticks) {
        (Some(x), Some(y)) => x == y,
        _ => a.epoch_ms == b.epoch_ms,
    }
}

/// Whether an agent-recorded start is the start the host read (`real`), by this OS's rule.
pub fn recorded_matches(recorded: Recorded<'_>, real: Option<ProcStart>) -> bool {
    if cfg!(target_os = "linux") {
        recorded_linux(recorded, real)
    } else {
        recorded_mac(recorded, real)
    }
}

/// Whether `pid` runs and its start is the one recorded (`recorded_matches` against a fresh read).
pub fn matches_recorded(platform: &dyn Platform, pid: u32, recorded: Recorded<'_>) -> bool {
    platform.is_alive(pid) && recorded_matches(recorded, platform.start_time(pid))
}

/// macOS: Claude Code writes `procStart` as UTC asctime with whole seconds, from the kernel start
/// time truncated to the second; ccsession compares it with `ps -o lstart` within
/// `SAME_START_TOLERANCE_S`. Text that doesn't parse, and a number, never match.
pub(crate) fn recorded_mac(recorded: Recorded<'_>, real: Option<ProcStart>) -> bool {
    let (Recorded::Text(text), Some(ms)) = (recorded, real.and_then(|r| r.epoch_ms)) else {
        return false;
    };
    // Python-parity asctime parsing, shared with the Rust Claude reader until P6 moves it.
    let Some(secs) = crate::providers::claude_code::pytext::asctime_secs(text) else {
        return false;
    };
    secs.abs_diff(ms.div_euclid(1000)) <= SAME_START_TOLERANCE_S
}

/// Linux (phase 0 R2): the recorded start is `/proc/<pid>/stat` field 22 (start ticks since boot)
/// as a digit string or a number, compared exactly with the process's own field.
pub(crate) fn recorded_linux(recorded: Recorded<'_>, real: Option<ProcStart>) -> bool {
    let Some(ticks) = real.and_then(|r| r.ticks) else {
        return false;
    };
    match recorded {
        Recorded::Text(s) => s == ticks.to_string(),
        Recorded::Int(i) => u64::try_from(i) == Ok(ticks),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Recorded::{Int, Text};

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
        assert!(recorded_mac(Text("Thu Oct  1 12:00:00 2026"), real));
        assert!(recorded_mac(Text("Thu Oct  1 12:00:02 2026"), real));
        assert!(!recorded_mac(Text("Thu Oct  1 12:00:03 2026"), real));
        assert!(recorded_mac(Text("Thu Oct  1 11:59:58 2026"), real));
        assert!(!recorded_mac(Text("Thu Oct  1 11:00:00 2026"), real));
        assert!(!recorded_mac(Text("123456"), real));
        assert!(!recorded_mac(Int(1_790_856_000), real));
        assert!(!recorded_mac(Text("Thu Oct  1 12:00:00 2026"), None));
    }

    #[test]
    fn linux_proc_start_is_field_22_exactly() {
        let real = start(1_790_856_000_000, Some(4_242_424));
        assert!(recorded_linux(Text("4242424"), real));
        assert!(recorded_linux(Int(4_242_424), real));
        assert!(!recorded_linux(Text("4242425"), real));
        assert!(!recorded_linux(Text("04242424"), real));
        assert!(!recorded_linux(Text(" 4242424"), real));
        assert!(!recorded_linux(Text("Thu Oct  1 12:00:00 2026"), real));
        assert!(!recorded_linux(Text("4242424"), start(0, None)));
    }

    #[test]
    fn host_reads_compare_exactly() {
        let mac = |ms| ProcStart {
            epoch_ms: Some(ms),
            ticks: None,
        };
        assert!(same_start(mac(1_790_856_000_730), mac(1_790_856_000_730)));
        // A pid reused within the second (or within Claude's 2 s) is a different process.
        assert!(!same_start(mac(1_790_856_000_730), mac(1_790_856_000_731)));
        assert!(!same_start(mac(1_790_856_000_730), mac(1_790_856_001_730)));
        let linux = |ms, t| ProcStart {
            epoch_ms: Some(ms),
            ticks: Some(t),
        };
        // Linux goes by ticks: the epoch estimate moves when the clock is stepped.
        assert!(same_start(linux(1_000, 42), linux(2_000, 42)));
        assert!(!same_start(linux(1_000, 42), linux(1_000, 43)));
    }

    #[test]
    fn matches_recorded_needs_a_running_pid() {
        let p = super::super::native();
        let me = std::process::id();
        let real = p.start_time(me).expect("own start");
        let text = if cfg!(target_os = "linux") {
            real.ticks.unwrap().to_string()
        } else {
            // asctime of the start, truncated to the second.
            let secs = real.epoch_ms.unwrap().div_euclid(1000) as libc::time_t;
            let mut tm: libc::tm = unsafe { std::mem::zeroed() };
            // SAFETY: both pointers are valid for the call.
            unsafe { libc::gmtime_r(&secs, &mut tm) };
            let mut buf = [0u8; 64];
            // SAFETY: the format is NUL-terminated and the buffer is sized for the result.
            let n = unsafe {
                libc::strftime(
                    buf.as_mut_ptr().cast(),
                    buf.len(),
                    c"%a %b %e %H:%M:%S %Y".as_ptr(),
                    &tm,
                )
            };
            String::from_utf8_lossy(&buf[..n]).into_owned()
        };
        assert!(matches_recorded(&p, me, Text(&text)));
        assert!(!matches_recorded(&p, u32::MAX >> 1, Text(&text)));
    }
}
