//! Reading a provider's reply (its stdout) into a summary.
//!
//! The prompt asks for one JSON object (`prompt::INSTRUCTIONS`). The reply is read as:
//!
//! 1. Text: not UTF-8, or blank, is `unparsable_reply`.
//! 2. A JSON envelope (`claude -p --output-format json`: an object with `"type": "result"` and a
//!    string `result`) is unwrapped to its `result`; one with `is_error: true` is
//!    `provider_error`. Its `modelUsage`'s first key, if any, is the model.
//! 3. A Markdown code fence around the text is taken off.
//! 4. Text that starts with `{` must be the object asked for (`unparsable_reply` if it isn't).
//!    Other text with an object in it (from its first `{` to its last `}`) uses that object when
//!    it is the one asked for; otherwise the whole text is the summary, with no lists (a provider
//!    that answered in prose).
//!
//! The object needs a non-blank `summary` or at least one entry in a list. Unknown keys are
//! ignored; an open item's `kind` is `decision` or else `task`. Every text is trimmed and clipped
//! (`TEXT_CLIP`, `ITEM_CLIP`), each list to `LIST_MAX` entries, blank entries dropped.

use serde::Deserialize;
use serde_json::Value;

use crate::model::{OpenItemKind, TopicItem};

use super::RunError;

/// Characters kept of the summary.
pub const TEXT_CLIP: usize = 8_000;
/// Characters kept of each list entry.
pub const ITEM_CLIP: usize = 1_000;
/// Entries kept per list.
pub const LIST_MAX: usize = 30;

/// What a reply said.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Reply {
    pub summary: Option<String>,
    pub highlights: Vec<String>,
    pub open_items: Vec<TopicItem>,
    pub decisions: Vec<String>,
    /// The model, when the envelope names one.
    pub model: Option<String>,
}

/// The object asked for, read leniently: a list that is null or not a list counts as empty, an
/// open item may be a plain string (a task), and entries that aren't text are left out.
#[derive(Deserialize)]
struct Wire {
    summary: Option<Value>,
    highlights: Option<Value>,
    open_items: Option<Value>,
    decisions: Option<Value>,
}

/// The entries of a list value; none for anything else.
fn entries(v: Option<Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    }
}

fn unparsable(why: &str) -> RunError {
    RunError::new(502, "unparsable_reply", format!("the reply {why}"))
}

/// Read the provider's stdout (see the module docs).
pub fn parse(stdout: &[u8]) -> Result<Reply, RunError> {
    let text = std::str::from_utf8(stdout).map_err(|_| unparsable("isn't UTF-8 text"))?;
    let mut text = text.trim().to_owned();
    if text.is_empty() {
        return Err(unparsable("was empty"));
    }
    let mut model = None;
    if text.starts_with('{')
        && let Ok(Value::Object(env)) = serde_json::from_str::<Value>(&text)
        && env.get("type").and_then(Value::as_str) == Some("result")
        && let Some(result) = env.get("result").and_then(Value::as_str)
    {
        if env.get("is_error").and_then(Value::as_bool) == Some(true) {
            return Err(RunError::new(
                502,
                "provider_error",
                format!(
                    "the provider answered with an error: {}",
                    clip(result.trim(), 300)
                ),
            ));
        }
        model = env
            .get("modelUsage")
            .and_then(Value::as_object)
            .and_then(|m| m.keys().next().cloned());
        text = result.trim().to_owned();
        if text.is_empty() {
            return Err(unparsable("was empty"));
        }
    }
    let text = unfence(&text);
    let wire = if text.starts_with('{') {
        let w: Wire = serde_json::from_str(text)
            .map_err(|_| unparsable("isn't the JSON object the prompt asks for"))?;
        Some(w)
    } else {
        match (text.find('{'), text.rfind('}')) {
            (Some(a), Some(b)) if a < b => serde_json::from_str::<Wire>(&text[a..=b]).ok(),
            _ => None,
        }
    };
    let reply = match wire {
        Some(w) => from_wire(w),
        None => Reply {
            summary: Some(clip(text, TEXT_CLIP)),
            ..Reply::default()
        },
    };
    if reply.summary.is_none()
        && reply.highlights.is_empty()
        && reply.open_items.is_empty()
        && reply.decisions.is_empty()
    {
        return Err(unparsable("has no summary and no entries"));
    }
    Ok(Reply { model, ..reply })
}

fn from_wire(w: Wire) -> Reply {
    let list = |v: Option<Value>| -> Vec<String> {
        entries(v)
            .iter()
            .filter_map(|x| text_of(Some(x), ITEM_CLIP))
            .take(LIST_MAX)
            .collect()
    };
    Reply {
        summary: text_of(w.summary.as_ref(), TEXT_CLIP),
        highlights: list(w.highlights),
        open_items: entries(w.open_items)
            .iter()
            .filter_map(|i| {
                if i.is_string() {
                    return Some(TopicItem {
                        text: text_of(Some(i), ITEM_CLIP)?,
                        kind: OpenItemKind::Task,
                        waiting_on: None,
                        since: None,
                    });
                }
                Some(TopicItem {
                    text: text_of(i.get("text"), ITEM_CLIP)?,
                    kind: match i.get("kind").and_then(Value::as_str) {
                        Some(k) if k.trim().eq_ignore_ascii_case("decision") => {
                            OpenItemKind::Decision
                        }
                        _ => OpenItemKind::Task,
                    },
                    waiting_on: text_of(i.get("waiting_on"), 200),
                    since: text_of(i.get("since"), 40),
                })
            })
            .take(LIST_MAX)
            .collect(),
        decisions: list(w.decisions),
        model: None,
    }
}

