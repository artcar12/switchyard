//! A project's stored summary (spec §2 Summaries: text and date, re-run by hand).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{Class, ProviderId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OpenItemKind {
    Decision,
    Task,
}

/// A session an open item came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ItemSession {
    pub id: String,
    pub provider: ProviderId,
}

/// An open item a summary found: a decision to make or a task to do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TopicItem {
    pub text: String,
    pub kind: OpenItemKind,
    pub waiting_on: Option<String>,
    /// As the summary wrote it (a date string).
    pub since: Option<String>,
    /// The sessions the summary named for it, newest first; empty in summaries made before
    /// items named their sessions.
    #[serde(default)]
    pub sessions: Vec<ItemSession>,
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
    pub provider: Option<ProviderId>,
    pub model: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn items_stored_before_they_named_sessions_still_read() {
        let it: TopicItem = serde_json::from_str(
            r#"{"text": "x", "kind": "task", "waiting_on": null, "since": null}"#,
        )
        .unwrap();
        assert!(it.sessions.is_empty());
    }
}
