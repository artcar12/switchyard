//! Fixed values from spec §3, taken from ccsession (`reader.py`, `daemon.py`).

use std::time::Duration;

/// Max difference, in seconds, between a live file's process start and the process's real start
/// for the two to count as the same process (ccsession `_same_start`). Linux compares
/// `/proc/<pid>/stat` start ticks exactly instead (phase 0 R2).
pub const SAME_START_TOLERANCE_S: u64 = 2;

/// Between reads of the live files (`~/.claude/sessions`), rewritten in place.
pub const LIVE_POLL: Duration = Duration::from_millis(500);

/// Between transcript and desktop-record scans.
pub const INDEX_POLL: Duration = Duration::from_secs(2);

/// Between process-table reads while the live id set hasn't changed (owner resolution).
pub const PROCS_POLL: Duration = Duration::from_secs(10);

/// Characters kept from a title.
pub const TITLE_CLIP: usize = 120;

/// Characters kept from a prompt or reply (ccsession `SNIPPET`).
pub const PROMPT_CLIP: usize = 280;

/// Characters kept from a hold's note (SY-42); the panel's and the drawer's note inputs stop
/// there too.
pub const HOLD_NOTE_MAX: usize = 200;

/// A session with no repo cwd is attributed to the project its tool calls touched at least this
/// often.
pub const MIN_PATH_MENTIONS: u32 = 3;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_match_spec() {
        assert_eq!(SAME_START_TOLERANCE_S, 2);
        assert_eq!(LIVE_POLL, Duration::from_millis(500));
        assert_eq!(INDEX_POLL, Duration::from_secs(2));
        assert_eq!(PROCS_POLL, Duration::from_secs(10));
        assert_eq!(TITLE_CLIP, 120);
        assert_eq!(PROMPT_CLIP, 280);
        assert_eq!(HOLD_NOTE_MAX, 200);
        assert_eq!(MIN_PATH_MENTIONS, 3);
    }
}
