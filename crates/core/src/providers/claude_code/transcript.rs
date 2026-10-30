//! Transcripts (`<claude_dir>/projects/*/*.jsonl`): ccsession `TranscriptScan` and its helpers
//! (`_text`, `api_error`, `notifications`, `outcome_of`), read incrementally.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use super::pyjson::{self, Json, Want, get, get_str, get_truthy};
use super::pytext::{iso_ms_json, strip};
use crate::model::Outcome;

/// A user entry that starts with this is an interrupt (also "... for tool use]").
pub(crate) const INTERRUPTED: &str = "[Request interrupted by user";

/// The tool names that run a subagent (`Task` is the older name).
const AGENT_TOOLS: [&str; 2] = ["Agent", "Task"];

/// The tool whose result starts a background shell: `toolUseResult.backgroundTaskId` on a Bash
/// result, whether it ran with `run_in_background` or was sent to the background while running
/// (its content reads `Command running in background with ID: <id>`). The shell then runs until a
/// final notification for that id or a TaskStop on it, like a background agent (switchyard only;
/// ccsession v0.5.1 tracks agents alone).
///
/// A long-lived `run_in_background` process (a dev server, `tail -f`) is busy for as long as it
/// runs, which can be the whole life of the Claude process.
///
/// Monitor tasks (`toolUseResult.taskId`) are not counted. A Monitor that reaches its timeout writes
/// no final `<status>`: its expiry notice is an `<event>` notification like the events it streams.
/// Every Monitor result seen has `persistent: false` and a `timeoutMs`, so launch + timeoutMs bounds
/// it, but this reader has no notion of "now", and the transcript doesn't change when the timeout
/// passes, so nothing would trigger the re-read that ends it; a timed-out Monitor would stay busy
/// until the process restarts. A time-based end is possible later.
const SHELL_TOOL: &str = "Bash";

const ALL: Want = Want::All;
/// A content block: what `text_of`, tool calls and tool results read (not a result's content).
const BLOCK: Want = Want::Keys(&[
    ("type", ALL),
    ("text", ALL),
    ("id", ALL),
    ("name", ALL),
    ("input", ALL),
    ("tool_use_id", ALL),
    ("is_error", ALL),
]);
/// Who an entry (or a queued command) came from: what `prompt_origin` reads.
const ORIGIN: Want = Want::Keys(&[
    ("kind", ALL),
    ("fromSession", ALL),
    ("from", ALL),
    ("hostInjected", ALL),
    ("handback", ALL),
]);
/// The parts of a transcript entry this module and `ClaudeCode::prose` read. Every line is still
/// parsed and validated whole (a line `json.loads` refuses is skipped); the rest (tool result
/// content, `toolUseResult` file contents, usage) isn't built. **A key read from an entry must be
/// listed here**, or it reads as missing.
pub(crate) const ENTRY: Want = Want::Keys(&[
    ("type", ALL),
    ("customTitle", ALL),
    ("aiTitle", ALL),
    ("summary", ALL),
    ("timestamp", ALL),
    ("cwd", ALL),
    ("gitBranch", ALL),
    ("isSidechain", ALL),
    ("isMeta", ALL),
    ("isCompactSummary", ALL),
    ("origin", ORIGIN),
    ("uuid", ALL),
    (
        "message",
        Want::Keys(&[("content", Want::Each(&BLOCK)), ("model", ALL)]),
    ),
    (
        "toolUseResult",
        Want::Keys(&[
            ("agentId", ALL),
            ("status", ALL),
            ("resumedAgentId", ALL),
            ("backgroundTaskId", ALL),
        ]),
    ),
    ("isApiErrorMessage", ALL),
    ("quotaLimits", Want::Keys(&[("resetsAt", ALL)])),
    ("apiErrorStatus", ALL),
    ("error", ALL),
    ("operation", ALL),
    ("content", ALL),
    (
        "attachment",
        Want::Keys(&[
            ("type", ALL),
            ("prompt", ALL),
            ("commandMode", ALL),
            ("isMeta", ALL),
            ("origin", ORIGIN),
        ]),
    ),
]);

/// Whether `d`'s `origin` makes it a prompt for `last_prompt_at`: true from the user (`human`) or
/// another session (`peer` with `fromSession`, or with `from` and `hostInjected`: one the desktop
/// host delivered); false from a known non-prompt (`task-notification`, `coordinator`, a `peer`
/// that is a subagent's `handback` or names no sender session); `None` with no origin kind or
/// one this doesn't know, which leaves it to the text rule (`is_text_prompt`).
fn prompt_origin(d: Option<&Json>) -> Option<bool> {
    let origin = get(d, "origin");
    match get_str(origin, "kind")? {
        "human" => Some(true),
        "task-notification" | "coordinator" => Some(false),
        "peer" => Some(
            !get_truthy(origin, "handback")
                && (get_truthy(origin, "fromSession")
                    || (get_truthy(origin, "from") && get_truthy(origin, "hostInjected"))),
        ),
        _ => None,
    }
}

/// Whether `d` has an `origin` kind at all.
fn has_origin(d: Option<&Json>) -> bool {
    get_str(get(d, "origin"), "kind").is_some()
}

/// An image block with no tool result beside it: an image-only prompt.
fn image_only(content: Option<&Json>) -> bool {
    match content {
        Some(Json::Arr(blocks)) => {
            let kind = |k: &str| {
                blocks
                    .iter()
                    .any(|b| b.is_obj() && get_str(Some(b), "type") == Some(k))
            };
            kind("image") && !kind("tool_result")
        }
        _ => false,
    }
}

/// The text rule for a prompt with no origin that says (`prompt_origin`): text of its own that
/// doesn't start with `<` (a wrapper: a notification, an event), or an image-only prompt.
fn is_text_prompt(content: Option<&Json>) -> bool {
    let txt = text_of(content);
    let txt = strip(&txt);
    (!txt.is_empty() && !txt.starts_with('<')) || image_only(content)
}

/// The context blocks the desktop app can put before a prompt's own text.
const CONTEXT_TAGS: [&str; 2] = ["system-reminder", "artifact-view-context"];

/// Stripped text without the closed context blocks it leads with (`CONTEXT_TAGS`), stripped
/// again; as is when it leads with none (switchyard only, SY-43). A session started from another
/// one gets its brief as a `<system-reminder>` block then the brief, often with no `origin`, which
/// the prompt text rule (no leading `<`) would skip. Used for a session's prompts, turns and prose;
/// `last_prompt_at` (SY-42's hold clear) keeps its own rules. An unclosed block stays, so the text
/// rule skips it; so does text whose rest still holds a closing tag (a block quoting its own
/// closing tag), which can't be split safely.
pub(crate) fn unwrap_context(txt: &str) -> &str {
    let rest = past_context(txt);
    if rest.len() < txt.len()
        && CONTEXT_TAGS
            .iter()
            .any(|t| rest.contains(&format!("</{t}>")))
    {
        return txt;
    }
    rest
}

fn past_context(mut txt: &str) -> &str {
    'next: loop {
        for tag in CONTEXT_TAGS {
            let Some(after) = txt.strip_prefix('<').and_then(|t| t.strip_prefix(tag)) else {
                continue;
            };
            if !after.starts_with(['>', ' ', '\t', '\n']) {
                continue;
            }
            let close = format!("</{tag}>");
            let Some(end) = after.find(&close) else {
                return txt;
            };
            txt = strip(&after[end + close.len()..]);
            continue 'next;
        }
        return txt;
    }
}

