//! Settings the UI edits (spec §2 Settings: Appearance and Live status tabs). Stored locally.
//! Everything else lives in the hand-edited config file (`model::config`).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Skin {
    DjDeck,
    Starship,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(default)]
pub struct Settings {
    // Appearance
    pub skin: Skin,
    /// macOS only: non-activating panel, always on top, on all Spaces.
    pub overlay: bool,
    /// Skin animations. Default on for macOS, off for Linux (spec §2 Panel, SY-9).
    pub animations: bool,
    // Live status
    /// A live row shows as stale when it hasn't refreshed for this long.
    pub stale_after_s: u32,
    /// Idle sessions quiet for longer drop off the live views.
    pub hide_idle_after_s: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            skin: Skin::DjDeck,
            overlay: false,
            animations: !cfg!(target_os = "linux"),
            stale_after_s: 90,
            hide_idle_after_s: 1800,
        }
    }
}
