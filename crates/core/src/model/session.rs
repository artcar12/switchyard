//! One coding-agent session, as the UI and `switchyard --once --json` see it.
//!
//! The field set follows ccsession's Session v1 (the reference for Claude Code) plus `provider`,
//! minus what spec §2 drops (`class_source`, tickets). Timestamps are epoch milliseconds.

use serde::{Deserialize, Serialize};
use ts_rs::TS;

pub use super::provider::ProviderId;

/// Work or personal (spec §2 Classification).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    Work,
    Personal,
}

/// Live status of a session with a running process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum LiveStatus {
    Waiting,
    Busy,
    Idle,
    Error,
    Unknown,
}

/// code: a desktop-app Code session; cowork: a desktop-app Cowork session; cli: no desktop record
/// (terminal, IDE, SDK, and every opencode and agy session).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum SessionKind {
    Code,
    Cowork,
    Cli,
}

/// How Open reaches a session (plugin design §6): in its agent's own app (`native`, a provider
/// with `native_open`), by resuming it in a terminal (`terminal`, one with `resume`), or not at all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OpenTarget {
    Native,
    Terminal,
    #[default]
    None,
}

/// error: the last assistant entry is an API error with no successful turn after it.
/// interrupted: the last user entry is a user interrupt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Error,
    Interrupted,
}

/// How `project` was found: from the cwd, from the paths tool calls touched, or not at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum ProjectSource {
    Cwd,
    Mentions,
    None,
}

/// A pull request a session mentions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Pr {
    pub number: Option<u32>,
    pub url: Option<String>,
    pub repo: Option<String>,
    pub state: Option<String>,
    pub branch: Option<String>,
}

impl Pr {
    /// Its state says it's open (`open`, or GitLab's `opened`), in any case.
    pub fn is_open(&self) -> bool {
        self.state
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("open") || s.eq_ignore_ascii_case("opened"))
    }

    /// Its state says it's merged, in any case.
    pub fn is_merged(&self) -> bool {
        self.state
            .as_deref()
            .is_some_and(|s| s.eq_ignore_ascii_case("merged"))
    }
}