/// ccsession `_text`: string content as is, else the text blocks joined by newlines.
pub(crate) fn text_of(content: Option<&Json>) -> String {
    match content {
        Some(Json::Str(s)) => s.clone(),
        Some(Json::Arr(blocks)) => blocks
            .iter()
            .filter(|b| b.is_obj() && get_str(Some(b), "type") == Some("text"))
            // Python's join would raise on a non-string text; such a block reads as empty here.
            .map(|b| get_str(Some(b), "text").unwrap_or(""))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => String::new(),
    }
}

/// The error facts of an API error entry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ApiError {
    pub kind: Option<String>,
    pub api_status: Option<u16>,
    pub resets_at: Option<i64>,
    pub at: Option<i64>,
}

/// ccsession `api_error`: the facts of an `isApiErrorMessage` entry, else `None`.
pub(crate) fn api_error(e: &Json) -> Option<ApiError> {
    if !get_truthy(Some(e), "isApiErrorMessage") {
        return None;
    }
    let quota = get(Some(e), "quotaLimits").filter(|q| q.is_obj());
    let resets_at = match get(quota, "resetsAt") {
        // isinstance(resets, (int, float)) and resets > 0: a bool is an int to Python.
        Some(Json::Bool(true)) => Some(1000),
        Some(Json::Int(i)) if *i > 0 => i.checked_mul(1000),
        Some(Json::Float(f)) if *f > 0.0 && (f * 1000.0).is_finite() => {
            let ms = (f * 1000.0).trunc();
            (ms < 9.2e18).then_some(ms as i64)
        }
        _ => None,
    };
    let api_status = match get(Some(e), "apiErrorStatus") {
        Some(Json::Int(s)) if (100..=599).contains(s) => u16::try_from(*s).ok(),
        _ => None,
    };
    Some(ApiError {
        kind: get_str(Some(e), "error").map(str::to_owned),
        api_status,
        resets_at,
        at: iso_ms_json(get(Some(e), "timestamp")),
    })
}

/// `<task-notification>.*?</task-notification>` (dot matches newlines), every match.
fn notification_blocks(text: &str) -> Vec<&str> {
    const OPEN: &str = "<task-notification>";
    const CLOSE: &str = "</task-notification>";
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(o) = text[i..].find(OPEN) {
        let start = i + o;
        let Some(c) = text[start + OPEN.len()..].find(CLOSE) else {
            break;
        };
        let end = start + OPEN.len() + c + CLOSE.len();
        out.push(&text[start..end]);
        i = end;
    }
    out
}

/// ccsession `notifications`: the notification blocks a main-thread entry carries.
fn notifications(e: &Json) -> Vec<String> {
    let t = get_str(Some(e), "type");
    let text: Option<String> = match t {
        Some("queue-operation") if get_str(Some(e), "operation") == Some("enqueue") => {
            get_str(Some(e), "content").map(str::to_owned)
        }
        Some("user") => Some(text_of(get(message(e), "content"))),
        Some("attachment") => {
            let att = get(Some(e), "attachment").filter(|a| a.truthy());
            if get_str(att, "type") == Some("queued_command") {
                get_str(att, "prompt").map(str::to_owned)
            } else {
                None
            }
        }
        _ => None,
    };
    text.map(|t| {
        notification_blocks(&t)
            .into_iter()
            .map(str::to_owned)
            .collect()
    })
    .unwrap_or_default()
}

/// `e.get("message") or {}` (a non-object message reads as empty).
fn message(e: &Json) -> Option<&Json> {
    get(Some(e), "message").filter(|m| m.is_obj())
}

/// `<status>([a-z_]+)</status>`, first match.
fn task_status(block: &str) -> Option<&str> {
    let mut i = 0;
    while let Some(o) = block[i..].find("<status>") {
        let s = i + o + "<status>".len();
        let n = block[s..]
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || *b == b'_')
            .count();
        if n > 0 && block[s + n..].starts_with("</status>") {
            return Some(&block[s..s + n]);
        }
        i += o + 1;
    }
    None
}

/// `<task-id>([^<]+)</task-id>`, every match.
fn task_ids(block: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(o) = block[i..].find("<task-id>") {
        let s = i + o + "<task-id>".len();
        let n = block[s..].find('<').unwrap_or(block.len() - s);
        if n > 0 && block[s + n..].starts_with("</task-id>") {
            out.push(&block[s..s + n]);
            i = s + n + "</task-id>".len();
        } else {
            i += o + 1;
        }
    }
    out
}

/// ccsession `outcome_of`: (outcome, error facts, error is the newest entry).
fn outcome_of(
    err: Option<&ApiError>,
    err_at: Option<u64>,
    interrupt_at: Option<u64>,
    newest_at: Option<u64>,
) -> (Outcome, Option<ApiError>, bool) {
    if let Some(err) = err
        && (interrupt_at.is_none() || err_at > interrupt_at)
    {
        return (Outcome::Error, Some(err.clone()), err_at == newest_at);
    }
    if interrupt_at.is_some() {
        return (Outcome::Interrupted, None, false);
    }
    (Outcome::Ok, None, false)
}

/// `_first_copy` keys: an entry's uuid, or a notification block (Python hashes the block; the
/// text itself is the same key without hash collisions).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Seen {
    Uuid(String),
    Block(String),
}

/// A pending tool call: Agent/Task/TaskStop/Bash, until its result.
#[derive(Debug, Clone)]
struct Call {
    tool: String,
    launched: Option<i64>,
    task: Option<String>,
}

/// What a scan knows about a transcript (ccsession `TranscriptScan.facts()`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Facts {
    pub id: String,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    pub first_prompt: Option<String>,
    pub last_prompt: Option<String>,
    pub last_reply: Option<String>,
    pub created: Option<i64>,
    pub last: Option<i64>,
    /// The later of the last real user prompt's and the last main-thread assistant entry's
    /// timestamps: what only sending a message moves (SY-35).
    pub last_message: Option<i64>,
    /// When the user last sent the session something, for holds (SY-42): a real prompt (no
    /// meta, sidechain, interrupt, compact summary or `<...>` wrapper entry, so no task
    /// notification), an image-only prompt, or a slash command or skill a reply answered
    /// (`TranscriptScan::prompted`).
    pub last_prompt_at: Option<i64>,
    pub turns: u32,
    /// Repo name -> count, in first-mention order.
    pub mentions: Vec<(String, u32)>,
    pub outcome: Outcome,
    pub error: Option<ApiError>,
    pub error_newest: bool,
    /// Launch ms of each subagent or background shell still running.
    pub agents: Vec<Option<i64>>,
    pub agents_done_at: Option<i64>,
    pub path: Option<PathBuf>,
}

