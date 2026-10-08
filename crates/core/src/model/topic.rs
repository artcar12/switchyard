//! A project's stored summary (spec §2 Summaries: text and date, re-run by hand).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{Class, Provider};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OpenItemKind {
    Decision,
    Task,
}

/// An open item a summary found: a decision to make or a task to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TopicItem {
    pub text: String,
    pub kind: OpenItemKind,
    pub waiting_on: Option<String>,
    /// As the summary wrote it (a date string).
    pub since: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Topic {
    pub project: String,
    pub class: Class,
    pub summary: Option<String>,
    pub highlights: Vec<String>,
    pub open_items: Vec<TopicItem>,
    pub decisions: Vec<String>,
    pub open_count: u32,
    /// Open items whose kind is decision.
    pub decision_count: u32,
    /// Sessions the summary covered.
    pub sessions: u32,
    /// When the summary was made, epoch ms.
    pub updated: i64,
    /// The CLI provider that wrote it.
    pub provider: Option<Provider>,
    pub model: Option<String>,
}
