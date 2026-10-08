//! A session's status, R1 opencode.md §4 step 3 (reference: `tools/check_status.py` `oc_status`,
//! which every fixture case pins), with the 2026-10-08 decision for non-bash tools: waiting only
//! on the log's `asking` line.

use rusqlite::Connection;
use serde_json::{Value, json};

use super::log::LogTail;
use super::store::{self, Msg, ToolPart};
use crate::constants::SAME_START_TOLERANCE_S;

/// The rejected-permission error, exactly: the feedback variant (`PermissionCorrectedError`) and
/// a config deny let the loop go on.
pub(crate) const REJECTED: &str = "The user rejected permission to use this specific tool call.";
/// A tool part younger than this is just starting (bash, task).
const TOOL_GRACE_MS: i64 = 1000;
/// Other tools: below this, executing.
const OTHER_TOOL_MS: i64 = 2000;
/// `finish = "tool-calls"`: the next assistant message normally follows within ms.
const LOOP_GAP_MS: i64 = 5000;
/// A record older than the process start minus this belongs to an earlier, dead process.
const SAME_START_TOLERANCE_MS: i64 = SAME_START_TOLERANCE_S as i64 * 1000;
/// The parent user message of a user-typed `!cmd` run holds only this synthetic text.
pub(crate) const USER_SHELL_MARKER: &str = "The following tool was executed by the user";
/// Tools that ask through the question service (`que_` ids), not permissions.
const QUESTION_TOOLS: [&str; 2] = ["question", "plan_exit"];
/// Sub-agent sessions nest; deeper than this is not followed (a cycle can't hang the read).
const MAX_DEPTH: u32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Waiting,
    Busy,
    Idle,
    Error,
    Archived,
}

impl State {
    fn as_str(self) -> &'static str {
        match self {
            State::Waiting => "waiting",
            State::Busy => "busy",
            State::Idle => "idle",
            State::Error => "error",
            State::Archived => "archived",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Detail {
    /// A user-typed `!cmd` is running.
    UserShell,
    /// The turn's API error.
    Error {
        name: Option<String>,
        status_code: Option<i64>,
        message: Option<String>,
    },
}

/// The status of one session, as R1 words it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verdict {
    pub state: State,
    /// `permission` or `question`, when waiting.
    pub waiting_for: Option<&'static str>,
    /// Waiting inferred from the log (a non-bash tool), not read from storage.
    pub inferred: bool,
    /// How an idle turn ended: `completed`, `ended`, `interrupted`, `rejected`, `stopped`,
    /// `error`, `empty`.
    pub outcome: Option<&'static str>,
    pub detail: Option<Detail>,
    /// When this state began, as far as storage says (the waiting part's start, the turn's
    /// message, the completed message); `None` when it doesn't say.
    pub since: Option<i64>,
}

impl Verdict {
    fn new(state: State) -> Verdict {
        Verdict {
            state,
            waiting_for: None,
            inferred: false,
            outcome: None,
            detail: None,
            since: None,
        }
    }

    fn idle(outcome: &'static str, since: Option<i64>) -> Verdict {
        Verdict {
            outcome: Some(outcome),
            since,
            ..Verdict::new(State::Idle)
        }
    }

    fn busy(since: Option<i64>) -> Verdict {
        Verdict {
            since,
            ..Verdict::new(State::Busy)
        }
    }