impl Facts {
    /// The facts of a session with no transcript (a desktop record alone).
    pub(crate) fn bare(id: &str, turns: u32) -> Facts {
        Facts {
            id: id.to_owned(),
            cwd: None,
            branch: None,
            title: None,
            first_prompt: None,
            last_prompt: None,
            last_reply: None,
            created: None,
            last: None,
            last_message: None,
            last_prompt_at: None,
            turns,
            mentions: Vec::new(),
            outcome: Outcome::Ok,
            error: None,
            error_newest: false,
            agents: Vec::new(),
            agents_done_at: None,
            path: None,
        }
    }
}

/// ccsession `TranscriptScan`: a resumable pass over one transcript. `read` picks up at the byte
/// offset where the last read stopped; a partial last line waits for the next read.
#[derive(Debug, Clone)]
pub(crate) struct TranscriptScan {
    path: PathBuf,
    /// `projects_root` without trailing slashes, then `/`: the mentions prefix.
    root: String,
    offset: u64,
    n: u64,
    ino: Option<u64>,
    first: Option<String>,
    last_user: Option<String>,
    last_asst: Option<String>,
    /// Timestamps of the last real user prompt and the last main-thread assistant entry.
    last_user_at: Option<i64>,
    last_asst_at: Option<i64>,
    /// The last time the user sent the session something (SY-42's hold clear): a real prompt
    /// that isn't a compact summary, an image-only prompt, or a slash command or skill that a
    /// reply answered. Not ccsession's; nothing else reads it.
    last_prompt_at: Option<i64>,
    /// A slash command's time until a reply answers it (then it is a prompt) or another user
    /// entry comes first (a local command such as `/model`, which no reply answers).
    command_at: Option<i64>,
    title: Option<String>,
    cwd: Option<String>,
    branch: Option<String>,
    /// First and last truthy timestamps, as read (only strings parse).
    t0: Option<Json>,
    t1: Option<Json>,
    turns: u32,
    mentions: Vec<(String, u32)>,
    mention_ix: HashMap<String, usize>,
    err: Option<ApiError>,
    err_at: Option<u64>,
    interrupt_at: Option<u64>,
    newest_at: Option<u64>,
    calls: HashMap<String, Call>,
    /// Background agent or shell id -> launch ms, until a final notification or a TaskStop.
    agents: HashMap<String, Option<i64>>,
    agents_done_at: Option<i64>,
    /// Task id -> ms of a final notification for an agent or shell not (yet) started.
    ended: HashMap<String, Option<i64>>,
    seen: HashSet<Seen>,
    /// Lines that weren't a JSON object (partial lines left for the next read aren't counted).
    pub bad_lines: u64,
}

impl TranscriptScan {
    pub(crate) fn new(path: &Path, projects_root: &str) -> TranscriptScan {
        TranscriptScan {
            path: path.to_path_buf(),
            root: format!("{}/", projects_root.trim_end_matches('/')),
            offset: 0,
            n: 0,
            ino: None,
            first: None,
            last_user: None,
            last_asst: None,
            last_user_at: None,
            last_asst_at: None,
            last_prompt_at: None,
            command_at: None,
            title: None,
            cwd: None,
            branch: None,
            t0: None,
            t1: None,
            turns: 0,
            mentions: Vec::new(),
            mention_ix: HashMap::new(),
            err: None,
            err_at: None,
            interrupt_at: None,
            newest_at: None,
            calls: HashMap::new(),
            agents: HashMap::new(),
            agents_done_at: None,
            ended: HashMap::new(),
            seen: HashSet::new(),
            bad_lines: 0,
        }
    }

    /// `last_prompt_at` for one main-thread, non-meta user entry (`txt` its stripped text):
    ///
    /// - a real prompt (text not starting with `<`) counts, unless it is a compact summary (the
    ///   CLI writes one as a user entry when it compacts the conversation);
    /// - so does one stamped `origin.kind: "human"` whatever its text starts with (the desktop
    ///   app's prompts can lead with a `<system-reminder>`, `<pasted_content>` or
    ///   `<artifact-view-context>` block), and one from another session (`prompt_origin`); an
    ///   entry with a known non-prompt origin (a task notification) never does, and one with no
    ///   `origin` (older transcripts, SDK prompts) or a kind `prompt_origin` doesn't know keeps
    ///   the text rule;
    /// - an image-only prompt (an image block, no text, no tool result) counts;
    /// - a slash command or skill (`<command-name>`, typed ones are `human` too) counts once a
    ///   reply follows it; its local output entries (`<local-command-…>`) keep it waiting, any
    ///   other user entry (a prompt, a tool result, a task notification) drops it.
    fn prompted(&mut self, e: &Json, content: Option<&Json>, txt: &str, at: Option<i64>) {
        let origin = prompt_origin(Some(e));
        if txt.starts_with('<') {
            if txt.contains("<command-name>") {
                self.command_at = at;
                return;
            }
            if origin != Some(true) {
                if has_origin(Some(e)) || !txt.starts_with("<local-command-") {
                    self.command_at = None;
                }
                return;
            }
        }
        self.command_at = None;
        if origin == Some(false)
            || txt.starts_with(INTERRUPTED)
            || get_truthy(Some(e), "isCompactSummary")
        {
            return;
        }
        if !txt.is_empty() || image_only(content) {
            self.last_prompt_at = self.last_prompt_at.max(at);
        }
    }

    /// `last_prompt_at` for one main-thread meta user entry: a message from another session
    /// (`prompt_origin`) is a prompt; any entry with another origin (a handback, a peer note, an
    /// unknown kind) drops a slash command waiting for its reply, so a local command a later
    /// meta-triggered reply follows isn't counted. One with no origin (a skill's body, which comes
    /// before the skill's reply; a caveat) leaves it.
    fn meta_prompted(&mut self, e: &Json, at: Option<i64>) {
        if !has_origin(Some(e)) {
            return;
        }
        self.command_at = None;
        if prompt_origin(Some(e)) == Some(true) {
            self.last_prompt_at = self.last_prompt_at.max(at);
        }
    }

    /// `last_prompt_at` for one main-thread, non-meta attachment entry: a queued command (one
    /// sent while the session was busy) in `prompt` mode is a prompt, at the entry's time, when
    /// its origin says so (`prompt_origin`: the user or another session, not a subagent's
    /// handback), or, with no origin that says, by the text rule (`is_text_prompt`) unless it is
    /// meta. A prompt-mode one drops a slash command waiting for its reply; another mode (a
    /// task notification) leaves it.
    fn queued(&mut self, e: &Json, at: Option<i64>) {
        let att = get(Some(e), "attachment");
        if get_str(att, "type") != Some("queued_command")
            || get_str(att, "commandMode") != Some("prompt")
        {
            return;
        }
        self.command_at = None;
        let prompt = prompt_origin(att)
            .unwrap_or_else(|| !get_truthy(att, "isMeta") && is_text_prompt(get(att, "prompt")));
        if prompt {
            self.last_prompt_at = self.last_prompt_at.max(at);
        }
    }

    /// The file was replaced (new inode) or truncated since the last read: start over.
    pub(crate) fn stale(&self, ino: u64, size: u64) -> bool {
        self.ino.is_some_and(|i| i != ino || size < self.offset)
    }

