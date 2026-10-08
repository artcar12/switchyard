//! Project summaries (spec §2 Summaries), phase 7. Opt-in, CLI providers only (no API keys): a
//! command template per provider (`Config::summary_templates`), run on the Re-run button, text and
//! date stored as a `Topic`. Runs use a private cwd so they are never counted as user sessions.
//! No scheduler, no budget.
