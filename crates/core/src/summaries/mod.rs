//! Project summaries (spec §2 Summaries), phase 7. Opt-in, CLI providers only (no API keys): a
//! command template per provider (`Config::summary_templates`), run on the Re-run button, text and
//! date stored as a `Topic`. Runs use a private cwd so they are never counted as user sessions.
//! No scheduler, no budget.

use std::path::PathBuf;

/// The private dir summary runs use as their cwd (a subdir per run, phase 7). Providers drop
/// sessions and processes whose cwd is under it (compared after `realpath`), so a run is never
/// counted as a user session.
pub fn run_root() -> PathBuf {
    std::env::temp_dir().join("switchyard-summaries")
}