    /// Reads from where the last read stopped. `final_read` also reads a partial last line. The
    /// caller has stat'ed the file as a regular file (`open_stated`).
    pub(crate) fn read(&mut self, final_read: bool) -> std::io::Result<()> {
        let mut f = crate::providers::open_stated(&self.path)?;
        self.ino = Some(f.metadata()?.ino());
        f.seek(SeekFrom::Start(self.offset))?;
        let mut r = BufReader::new(f);
        let mut raw = Vec::new();
        loop {
            raw.clear();
            if r.read_until(b'\n', &mut raw)? == 0 {
                break;
            }
            if raw.last() != Some(&b'\n') && !final_read {
                break;
            }
            self.offset += raw.len() as u64;
            let line = String::from_utf8_lossy(&raw);
            self.feed(&line);
        }
        Ok(())
    }

    fn feed(&mut self, line: &str) {
        let n = self.n;
        self.n += 1;
        let Ok(e) = pyjson::loads_wanted(line, ENTRY) else {
            self.bad_lines += 1;
            return;
        };
        if !e.is_obj() {
            self.bad_lines += 1;
            return;
        }
        let t = get_str(Some(&e), "type");
        match t {
            Some("custom-title") => {
                if let Some(c) = get_str(Some(&e), "customTitle").filter(|c| !c.is_empty()) {
                    self.title = Some(c.to_owned());
                }
            }
            Some("ai-title") if self.title.as_deref().is_none_or(str::is_empty) => {
                self.title = get_str(Some(&e), "aiTitle").map(str::to_owned);
            }
            Some("summary") if self.title.as_deref().is_none_or(str::is_empty) => {
                self.title = get_str(Some(&e), "summary").map(str::to_owned);
            }
            _ => {}
        }
        let ts = get(Some(&e), "timestamp").filter(|v| v.truthy()).cloned();
        if let Some(ts) = &ts {
            if self.t0.is_none() {
                self.t0 = Some(ts.clone());
            }
            self.t1 = Some(ts.clone());
        }
        if self.cwd.as_deref().is_none_or(str::is_empty) {
            // `self.cwd or e.get("cwd")`. A non-string cwd would make ccsession raise later; it
            // reads as missing here.
            self.cwd = get_str(Some(&e), "cwd").map(str::to_owned);
        }
        if let Some(gb) = get_str(Some(&e), "gitBranch").filter(|b| !b.is_empty() && *b != "HEAD") {
            self.branch = Some(gb.to_owned());
        }
        if get_truthy(Some(&e), "isSidechain") {
            return;
        }
        if line.contains("<task-notification>") {
            self.notified(&e);
        }
        if get_truthy(Some(&e), "isMeta") {
            if t == Some("user") {
                self.meta_prompted(&e, iso_ms_json(ts.as_ref()));
            }
            return;
        }
        let msg = message(&e);
        match t {
            Some("attachment") => self.queued(&e, iso_ms_json(ts.as_ref())),
            Some("user") => {
                self.agent_result(&e, get(msg, "content"));
                self.newest_at = Some(n);
                let content = get(msg, "content");
                let txt = text_of(content);
                let txt = strip(&txt);
                let at = iso_ms_json(ts.as_ref());
                self.prompted(&e, content, txt, at);
                if txt.starts_with(INTERRUPTED) {
                    self.interrupt_at = Some(n);
                    return;
                }
                // An interrupt after context blocks stays skipped, as it was.
                let txt = unwrap_context(txt);
                if !txt.is_empty() && !txt.starts_with('<') && !txt.starts_with(INTERRUPTED) {
                    self.turns = self.turns.saturating_add(1);
                    if self.first.is_none() {
                        self.first = Some(txt.to_owned());
                    }
                    self.last_user = Some(txt.to_owned());
                    self.last_user_at = self.last_user_at.max(at);
                    self.interrupt_at = None;
                }
            }
            Some("assistant") => {
                self.newest_at = Some(n);
                self.err = api_error(&e);
                self.err_at = Some(n);
                // An entry the CLI writes itself (model `<synthetic>`, e.g. "No response
                // requested.") isn't a reply; an API error, synthetic too, answers a prompt.
                if self.err.is_some() || get_str(msg, "model") != Some("<synthetic>") {
                    self.last_asst_at = self.last_asst_at.max(iso_ms_json(ts.as_ref()));
                    // A reply answers the slash command before it: that was a prompt.
                    self.last_prompt_at = self.last_prompt_at.max(self.command_at.take());
                }
                if self.err.is_some() {
                    return;
                }
                let content = get(msg, "content");
                let txt = text_of(content);
                let txt = strip(&txt);
                if !txt.is_empty() {
                    self.last_asst = Some(txt.to_owned());
                }
                if let Some(Json::Arr(blocks)) = content {
                    // Whether this entry is a first copy, asked once per entry (on its first
                    // tracked call): ccsession asks `_first_copy(e)` per block, so the second
                    // tracked call in one entry ([Bash, Agent], [Agent, Agent]) was dropped.
                    let mut first_copy: Option<bool> = None;
                    for b in blocks {
                        if !(b.is_obj() && get_str(Some(b), "type") == Some("tool_use")) {
                            continue;
                        }
                        let input = get(Some(b), "input").cloned().unwrap_or(Json::Obj(vec![]));
                        self.count_mentions(&pyjson::dumps(&input));
                        let Some(name) = get_str(Some(b), "name").filter(|n| {
                            AGENT_TOOLS.contains(n) || *n == "TaskStop" || *n == SHELL_TOOL
                        }) else {
                            continue;
                        };
                        if !get_truthy(Some(b), "id")
                            || !*first_copy.get_or_insert_with(|| self.first_copy_uuid(&e))
                        {
                            continue;
                        }
                        // ccsession keys calls by any truthy id; only a string id can match a
                        // tool_result's tool_use_id here.
                        if let Some(id) = get_str(Some(b), "id") {
                            let inp = input.is_obj().then_some(&input);
                            let task = get(inp, "task_id")
                                .filter(|v| v.truthy())
                                .or_else(|| get(inp, "shell_id"))
                                .and_then(Json::as_str)
                                .map(str::to_owned);
                            self.calls.insert(
                                id.to_owned(),
                                Call {
                                    tool: name.to_owned(),
                                    launched: iso_ms_json(ts.as_ref()),
                                    task,
                                },
                            );
                        }
                    }
                }
            }
            _ => {}
        }
    }

    /// `root_rx.findall(text)`: `<root>/([A-Za-z0-9._-]+)`, non-overlapping, left to right.
    fn count_mentions(&mut self, text: &str) {
        let mut i = 0;
        while let Some(o) = text[i..].find(self.root.as_str()) {
            let s = i + o + self.root.len();
            let n = text[s..]
                .bytes()
                .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
                .count();
            if n == 0 {
                i += o + 1;
                continue;
            }
            let hit = &text[s..s + n];
            match self.mention_ix.get(hit) {
                Some(&j) => self.mentions[j].1 = self.mentions[j].1.saturating_add(1),
                None => {
                    self.mention_ix.insert(hit.to_owned(), self.mentions.len());
                    self.mentions.push((hit.to_owned(), 1));
                }
            }
            i = s + n;
        }
    }

    /// `_first_copy(e)`: false for an entry whose uuid was already read; true without a uuid.
    fn first_copy_uuid(&mut self, e: &Json) -> bool {
        let key = match get(Some(e), "uuid") {
            None | Some(Json::Null) => return true,
            Some(Json::Str(s)) => s.clone(),
            Some(other) => pyjson::dumps(other),
        };
        self.seen.insert(Seen::Uuid(key))
    }