    /// As the reference prints it (fixtures compare their `expect` keys against this).
    pub fn to_json(&self) -> Value {
        let mut v = json!({ "status": self.state.as_str() });
        if let Some(w) = self.waiting_for {
            v["waiting_for"] = w.into();
        }
        if self.inferred {
            v["inferred"] = true.into();
        }
        if let Some(o) = self.outcome {
            v["outcome"] = o.into();
        }
        match &self.detail {
            Some(Detail::UserShell) => v["detail"] = "user-shell".into(),
            Some(Detail::Error {
                name,
                status_code,
                message,
            }) => {
                v["detail"] =
                    json!({ "name": name, "statusCode": status_code, "message": message });
            }
            None => {}
        }
        v
    }
}

/// The status of session `sid` (`None`: no such session). `proc_start` is the owning process's
/// start (epoch ms), `None` when no live process owns the session; `now` is epoch ms. The log is
/// read only for a non-bash tool part running ≥ 2 s.
pub fn status(
    conn: &Connection,
    sid: &str,
    proc_start: Option<i64>,
    now: i64,
    log: &mut LogTail,
) -> rusqlite::Result<Option<Verdict>> {
    status_at(conn, sid, proc_start, now, log, 0)
}

fn status_at(
    conn: &Connection,
    sid: &str,
    proc_start: Option<i64>,
    now: i64,
    log: &mut LogTail,
    depth: u32,
) -> rusqlite::Result<Option<Verdict>> {
    let Some(s) = store::head_of(conn, sid)? else {
        return Ok(None);
    };
    if s.time_archived.is_some() {
        return Ok(Some(Verdict {
            since: s.time_archived,
            ..Verdict::new(State::Archived)
        }));
    }
    let Some(m) = store::last_message(conn, sid)? else {
        return Ok(Some(Verdict::idle("empty", Some(s.time_updated))));
    };
    let parts = if m.user {
        Vec::new()
    } else {
        store::tool_parts(conn, &m.id)?
    };

    // Terminal shapes (a completed assistant message): the same answer live or not, except
    // tool-calls.
    if !m.user && m.completed.is_some() {
        return Ok(Some(terminal(&m, &parts, proc_start, now)));
    }

    // An incomplete turn: the last message is a user message, or an assistant message without
    // time.completed.
    let Some(start) = proc_start else {
        return Ok(Some(Verdict::idle("interrupted", Some(m.created))));
    };
    if m.created < start - SAME_START_TOLERANCE_MS {
        // Stale: written by a previous, dead process (crash, then `opencode -s`).
        return Ok(Some(Verdict::idle("interrupted", Some(m.created))));
    }
    if s.time_compacting.is_some() || m.user {
        return Ok(Some(Verdict::busy(Some(m.created))));
    }
    if depth < MAX_DEPTH {
        for child in store::children(conn, sid)? {
            if let Some(v) = status_at(conn, &child, proc_start, now, log, depth + 1)?
                && v.state == State::Waiting
            {
                return Ok(Some(v));
            }
        }
    }
    let running: Vec<&ToolPart> = parts
        .iter()
        .filter(|p| p.status == "pending" || p.status == "running")
        .collect();
    if running.is_empty() {
        // The model is streaming.
        return Ok(Some(Verdict::busy(Some(m.created))));
    }
    if user_shell(conn, &m)? {
        return Ok(Some(Verdict {
            detail: Some(Detail::UserShell),
            ..Verdict::busy(Some(m.created))
        }));
    }
    // Tools run in parallel: every pending or running part counts, not just the last one.
    let verdicts: Vec<(Ask, Option<i64>)> = running
        .iter()
        .map(|p| (part_verdict(p, now, sid, log), p.start))
        .collect();
    let first = |want: Ask| {
        verdicts
            .iter()
            .filter(|(v, _)| *v == want)
            .filter_map(|(_, t)| *t)
            .min()
    };
    for (want, waiting_for, inferred) in [
        (Ask::Question, "question", false),
        (Ask::Permission, "permission", false),
        (Ask::Inferred, "permission", true),
    ] {
        if verdicts.iter().any(|(v, _)| *v == want) {
            return Ok(Some(Verdict {
                waiting_for: Some(waiting_for),
                inferred,
                since: first(want),
                ..Verdict::new(State::Waiting)
            }));
        }
    }
    Ok(Some(Verdict::busy(Some(m.created))))
}

/// A completed assistant message.
fn terminal(m: &Msg, parts: &[ToolPart], proc_start: Option<i64>, now: i64) -> Verdict {
    let since = m.completed;
    if m.error && m.error_name.as_deref() == Some("MessageAbortedError") {
        return Verdict::idle("interrupted", since);
    }
    if m.error || m.finish.as_deref() == Some("error") {
        let detail = Some(Detail::Error {
            name: m.error_name.clone(),
            status_code: m.status_code,
            message: m.error_message.clone(),
        });
        return if proc_start.is_some() {
            Verdict {
                detail,
                since,
                ..Verdict::new(State::Error)
            }
        } else {
            Verdict {
                detail,
                ..Verdict::idle("error", since)
            }
        };
    }
    if m.finish.as_deref() == Some("tool-calls") {
        if parts
            .iter()
            .any(|p| p.status == "error" && p.error.as_deref() == Some(REJECTED))
        {
            return Verdict::idle("rejected", since);
        }
        if proc_start.is_some() && m.completed.is_some_and(|c| now - c < LOOP_GAP_MS) {
            // The loop is about to write the next assistant message.
            return Verdict::busy(since);
        }
        return Verdict::idle("stopped", since);
    }
    Verdict::idle(
        if m.finish.as_deref().is_some_and(|f| !f.is_empty()) {
            "completed"
        } else {
            "ended"
        },
        since,
    )
}

/// Whether an assistant message carries a user-typed `!cmd` run: its parent user message holds
/// the synthetic marker. Those bash parts never ask and get metadata only with their first output.
fn user_shell(conn: &Connection, m: &Msg) -> rusqlite::Result<bool> {
    let Some(parent) = &m.parent else {
        return Ok(false);
    };
    Ok(store::texts(conn, parent)?
        .iter()
        .any(|(t, synthetic)| *synthetic && t == USER_SHELL_MARKER))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ask {
    Question,
    Permission,
    /// Permission, from the log.
    Inferred,
    Busy,
}

/// One pending or running tool part.
fn part_verdict(p: &ToolPart, now: i64, sid: &str, log: &mut LogTail) -> Ask {
    // A pending part has no time.start: age 0, busy (asks only come after `running`).
    let age = p.start.map_or(0, |s| now - s);
    if QUESTION_TOOLS.contains(&p.tool.as_str()) {
        return Ask::Question;
    }
    if p.tool == "bash" || (p.tool == "task" && p.metadata) {
        // bash writes metadata the moment the command starts executing; task when the sub-agent
        // starts.
        return if !p.metadata && age >= TOOL_GRACE_MS {
            Ask::Permission
        } else {
            Ask::Busy
        };
    }
    if p.tool == "task" && age >= TOOL_GRACE_MS {
        // Assumed, not observed (R1 §4 step 3.7).
        return Ask::Permission;
    }
    if age < OTHER_TOOL_MS {
        return Ask::Busy;
    }
    match p.start {
        Some(start) if log.asked(sid, start) => Ask::Inferred,
        _ => Ask::Busy,
    }
}
