//! Provider plugins (plugin design §5, §10, §11; SY-44 P2): the host side of the TypeScript
//! plugins.
//!
//! - `manifest`: `switchyard-plugin.json`, checked.
//! - `roots`: a plugin's effective read and write roots, and the check every host service makes.
//! - `trust`: finding plugin folders, id conflicts, the permission hash and approvals.
//! - `host`: the Deno process and its plugin Workers, over JSON-RPC.
//! - `services`: the host services plugins read through.

pub mod host;
pub mod manifest;
pub mod roots;
pub mod services;
pub mod trust;

#[cfg(test)]
pub(crate) mod testkit;
