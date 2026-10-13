//! What the user adds to a session or project: pins, done marks, tags, a note and a hold. Stored
//! per machine (spec §2 Dashboard).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::constants::HOLD_NOTE_MAX;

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
    /// absent when it isn't. The hold clears itself once the session gets a prompt after this
    /// (`Session::last_prompt_at`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub held_at: Option<i64>,
    /// What the hold waits on; absent when not held or held without a note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hold_note: Option<String>,
}

impl UserMeta {
    /// Hold the session as of `now`: a fresh hold, also over an existing one, so a prompt sent
    /// before it can't clear it. A `note` replaces the old one (`set_hold_note`); `None` keeps it.
    pub fn hold(&mut self, now: i64, note: Option<&str>) {
        self.held_at = Some(now);
        if let Some(n) = note {
            self.set_hold_note(n);
        }
    }

    /// Replace the hold's note, trimmed and cut to `HOLD_NOTE_MAX` characters; a blank one clears
    /// it. Not held: nothing to note, nothing changes.
    pub fn set_hold_note(&mut self, note: &str) {
        if self.held_at.is_some() {
            self.hold_note = hold_note(note);
        }
    }

    /// Clear the hold and its note.
    pub fn unhold(&mut self) {
        self.held_at = None;
        self.hold_note = None;
    }
}

/// A hold note as stored: trimmed, at most `HOLD_NOTE_MAX` characters, `None` when blank.
pub fn hold_note(note: &str) -> Option<String> {
    let n = note.trim();
    let n = n
        .char_indices()
        .nth(HOLD_NOTE_MAX)
        .map_or(n, |(at, _)| n[..at].trim_end());
    (!n.is_empty()).then(|| n.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hold_is_fresh_each_time_and_keeps_its_note_unless_given_one() {
        let mut m = UserMeta::default();
        m.set_hold_note("not held");
        assert_eq!(m.hold_note, None);
        m.hold(10, Some("  CI run  "));
        assert_eq!(
            (m.held_at, m.hold_note.as_deref()),
            (Some(10), Some("CI run"))
        );
        m.hold(20, None);
        assert_eq!(
            (m.held_at, m.hold_note.as_deref()),
            (Some(20), Some("CI run"))
        );
        m.set_hold_note("review");
        assert_eq!(
            (m.held_at, m.hold_note.as_deref()),
            (Some(20), Some("review"))
        );
        m.hold(30, Some(" "));
        assert_eq!((m.held_at, m.hold_note.as_deref()), (Some(30), None));
        m.unhold();
        assert_eq!(m, UserMeta::default());
    }

    #[test]
    fn a_hold_note_is_cut_to_its_maximum_in_characters() {
        let long = "é".repeat(HOLD_NOTE_MAX + 5);
        assert_eq!(hold_note(&long).unwrap().chars().count(), HOLD_NOTE_MAX);
        let exact = "x".repeat(HOLD_NOTE_MAX);
        assert_eq!(hold_note(&exact).as_deref(), Some(exact.as_str()));
        assert_eq!(hold_note("\n\t "), None);
    }
}
