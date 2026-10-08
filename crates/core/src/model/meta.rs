//! What the user adds to a session or project: pins, done marks, tags and a note. Stored per
//! machine (spec §2 Dashboard).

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
}
