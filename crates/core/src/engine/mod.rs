//! The refresh loop (spec §3 Engine, as ccsessiond `daemon.py`), phase 2: live files every
//! `LIVE_POLL`, transcripts every `INDEX_POLL`, the process table on a live-set change or every
//! `PROCS_POLL`, a cold index scan off the live path with `prime()` first, and snapshots published
//! on a watch channel. Phase 1 has only the snapshot type.

use serde::{Deserialize, Serialize};

use crate::model::{LiveSession, Session};

/// What the engine publishes, and what `switchyard --once --json` prints.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    /// Sessions with a running process (ccsessiond `/v1/live`).
    pub live: Vec<LiveSession>,
    /// Every indexed session (ccsessiond `/v1/sessions`, minus `status`, which lives in `live`).
    pub sessions: Vec<Session>,
}

impl Snapshot {
    pub fn empty() -> Self {
        Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_snapshot_serialises_to_two_empty_lists() {
        let v = serde_json::to_value(Snapshot::empty()).unwrap();
        assert_eq!(v, serde_json::json!({ "live": [], "sessions": [] }));
    }
}
