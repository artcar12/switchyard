//! Switchyard core (spec §3). No Tauri: builds and tests on macOS and Linux on its own.
//!
//! Phase 1 is the skeleton: the model, the provider and platform seams, the constants and an api
//! that answers with an empty snapshot. Phase 2 ports the Claude Code reader and the engine.

pub mod api;
#[cfg(test)]
mod bindings;
pub mod classify;
pub mod constants;
pub mod engine;
pub mod model;
pub mod open;
pub mod platform;
pub mod plugins;
pub mod providers;
pub mod store;
pub mod summaries;

/// The crate version, shared by the whole workspace.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
