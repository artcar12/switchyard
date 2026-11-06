//! Provider plugins (plugin design §5, §10, §11; SY-44 P2): the host side of the TypeScript
//! plugins.
//!
//! - `manifest`: `switchyard-plugin.json`, checked.
//! - `roots`: a plugin's effective read and write roots, and the check every host service makes.
//! - `trust`: finding plugin folders, id conflicts, the permission hash and approvals.
//! - `host`: the Deno process and its plugin Workers, over JSON-RPC.
//! - `services`: the host services plugins read through.
//! - `provider`: a plugin as a `SessionProvider`.
//! - `active`: the plugins in effect, registered with the host and the provider registry.
//! - `conformance`: `switchyard plugin test`, a plugin against fixture cases.
//! - `shadow`: a plugin reader compared with a Rust provider, as counts.
//! - `shadow_run`: the continuous shadow of a Rust reader by its plugin (the rollback).
//! - `paired`: the engine's provider for a first-party agent its plugin reads, with the Rust
//!   reader beside it (P6 swap); `shadow_pair` compares the two.
//! - `serve`: a first-party plugin serving its agent's capabilities in place of the Rust
//!   provider, behind `plugins.<id>.capabilities_from_plugin` (P6 prep).

pub mod active;
pub(crate) mod claude_cases;
pub mod conformance;
pub mod host;
pub mod manifest;
pub mod paired;
pub mod provider;
pub mod roots;
pub mod serve;
pub mod services;
pub mod shadow;
pub mod shadow_pair;
pub mod shadow_run;
pub mod trust;

/// Helpers for the plugin tests (here and in `tests/plugins.rs`).
#[doc(hidden)]
pub mod testkit;
