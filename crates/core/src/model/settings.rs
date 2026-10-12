//! Settings the UI edits (spec §2 Settings: Appearance and Live status tabs; spec §7 autostart).
//! Stored locally. Everything else lives in the hand-edited config file (`model::config`).
//!
//! Writes replace the whole object: every field is required and unknown fields are rejected, so a
//! partial or misspelt body can't silently reset other fields. `validate` checks the bounds the UI
//! enforces.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Skin {
    DjDeck,
    Starship,
}

/// The panel's tile size (SY-27). Medium is each skin's own grid (session-tiles' `GridMetrics`);
/// small and large scale the skin's tile width, minimum height and gap. The text keeps its size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TileSize {
    Small,
    #[default]
    Medium,
    Large,
}

/// Allowed `stale_after_s`: 15 s to 1 day.
pub const STALE_AFTER_S: RangeInclusive<u32> = 15..=86_400;
/// Allowed `hide_idle_after_s`: 1 min to 7 days.
pub const HIDE_IDLE_AFTER_S: RangeInclusive<u32> = 60..=604_800;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    // Appearance
    pub skin: Skin,
    /// macOS only: non-activating panel, always on top, on all Spaces.
    pub overlay: bool,
    /// Skin animations. Default on for macOS, off for Linux (spec §2 Panel, SY-9).
    pub animations: bool,
    /// Panel tile size; medium is the skin's own.
    pub tile_size: TileSize,
    /// Start Switchyard at login (spec §7).
    pub autostart: bool,
    // Live status
    /// A live row shows as stale when it hasn't refreshed for this long (`STALE_AFTER_S`).
    pub stale_after_s: u32,
    /// Idle sessions quiet for longer drop off the live views (`HIDE_IDLE_AFTER_S`).
    pub hide_idle_after_s: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            skin: Skin::DjDeck,
            overlay: false,
            animations: !cfg!(target_os = "linux"),
            tile_size: TileSize::Medium,
            autostart: false,
            stale_after_s: 90,
            hide_idle_after_s: 1800,
        }
    }
}

impl Settings {
    /// Check the numeric bounds. The error names the field and its allowed range.
    pub fn validate(&self) -> Result<(), String> {
        check("stale_after_s", self.stale_after_s, &STALE_AFTER_S)?;
        check(
            "hide_idle_after_s",
            self.hide_idle_after_s,
            &HIDE_IDLE_AFTER_S,
        )
    }
}

fn check(name: &str, value: u32, range: &RangeInclusive<u32>) -> Result<(), String> {
    if range.contains(&value) {
        Ok(())
    } else {
        Err(format!(
            "{name} must be between {} and {}, not {value}",
            range.start(),
            range.end()
        ))
    }
}