/// One session: index fields plus live fields (null when no process is running). The live status
/// itself is not here: `LiveSession` carries it, non-null, and list rows carry it nullable.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Session {
    pub id: String,
    pub provider: ProviderId,
    /// This machine's name. Nothing syncs between machines; the field labels exports.
    pub machine: String,
    /// Account label: the desktop instance's account, or the CLI account label.
    pub account: String,
    /// Claude desktop instance: the name of the data dir holding the session's record
    /// (`Claude`, `Claude-personal`); null without a desktop record (ccsession `instance`).
    pub instance: Option<String>,
    /// Claude desktop account id: the record's account folder; null without a desktop record
    /// (ccsession `account`).
    pub account_id: Option<String>,
    pub kind: SessionKind,
    /// How Open reaches it; with `archivable` and `dormant_eligible`, the per-row routing its
    /// provider sets and the engine checks against the provider's capabilities (plugin design §6).
    /// Open, Archive and the dormant query go by these, never by `kind`. Not in Session v1; an
    /// older snapshot reads as `none`, false, false.
    #[serde(default)]
    pub open_via: OpenTarget,
    /// It can be archived (Claude Code: it has a desktop record).
    #[serde(default)]
    pub archivable: bool,
    /// Idle without a process, it still counts as present (Claude Code: a desktop Code session).
    #[serde(default)]
    pub dormant_eligible: bool,
    /// The tag of its `instance`, as its provider makes it (with `instances`); set by the engine.
    /// Not in Session v1.
    #[serde(default)]
    pub instance_tag: Option<String>,
    /// The tag of its `account_id`, as its provider makes it (with `accounts`); set by the
    /// engine. Not in Session v1.
    #[serde(default)]
    pub account_tag: Option<String>,
    pub class: Class,
    /// The project is internal tooling (the shared project-classes file's `tooling` list, spec §2
    /// Classification), and so work. False without the file.
    #[serde(default)]
    pub tooling: bool,
    /// Repo name, with `.claude/worktrees/<x>` folded into its repo.
    pub project: Option<String>,
    pub project_source: ProjectSource,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    /// Title, clipped to `constants::TITLE_CLIP` characters.
    pub title: Option<String>,
    /// Desktop record's post-turn summary.
    pub summary: Option<String>,
    /// Desktop record's post-turn "needs the user" flag.
    pub needs_user: Option<bool>,
    /// What the user needs to do, as the desktop record words it (`postTurnSummary.needs_action`,
    /// stripped); null when it says nothing or isn't text. Not in Session v1.
    pub needs_action_text: Option<String>,
    /// Prompts and reply, clipped to `constants::PROMPT_CLIP` characters.
    pub first_prompt: Option<String>,
    pub last_prompt: Option<String>,
    pub last_reply: Option<String>,
    pub created: Option<i64>,
    /// The newest activity the agent's store records (Claude Code: the later of the desktop
    /// record's `lastActivityAt` and the transcript's last entry of any kind; opencode: the
    /// session row's `time_updated`; agy: the summary's last modified time). Change detection and
    /// search re-indexing watch it.
    pub last: Option<i64>,
    /// The newest real message, a user prompt or the agent's reply (Claude Code: the later of the
    /// last real user prompt and the last main-thread assistant entry, not counting entries the
    /// CLI writes itself; opencode: the latest message end, a reply's completion else a message's
    /// creation; agy: the newest user or model step). Opening a session doesn't move it, so
    /// "last used" (recency, idle and dormant clocks, search, the summary prompt) reads it; null
    /// before the first message. Not in Session v1.
    #[serde(default)]
    pub last_message: Option<i64>,
    /// The newest real user prompt, epoch ms (Claude Code: the last real user prompt, by
    /// `last_message`'s rules; opencode: the newest user message's creation; agy: the newest
    /// `USER_INPUT` step, or the summary's last user input when later). A hold clears once this
    /// passes it (SY-42); a status change alone doesn't. Internal: not serialised.
    #[serde(skip)]
    #[ts(skip)]
    pub last_prompt_at: Option<i64>,
    pub turns: u32,
    /// Desktop record's archive flag.
    pub archived: bool,
    /// Has a desktop record but no live process.
    pub dormant: bool,
    pub outcome: Outcome,
    /// Transcript error kind, e.g. `rate_limit`.
    pub error_kind: Option<String>,
    pub api_status: Option<u16>,
    /// When a limit resets, if the error names it.
    pub resets_at: Option<i64>,
    pub prs: Vec<Pr>,
    /// Whether the session's work is finished by its PRs (spec §2 Classification,
    /// `classify::pr_finished`): a work project's once a PR is open or merged, a tooling or
    /// personal project's only once merged with none still open. Null when none of its PRs is
    /// open or merged.
    #[serde(default)]
    pub pr_finished: Option<bool>,
    /// The session that started this one (a linked session, such as a Claude desktop side
    /// session or fork), by its `id` under the same provider (with `linked`); null when it has no
    /// parent or its provider can't find the parent's id. The parent may not be in the snapshot
    /// (archived, ended or never indexed). Not a subagent: those are folded into their parent and
    /// are no session. Not in Session v1.
    #[serde(default)]
    pub parent_id: Option<String>,
    /// Desktop record id (`local_...`); live files carry it as `hostSessionId`.
    pub host_session_id: Option<String>,
    /// Live file's entrypoint (`claude-desktop`, `cli`, ...).
    pub entrypoint: Option<String>,
    /// The agent's process, while live.
    pub pid: Option<u32>,
    /// Live process start.
    pub started: Option<i64>,
    /// When the current status began; null when not live.
    pub status_since: Option<i64>,
    /// What a waiting session waits for (permission, question, ...).
    pub waiting_for: Option<String>,
}

impl Session {
    /// When the session was last used: its last message, else (no message yet) its `last`.
    pub fn last_used(&self) -> Option<i64> {
        self.last_message.or(self.last)
    }
}

/// A session with a running process: a `Session` plus its (always present) live status. This is
/// what `SessionProvider::live` returns; serialised, it is one flat object like ccsessiond's
/// `/v1/live` rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LiveSession {
    #[serde(flatten)]
    pub session: Session,
    pub status: LiveStatus,
}