/// A string value, trimmed and clipped; `None` for anything else or blank.
fn text_of(v: Option<&Value>, n: usize) -> Option<String> {
    let s = v?.as_str()?.trim();
    (!s.is_empty()).then(|| clip(s, n))
}

/// The text inside a Markdown code fence that wraps all of it, else the text.
fn unfence(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("```") else {
        return text;
    };
    let Some(body) = rest.trim_end().strip_suffix("```") else {
        return text;
    };
    // The info string (`json`) ends at the first line break.
    match body.split_once('\n') {
        Some((_, inner)) => inner.trim(),
        None => body.trim(),
    }
}

/// The first `n` characters of `s`, an ellipsis ending a cut (within the `n`).
pub fn clip(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        None => s.to_owned(),
        Some(_) if n == 0 => String::new(),
        Some(_) => {
            let end = s.char_indices().nth(n - 1).map_or(s.len(), |(i, _)| i);
            format!("{}…", &s[..end])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(s: &str) -> Reply {
        parse(s.as_bytes()).unwrap()
    }

    fn code(s: &[u8]) -> &'static str {
        parse(s).unwrap_err().code
    }

    #[test]
    fn the_object_asked_for_is_read_leniently() {
        let r = ok(
            r#" {"summary": " A garden planner. ", "highlights": ["beds", "", 3],
            "open_items": [{"text": "pick seeds", "kind": "Decision", "since": "2026-02-01"},
                           {"text": "water", "kind": "chore", "waiting_on": "rain"},
                           {"kind": "task"}],
            "decisions": ["raised beds"], "extra": true} "#,
        );
        assert_eq!(r.summary.as_deref(), Some("A garden planner."));
        assert_eq!(r.highlights, ["beds"]);
        assert_eq!(r.open_items.len(), 2);
        assert_eq!(r.open_items[0].kind, OpenItemKind::Decision);
        assert_eq!(r.open_items[0].since.as_deref(), Some("2026-02-01"));
        assert_eq!(r.open_items[1].kind, OpenItemKind::Task);
        assert_eq!(r.open_items[1].waiting_on.as_deref(), Some("rain"));
        assert_eq!(r.decisions, ["raised beds"]);
        assert_eq!(r.model, None);
    }

    #[test]
    fn envelopes_fences_and_prose_around_the_object() {
        let env = r#"{"type":"result","subtype":"success","is_error":false,
            "result":"```json\n{\"summary\": \"S\"}\n```","modelUsage":{"model-x":{}}}"#;
        let r = ok(env);
        assert_eq!(r.summary.as_deref(), Some("S"));
        assert_eq!(r.model.as_deref(), Some("model-x"));
        let r = ok("Here it is:\n{\"summary\": \"T\", \"decisions\": [\"d\"]}\nDone.");
        assert_eq!((r.summary.as_deref(), r.decisions.len()), (Some("T"), 1));
        // Prose with no object (or a brace that isn't one): the whole text is the summary.
        let r = ok("The project {mostly} works.");
        assert_eq!(r.summary.as_deref(), Some("The project {mostly} works."));
        assert!(r.open_items.is_empty());
    }

    #[test]
    fn replies_that_dont_read_have_codes() {
        assert_eq!(code(b""), "unparsable_reply");
        assert_eq!(code(b"  \n "), "unparsable_reply");
        assert_eq!(code(&[0xff, 0xfe]), "unparsable_reply");
        assert_eq!(code(b"{\"summary\": \"cut off"), "unparsable_reply");
        assert_eq!(code(b"{\"summary\": 5}"), "unparsable_reply");
        assert_eq!(
            code(b"{\"summary\": \"\", \"highlights\": []}"),
            "unparsable_reply"
        );
        assert_eq!(
            code(br#"{"type":"result","is_error":true,"result":"limit reached"}"#),
            "provider_error"
        );
        assert_eq!(
            code(br#"{"type":"result","is_error":false,"result":"  "}"#),
            "unparsable_reply"
        );
    }

    #[test]
    fn near_misses_of_the_shape_still_read() {
        let r = ok(r#"{"summary": "S", "highlights": null, "decisions": "one",
            "open_items": ["Fix the lamp", {"text": "Pick a colour", "kind": "decision"}, 3]}"#);
        assert_eq!(r.summary.as_deref(), Some("S"));
        assert!(r.highlights.is_empty() && r.decisions.is_empty());
        let items: Vec<_> = r
            .open_items
            .iter()
            .map(|i| (i.text.as_str(), i.kind))
            .collect();
        assert_eq!(
            items,
            [
                ("Fix the lamp", OpenItemKind::Task),
                ("Pick a colour", OpenItemKind::Decision)
            ]
        );
    }

    #[test]
    fn long_text_is_clipped() {
        let long = "x".repeat(TEXT_CLIP + 10);
        let r = ok(&format!("{{\"summary\": \"{long}\"}}"));
        let s = r.summary.unwrap();
        assert_eq!(s.chars().count(), TEXT_CLIP);
        assert!(s.ends_with('…'));
        assert_eq!(clip("abc", 3), "abc");
        assert_eq!(clip("abcd", 3), "ab…");
        assert_eq!(clip("äöü", 2), "ä…");
    }
}