    /// ccsession `_agent_result`: subagent launches and stops from tool results. Here also a Bash
    /// result with a `backgroundTaskId` starts a background shell (see `SHELL_TOOL`), from the
    /// call's launch.
    fn agent_result(&mut self, e: &Json, content: Option<&Json>) {
        let Some(Json::Arr(blocks)) = content else {
            return;
        };
        let tur = get(Some(e), "toolUseResult").filter(|t| t.is_obj());
        let at = iso_ms_json(get(Some(e), "timestamp"));
        for b in blocks {
            if !(b.is_obj() && get_str(Some(b), "type") == Some("tool_result")) {
                continue;
            }
            let call = get_str(Some(b), "tool_use_id").and_then(|id| self.calls.remove(id));
            let Some(call) = call else { continue };
            if AGENT_TOOLS.contains(&call.tool.as_str()) {
                match get_str(tur, "agentId") {
                    Some(agent) if get_str(tur, "status") == Some("async_launched") => {
                        let launched = call.launched.filter(|&ms| ms != 0).or(at);
                        self.start(agent, launched);
                    }
                    _ => self.agents_done_at = at.filter(|&a| a != 0).or(self.agents_done_at),
                }
            } else if call.tool == SHELL_TOOL {
                if let Some(shell) = get_str(tur, "backgroundTaskId").filter(|s| !s.is_empty()) {
                    let launched = call.launched.filter(|&ms| ms != 0).or(at);
                    self.start(shell, launched);
                }
            } else if call.tool == "TaskStop" && !get_truthy(Some(b), "is_error") {
                // `self.agents.pop(task, None)` is tested for truth: a launch ms of None or 0
                // stops the agent without moving agents_done_at.
                let popped = call.task.as_deref().and_then(|t| self.agents.remove(t));
                if popped.flatten().is_some_and(|ms| ms != 0) {
                    self.agents_done_at = at.filter(|&a| a != 0).or(self.agents_done_at);
                }
            }
        }
        if let Some(agent) = get_str(tur, "resumedAgentId")
            && self.first_copy_uuid(e)
        {
            self.start(agent, at);
        }
    }

    /// ccsession `_notified`: a background agent (or shell) stops at its first final notification.
    fn notified(&mut self, e: &Json) {
        for block in notifications(e) {
            let first = self.seen.insert(Seen::Block(block.clone()));
            let status = task_status(&block);
            if !first || status.is_none_or(|s| s == "running") {
                continue;
            }
            let at = iso_ms_json(get(Some(e), "timestamp"));
            for task in task_ids(&block) {
                let task = strip(task);
                // `pop(...) is not None`: an agent stored with a launch ms of None counts as
                // not started.
                match self.agents.remove(task) {
                    Some(Some(_)) => {
                        self.agents_done_at = at.filter(|&a| a != 0).or(self.agents_done_at)
                    }
                    _ => {
                        self.ended.insert(task.to_owned(), at);
                    }
                }
            }
        }
    }

    /// ccsession `_start`: a background agent (or shell) starts, unless its notification came first.
    fn start(&mut self, agent: &str, launched: Option<i64>) {
        if let Some(ended) = self.ended.remove(agent) {
            self.agents_done_at = [self.agents_done_at, ended]
                .into_iter()
                .flatten()
                .filter(|&ms| ms != 0)
                .max();
        } else {
            self.agents.insert(agent.to_owned(), launched);
        }
    }

    /// ccsession `running_agents`, values only: foreground Agent calls without a result and
    /// background agents and shells without a final notification or TaskStop.
    fn running_agents(&self) -> Vec<Option<i64>> {
        let mut out: Vec<Option<i64>> = self
            .calls
            .iter()
            .filter(|(id, c)| {
                AGENT_TOOLS.contains(&c.tool.as_str()) && !self.agents.contains_key(*id)
            })
            .map(|(_, c)| c.launched)
            .collect();
        out.extend(self.agents.values().copied());
        out
    }

    pub(crate) fn facts(&self) -> Facts {
        let (outcome, error, error_newest) = outcome_of(
            self.err.as_ref(),
            self.err_at,
            self.interrupt_at,
            self.newest_at,
        );
        Facts {
            id: stem(&self.path),
            cwd: self.cwd.clone(),
            branch: self.branch.clone(),
            title: self.title.clone(),
            first_prompt: self.first.clone(),
            last_prompt: self.last_user.clone(),
            last_reply: self.last_asst.clone(),
            created: iso_ms_json(self.t0.as_ref()),
            last: iso_ms_json(self.t1.as_ref()),
            last_message: self.last_user_at.max(self.last_asst_at),
            last_prompt_at: self.last_prompt_at,
            turns: self.turns,
            mentions: self.mentions.clone(),
            outcome,
            error,
            error_newest,
            agents: self.running_agents(),
            agents_done_at: self.agents_done_at,
            path: Some(self.path.clone()),
        }
    }
}

