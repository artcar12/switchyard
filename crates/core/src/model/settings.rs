//! Settings the UI edits (spec §2 Settings: Appearance and Live status tabs; spec §7 autostart).
//! Stored locally. Everything else lives in the hand-edited config file (`model::config`).
//!
//! Writes replace the whole object: every field is required and unknown fields are rejected, so a
//! partial or misspelt body can't silently reset other fields. `validate` checks the bounds the UI
//! enforces.

use std::ops::RangeInclusive;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

/// The panel's skin (ui/src/panel/skins/). Stored by name, so values written by older builds keep
/// loading as variants are added; a name this build doesn't know keeps the default (the store logs
/// it).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Skin {
    DjDeck,
    Starship,
    /// session-tiles' original look: flat rounded tiles, light or dark (SY-30).
    Classic,
    /// Neon noir: clipped-corner tiles in glowing neon tubes, kanji status tags (SY-31).
    Cyberpunk,
    /// Heraldic banners on a stone wall, a torch flickering on a summons (SY-32).
    MedievalHall,
    /// session-tiles' Reactor Control Room: enamel panel, lamps and dials (SY-33).
    Reactor,
    /// session-tiles' Retro Arcade: a CRT cabinet with pixel-art tiles and sprites (SY-34).
    RetroArcade,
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

/// The panel's font (SY-29). `Skin` keeps each skin's own; the others replace it in the tiles, the
/// control strip and the header, with the skin's font behind them in case one is missing. Geist and
/// Geist Mono are bundled with the UI; the rest are the platform's own families, so every choice
/// exists on macOS and Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PanelFont {
    #[default]
    Skin,
    Geist,
    GeistMono,
    System,
    Serif,
    Mono,
}

/// Allowed `stale_after_s`: 15 s to 1 day.
pub const STALE_AFTER_S: RangeInclusive<u32> = 15..=86_400;
/// Allowed `hide_idle_after_s`: 1 min to 7 days.
pub const HIDE_IDLE_AFTER_S: RangeInclusive<u32> = 60..=604_800;
/// Allowed `text_size`, in percent of the skin's own sizes (SY-28). The UI offers 100, 115, 130
/// and 150.
pub const TEXT_SIZE: RangeInclusive<u32> = 100..=150;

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
    /// Panel text size in percent of each skin's own sizes, tiles and control strip (`TEXT_SIZE`).
    pub text_size: u32,
    /// Panel font; `skin` is the skin's own.
    pub font: PanelFont,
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
            text_size: 100,
            font: PanelFont::Skin,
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
        check("text_size", self.text_size, &TEXT_SIZE)?;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skins_round_trip_by_name_and_older_names_still_load() {
        for (name, skin) in [
            ("dj_deck", Skin::DjDeck),
            ("starship", Skin::Starship),
            ("classic", Skin::Classic),
            ("cyberpunk", Skin::Cyberpunk),
            ("medieval_hall", Skin::MedievalHall),
            ("reactor", Skin::Reactor),
            ("retro_arcade", Skin::RetroArcade),
        ] {
            let json = format!("\"{name}\"");
            assert_eq!(serde_json::from_str::<Skin>(&json).unwrap(), skin);
            assert_eq!(serde_json::to_string(&skin).unwrap(), json);
        }
        assert!(serde_json::from_str::<Skin>("\"no_such_skin\"").is_err());
    }
}
