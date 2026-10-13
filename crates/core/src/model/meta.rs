//! What the user adds to a session or project: pins, done marks, tags, a note and a hold. Stored
//! per machine (spec §2 Dashboard).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// Whether a meta entry belongs to a project or to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum MetaKind {
    Project,
    Session,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct UserMeta {
    pub pinned: bool,
    pub done: bool,
    pub tags: Vec<String>,
    pub note: String,
    /// Last change, epoch ms.
    pub updated: Option<i64>,
    /// When the session was held (SY-42: parked on something Switchyard can't see), epoch ms;
    /// absent when it isn't. The hold clears itself once the session goes busy after this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub held_at: Option<i64>,
    /// What the hold waits on; absent when not held or held without a note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hold_note: Option<String>,
}

impl UserMeta {
    /// Hold the session as of `now`, keeping an existing hold's time. A `note` replaces the old
    /// one (a blank one clears it); `None` keeps it.
    pub fn hold(&mut self, now: i64, note: Option<String>) {
        self.held_at = Some(self.held_at.unwrap_or(now));
        if let Some(n) = note {
            self.hold_note = Some(n).filter(|n| !n.trim().is_empty());
        }
    }

    /// Clear the hold and its note.
    pub fn unhold(&mut self) {
        self.held_at = None;
        self.hold_note = None;
    }
}