/// `os.path.splitext(os.path.basename(p))[0]`.
pub(crate) fn stem(p: &Path) -> String {
    let name = p
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // splitext ignores leading dots: ".x" has no extension.
    let lead = name.len() - name.trim_start_matches('.').len();
    match name[lead..].rfind('.') {
        Some(i) => name[..lead + i].to_owned(),
        None => name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regex_ports() {
        let b = "<task-notification><task-id> a1 </task-id><task-id></task-id><task-id>b<x</task-id>\
                 <status>Done</status><status>completed</status><task-id>c2</task-id></task-notification>";
        assert_eq!(task_ids(b), vec![" a1 ", "c2"]);
        assert_eq!(task_status(b), Some("completed"));
        let t = "x<task-notification>1</task-notification><task-notification>2\n</task-notification>\
                 <task-notification>open";
        assert_eq!(
            notification_blocks(t),
            vec![
                "<task-notification>1</task-notification>",
                "<task-notification>2\n</task-notification>"
            ]
        );
    }

    #[test]
    fn mentions_follow_findall() {
        let mut s = TranscriptScan::new(Path::new("/x/s.jsonl"), "/r/P/");
        s.count_mentions(r#"{"a": "/r/P/toys/x /r/P/ /r/P/garden/y /r/P/toys", "b": "/r/P/.."}"#);
        assert_eq!(
            s.mentions,
            vec![("toys".into(), 2), ("garden".into(), 1), ("..".into(), 1)]
        );
    }

    /// A main-thread queued command (`attachment`) at `at`: `top` the entry's own extra keys,
    /// `prompt` its prompt (JSON), `extra` the attachment's other keys.
    fn queued_entry(at: &str, top: &str, prompt: &str, extra: &str) -> String {
        format!(
            r#"{{"type":"attachment","timestamp":"2026-10-01T{at}Z"{top},"attachment":{{"type":"queued_command","prompt":{prompt}{extra}}}}}"#
        )
    }

    fn scan(lines: &[String]) -> Facts {
        let mut s = TranscriptScan::new(Path::new("/x/s.jsonl"), "/r/P");
        for l in lines {
            s.feed(l);
        }
        s.facts()
    }

    fn bash(at: &str, id: &str, background: bool) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"2026-10-01T{at}Z","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"Bash","input":{{"command":"sleep 9","run_in_background":{background}}}}}]}}}}"#
        )
    }

    fn result(at: &str, id: &str, tur: &str) -> String {
        format!(
            r#"{{"type":"user","timestamp":"2026-10-01T{at}Z","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":"ok"}}]}},"toolUseResult":{tur}}}"#
        )
    }

    fn enqueue(at: &str, task: &str, status: &str) -> String {
        format!(
            r#"{{"type":"queue-operation","operation":"enqueue","timestamp":"2026-10-01T{at}Z","content":"<task-notification>\n<task-id>{task}</task-id>\n<status>{status}</status>\n</task-notification>"}}"#
        )
    }

    const T0: i64 = 1_790_856_000_000; // 2026-10-01T12:00:00Z

    #[test]
    fn background_shells_run_until_a_final_notification() {
        let mut lines = vec![
            bash("12:00:05", "t1", true),
            result("12:00:06", "t1", r#"{"backgroundTaskId":"b1"}"#),
            // Sent to the background while running: no run_in_background, still a shell.
            bash("12:00:07", "t2", false),
            result("12:00:30", "t2", r#"{"backgroundTaskId":"b2"}"#),
            // A foreground Bash call is not a task, with or without its result.
            bash("12:00:31", "t3", false),
            result("12:00:32", "t3", r#"{"stdout":"done"}"#),
            bash("12:00:33", "t4", false),
        ];
        let f = scan(&lines);
        let mut running = f.agents.clone();
        running.sort();
        assert_eq!(running, vec![Some(T0 + 5_000), Some(T0 + 7_000)]);
        assert_eq!(f.agents_done_at, None);

        lines.push(enqueue("12:01:00", "b1", "running"));
        lines.push(enqueue("12:01:10", "b1", "completed"));
        let f = scan(&lines);
        assert_eq!(f.agents, vec![Some(T0 + 7_000)]);
        assert_eq!(f.agents_done_at, Some(T0 + 70_000));

        lines.push(enqueue("12:02:00", "b2", "killed"));
        // A second copy of a final notification changes nothing.
        lines.push(enqueue("12:02:30", "b2", "killed"));
        let f = scan(&lines);
        assert_eq!(f.agents, vec![]);
        assert_eq!(f.agents_done_at, Some(T0 + 120_000));
    }

    #[test]
    fn task_stop_ends_a_background_shell() {
        let stop = r#"{"type":"assistant","timestamp":"2026-10-01T12:01:00Z","message":{"content":[{"type":"tool_use","id":"t2","name":"TaskStop","input":{"task_id":"b1"}}]}}"#;
        let f = scan(&[
            bash("12:00:05", "t1", true),
            result("12:00:06", "t1", r#"{"backgroundTaskId":"b1"}"#),
            stop.to_owned(),
            result(
                "12:01:01",
                "t2",
                r#"{"task_id":"b1","task_type":"local_bash"}"#,
            ),
        ]);
        assert_eq!(f.agents, vec![]);
        assert_eq!(f.agents_done_at, Some(T0 + 61_000));
    }

    #[test]
    fn every_tracked_call_in_one_entry_counts() {
        let entry = r#"{"type":"assistant","uuid":"u1","timestamp":"2026-10-01T12:00:05Z","message":{"content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 9","run_in_background":true}},{"type":"tool_use","id":"t2","name":"Agent","input":{"prompt":"go","run_in_background":true}}]}}"#;
        let lines = [
            entry.to_owned(),
            result("12:00:06", "t1", r#"{"backgroundTaskId":"b1"}"#),
            result(
                "12:00:07",
                "t2",
                r#"{"status":"async_launched","agentId":"a1"}"#,
            ),
            // A second copy of the entry (same uuid) launches nothing again.
            entry.to_owned(),
        ];
        let f = scan(&lines);
        assert_eq!(f.agents, vec![Some(T0 + 5_000), Some(T0 + 5_000)]);
        let mut s = TranscriptScan::new(Path::new("/x/s.jsonl"), "/r/P");
        for l in &lines {
            s.feed(l);
        }
        assert!(s.calls.is_empty());
    }

    #[test]
    fn monitor_tasks_are_not_counted() {
        let monitor = r#"{"type":"assistant","timestamp":"2026-10-01T12:00:05Z","message":{"content":[{"type":"tool_use","id":"t1","name":"Monitor","input":{"command":"tail -f x","timeout_ms":600000}}]}}"#;
        let f = scan(&[
            monitor.to_owned(),
            result("12:00:06", "t1", r#"{"taskId":"m1","timeoutMs":600000}"#),
        ]);
        assert_eq!(f.agents, vec![]);
    }

    fn entry(kind: &str, at: &str, extra: &str, content: &str) -> String {
        format!(
            r#"{{"type":"{kind}","timestamp":"2026-10-01T{at}Z"{extra},"message":{{"content":{content}}}}}"#
        )
    }

    /// The last message is the later of the last real prompt and the last main-thread assistant
    /// entry; entries that aren't messages leave it alone.
    #[test]
    fn last_message_is_the_newest_prompt_or_reply() {
        let mut lines = vec![
            entry("user", "12:00:00", "", r#""first question""#),
            entry(
                "assistant",
                "12:00:10",
                "",
                r#"[{"type":"text","text":"an answer"}]"#,
            ),
        ];
        assert_eq!(scan(&lines).last_message, Some(T0 + 10_000));

        // Not messages: a meta entry, a sidechain prompt and reply, a tool result, a command
        // wrapper, an interrupt, a system entry, a title.
        lines.extend([
            entry("user", "12:01:00", r#","isMeta":true"#, r#""caveat""#),
            entry(
                "user",
                "12:01:01",
                r#","isSidechain":true"#,
                r#""sub prompt""#,
            ),
            entry(
                "assistant",
                "12:01:02",
                r#","isSidechain":true"#,
                r#"[{"type":"text","text":"sub reply"}]"#,
            ),
            result("12:01:03", "t9", "{}"),
            entry(
                "user",
                "12:01:04",
                "",
                r#""<command-name>/clear</command-name>""#,
            ),
            entry("user", "12:01:05", "", r#""[Request interrupted by user]""#),
            r#"{"type":"system","timestamp":"2026-10-01T12:01:06Z","content":"done"}"#.to_owned(),
            r#"{"type":"custom-title","customTitle":"Named"}"#.to_owned(),
        ]);
        let f = scan(&lines);
        assert_eq!(f.last_message, Some(T0 + 10_000));
        assert_eq!(f.last, Some(T0 + 66_000));

        // A prompt moves it, and so does the reply after it (a tool call counts as a reply).
        lines.push(entry("user", "12:02:00", "", r#""next question""#));
        assert_eq!(scan(&lines).last_message, Some(T0 + 120_000));
        lines.push(entry(
            "assistant",
            "12:02:05",
            "",
            r#"[{"type":"tool_use","id":"t1","name":"Read","input":{}}]"#,
        ));
        assert_eq!(scan(&lines).last_message, Some(T0 + 125_000));
        // A synthetic entry isn't a reply; an API error is.
        lines.push(entry(
            "assistant",
            "12:03:00",
            "",
            r#"[{"type":"text","text":"No response requested."}],"model":"<synthetic>""#,
        ));
        assert_eq!(scan(&lines).last_message, Some(T0 + 125_000));
        lines.push(entry(
            "assistant",
            "12:03:10",
            r#","isApiErrorMessage":true,"error":"rate_limit""#,
            r#"[{"type":"text","text":"limit reached"}],"model":"<synthetic>""#,
        ));
        assert_eq!(scan(&lines).last_message, Some(T0 + 190_000));
        // Out of order (a prompt stamped before the reply it follows): the later stands.
        lines.push(entry("user", "12:02:01", "", r#""queued question""#));
        assert_eq!(scan(&lines).last_message, Some(T0 + 190_000));

        assert_eq!(scan(&[]).last_message, None);
    }

    /// The last prompt is the last thing the user sent: a real prompt; not a reply, a task
    /// notification, a meta or sidechain entry, an interrupt or a compact summary (SY-42's hold
    /// clear).
    #[test]
    fn last_prompt_at_moves_on_real_prompts_only() {
        let mut lines = vec![entry("user", "12:00:00", "", r#""first question""#)];
        assert_eq!(scan(&lines).last_prompt_at, Some(T0));
        lines.extend([
            entry(
                "assistant",
                "12:00:10",
                "",
                r#"[{"type":"text","text":"an answer"}]"#,
            ),
            entry(
                "user",
                "12:01:00",
                "",
                r#""<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n</task-notification>""#,
            ),
            entry("user", "12:01:05", r#","isMeta":true"#, r#""caveat""#),
            entry(
                "user",
                "12:01:06",
                r#","isSidechain":true"#,
                r#""sub prompt""#,
            ),
            entry("user", "12:01:07", "", r#""[Request interrupted by user]""#),
            entry(
                "user",
                "12:01:08",
                r#","isCompactSummary":true"#,
                r#""This session is being continued from a previous conversation.""#,
            ),
        ]);
        let f = scan(&lines);
        assert_eq!(f.last_prompt_at, Some(T0));
        // The compact summary still counts as a turn and a message (ccsession's rules).
        assert_eq!((f.turns, f.last_message), (2, Some(T0 + 68_000)));
        lines.push(entry("user", "12:02:00", "", r#""next question""#));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 120_000));
        // With no `origin`, text leading with a tag isn't a prompt.
        lines.push(entry(
            "user",
            "12:03:00",
            "",
            r#""<system-reminder>x</system-reminder>\nquestion""#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 120_000));
        // A desktop prompt (`origin` human) is one, whatever it leads with: a reminder block
        // before the prompt's, a reminder in the prompt's own block, pasted content alone.
        let human = r#","origin":{"kind":"human"}"#;
        for (at, content, want) in [
            (
                "12:04:00",
                r#"[{"type":"text","text":"<system-reminder>x</system-reminder>"},{"type":"text","text":"question"}]"#,
                240_000,
            ),
            (
                "12:05:00",
                r#""<system-reminder>x</system-reminder>\nquestion""#,
                300_000,
            ),
            (
                "12:06:00",
                r#""<pasted_content>some text</pasted_content>""#,
                360_000,
            ),
        ] {
            lines.push(entry("user", at, human, content));
            assert_eq!(scan(&lines).last_prompt_at, Some(T0 + want), "{content}");
        }
        // Not other origins.
        lines.push(entry(
            "user",
            "12:07:00",
            r#","origin":{"kind":"task-notification"}"#,
            r#""<task-notification>\n<status>completed</status>\n</task-notification>""#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 360_000));
        assert_eq!(scan(&[]).last_prompt_at, None);
    }

    /// A slash command or skill is a prompt once a reply answers it; a local command (its own
    /// output, no reply) isn't, nor is one a later user entry overtook. An image-only prompt is
    /// one; a tool result isn't.
    #[test]
    fn last_prompt_at_counts_answered_commands_and_image_prompts() {
        // Typed, so `origin` human: still a command, waiting for its reply.
        let command = |at: &str, name: &str| {
            entry(
                "user",
                at,
                r#","origin":{"kind":"human"}"#,
                &format!(
                    r#""<command-message>{name}</command-message>\n<command-name>/{name}</command-name>""#
                ),
            )
        };
        let reply = |at: &str| entry("assistant", at, "", r#"[{"type":"text","text":"done"}]"#);
        let mut lines = vec![
            entry("user", "12:00:00", "", r#""first question""#),
            reply("12:00:05"),
        ];
        // A local command: its output, no reply.
        lines.extend([
            command("12:01:00", "model"),
            entry(
                "user",
                "12:01:00",
                "",
                r#""<local-command-stdout>Set model</local-command-stdout>""#,
            ),
        ]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0));
        // A tool result, then a reply: the local command stays uncounted.
        lines.extend([result("12:01:30", "t1", "{}"), reply("12:01:31")]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0));
        // A skill the model answers: a prompt, at the command's time.
        lines.extend([command("12:02:00", "review"), reply("12:02:09")]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 120_000));
        // A synthetic entry is no reply.
        lines.extend([
            command("12:03:00", "custom"),
            entry(
                "assistant",
                "12:03:01",
                "",
                r#"[{"type":"text","text":"No response requested."}],"model":"<synthetic>""#,
            ),
        ]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 120_000));
        // An image with no text is a prompt; a tool result carrying an image isn't.
        lines.push(entry(
            "user",
            "12:04:00",
            "",
            r#"[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}]"#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 240_000));
        lines.push(entry(
            "user",
            "12:05:00",
            "",
            r#"[{"type":"tool_result","tool_use_id":"t2","content":"ok"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}]"#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 240_000));
        // A local command, then a reply a subagent's handback (meta, origin peer) brought on:
        // the handback dropped the command.
        lines.extend([
            command("12:06:00", "compact"),
            entry(
                "user",
                "12:06:01",
                "",
                r#""<local-command-stdout>Compacted</local-command-stdout>""#,
            ),
            entry(
                "user",
                "12:06:30",
                r#","isMeta":true,"origin":{"kind":"peer","handback":true}"#,
                r#""<teammate-message>done</teammate-message>""#,
            ),
            reply("12:06:31"),
        ]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 240_000));
        // A skill's body (meta, no origin) comes before its reply: the skill still counts.
        lines.extend([
            command("12:07:00", "custom-skill"),
            entry(
                "user",
                "12:07:00",
                r#","isMeta":true"#,
                r#""the skill's body""#,
            ),
            reply("12:07:05"),
        ]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 420_000));
        // A task notification queued before the reply leaves a skill waiting; a prompt queued
        // then drops it (and counts itself).
        let notification = || {
            queued_entry(
                "12:08:01",
                "",
                r#""<task-notification>x</task-notification>""#,
                r#","commandMode":"task-notification","origin":{"kind":"task-notification"}"#,
            )
        };
        lines.extend([
            command("12:08:00", "review"),
            notification(),
            reply("12:08:05"),
        ]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 480_000));
        lines.extend([
            command("12:09:00", "review"),
            queued_entry(
                "12:09:01",
                "",
                r#""more""#,
                r#","commandMode":"prompt","origin":{"kind":"human"}"#,
            ),
            reply("12:09:05"),
        ]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 541_000));
    }

    /// A prompt sent while the session was busy (a queued command in `prompt` mode) is one at
    /// its own time, so it clears a hold set before it; a queued task notification or subagent
    /// handback isn't. A message from another session is one; a handback isn't (SY-42).
    #[test]
    fn last_prompt_at_counts_queued_prompts_and_session_messages() {
        let queued_with =
            |at: &str, top: &str, extra: &str| queued_entry(at, top, r#""queued""#, extra);
        let queued = |at: &str, extra: &str| queued_with(at, "", extra);
        let held_at = T0 + 30_000;
        let mut lines = vec![
            entry("user", "12:00:00", "", r#""first question""#),
            entry(
                "assistant",
                "12:00:05",
                "",
                r#"[{"type":"text","text":"working"}]"#,
            ),
        ];
        // Not prompts: a task notification, a handback, any other mode.
        lines.extend([
            queued(
                "12:01:00",
                r#","commandMode":"task-notification","origin":{"kind":"task-notification"}"#,
            ),
            queued(
                "12:01:10",
                r#","commandMode":"prompt","isMeta":true,"origin":{"kind":"peer","handback":true}"#,
            ),
            queued("12:01:20", r#","commandMode":"bash""#),
            queued("12:01:30", r#","commandMode":"prompt","isMeta":true"#),
        ]);
        let f = scan(&lines);
        assert_eq!(f.last_prompt_at, Some(T0));
        assert!(f.last_prompt_at <= Some(held_at), "the hold stays");
        // A prompt queued while busy, after the hold: it clears it.
        lines.push(queued(
            "12:02:00",
            r#","commandMode":"prompt","origin":{"kind":"human"}"#,
        ));
        let f = scan(&lines);
        assert_eq!(f.last_prompt_at, Some(T0 + 120_000));
        assert!(f.last_prompt_at > Some(held_at), "the hold clears");
        // With no origin (an older transcript) too.
        lines.push(queued("12:03:00", r#","commandMode":"prompt""#));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 180_000));
        // Another session's message, as a meta entry or queued: a prompt. A handback isn't.
        let peer = r#","isMeta":true,"origin":{"kind":"peer","fromSession":"s2"}"#;
        lines.push(entry(
            "user",
            "12:04:00",
            peer,
            r#""<message>hi</message>""#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 240_000));
        lines.push(queued(
            "12:05:00",
            r#","commandMode":"prompt","isMeta":true,"origin":{"kind":"peer","fromSession":"s2"}"#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 300_000));
        lines.push(entry(
            "user",
            "12:06:00",
            r#","isMeta":true,"origin":{"kind":"peer","handback":true}"#,
            r#""<message>done</message>""#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 300_000));
        // Sidechain and meta-flagged entries never count.
        let human = r#","commandMode":"prompt","origin":{"kind":"human"}"#;
        lines.extend([
            queued_with("12:07:00", r#","isSidechain":true"#, human),
            queued_with("12:08:00", r#","isMeta":true"#, human),
        ]);
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 300_000));
        // With no origin, the text rule: a wrapper (an event) isn't a prompt; text of its own or
        // an image is.
        let mode = r#","commandMode":"prompt""#;
        lines.push(queued_entry(
            "12:09:00",
            "",
            r#""<ci-monitor-event id=\"1\">passed</ci-monitor-event>""#,
            mode,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 300_000));
        lines.push(queued_entry(
            "12:10:00",
            "",
            r#"[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AA=="}}]"#,
            mode,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 600_000));
        lines.push(queued_entry(
            "12:11:00",
            "",
            r#"[{"type":"text","text":"a question"}]"#,
            mode,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 660_000));
        // A peer the desktop host delivered (`from`, `hostInjected`) is another session's
        // message; one naming no sender session isn't.
        lines.push(entry(
            "user",
            "12:12:00",
            r#","isMeta":true,"origin":{"kind":"peer","from":"s3","senderTaskId":"t1"}"#,
            r#""<message>note</message>""#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 660_000));
        lines.push(entry(
            "user",
            "12:13:00",
            r#","isMeta":true,"origin":{"kind":"peer","from":"s3","hostInjected":true}"#,
            r#""<message>hi</message>""#,
        ));
        assert_eq!(scan(&lines).last_prompt_at, Some(T0 + 780_000));
    }

    /// An origin kind this doesn't know leaves a user entry to the text rule; the known
    /// non-prompt kinds never count.
    #[test]
    fn last_prompt_at_reads_unknown_origins_by_their_text() {
        let mut lines = vec![entry("user", "12:00:00", "", r#""first question""#)];
        for (at, origin, content, want) in [
            ("12:01:00", "coordinator", r#""a plain note""#, 0),
            ("12:02:00", "task-notification", r#""a plain note""#, 0),
            ("12:03:00", "something-new", r#""<wrapped>x</wrapped>""#, 0),
            ("12:04:00", "something-new", r#""a plain prompt""#, 240_000),
        ] {
            let extra = format!(r#","origin":{{"kind":"{origin}"}}"#);
            lines.push(entry("user", at, &extra, content));
            assert_eq!(
                scan(&lines).last_prompt_at,
                Some(T0 + want),
                "{origin} {content}"
            );
        }
    }

    /// Leading context blocks are read past for prompts and turns (SY-43), not for the hold
    /// clear (`last_prompt_at`, unchanged).
    #[test]
    fn prompts_read_past_leading_context_blocks() {
        for (txt, want) in [
            ("<system-reminder>\nx\n</system-reminder>\n\nbrief", "brief"),
            (
                "<system-reminder>a</system-reminder><artifact-view-context id=\"1\">b</artifact-view-context> q",
                "q",
            ),
            ("<system-reminder>open", "<system-reminder>open"),
            (
                "<system-reminderish>x</system-reminderish> q",
                "<system-reminderish>x</system-reminderish> q",
            ),
            ("<system-reminder>x</system-reminder>", ""),
            (
                "<pasted_content>p</pasted_content> q",
                "<pasted_content>p</pasted_content> q",
            ),
            ("plain", "plain"),
            (
                "<system-reminder>says </system-reminder> here</system-reminder>\nq",
                "<system-reminder>says </system-reminder> here</system-reminder>\nq",
            ),
        ] {
            assert_eq!(unwrap_context(txt), want, "{txt}");
        }
        let lines = vec![
            entry(
                "user",
                "12:00:00",
                "",
                r#""<system-reminder>x</system-reminder>\nbrief""#,
            ),
            entry(
                "user",
                "12:01:00",
                "",
                r#""<system-reminder>x</system-reminder>\n<task-notification>n</task-notification>""#,
            ),
            entry(
                "user",
                "12:02:00",
                "",
                r#""<system-reminder>x</system-reminder>\n[Request interrupted by user]""#,
            ),
        ];
        let f = scan(&lines);
        assert_eq!(f.first_prompt.as_deref(), Some("brief"));
        assert_eq!(f.last_prompt.as_deref(), Some("brief"));
        assert_eq!(f.turns, 1);
        assert_eq!(f.last_prompt_at, None);
    }

    #[test]
    fn stem_is_splitext() {
        assert_eq!(stem(Path::new("/a/b.c.jsonl")), "b.c");
        assert_eq!(stem(Path::new("/a/.x")), ".x");
        assert_eq!(stem(Path::new("/a/x")), "x");
    }
}
