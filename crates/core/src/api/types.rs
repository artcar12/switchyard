//! Request and response bodies of the REST-shaped api (spec §3 transport seam). Shaped after what
//! the UI copied from claude-dash `web/src/api.ts` reads, minus what spec §3 removes (machines,
//! settings revisions, diagnose, the command queue, tickets).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use ts_rs::TS;

use crate::model::{
    Class, LiveStatus, MetaKind, Pr, ProviderId, Session, Topic, TopicItem, UserMeta,
};
use crate::providers::registry::{Capability, Manifest, TagWording};

/// What `api(method, path, body)` returns: an HTTP-style status and a JSON body. Error bodies are
/// `ApiErrorBody`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ApiResponse {
    pub status: u16,
    #[ts(type = "unknown")]
    pub body: Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ApiErrorBody {
    /// What went wrong, for people.
    pub error: String,
    /// What went wrong, for code: set by routes whose refusals the UI tells apart (archive and
    /// open, with ccsession's codes; config open).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OkResponse {
    pub ok: bool,
}

/// A live session as the panel and the dashboard's live view show it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LiveRow {
    #[serde(flatten)]
    pub session: Session,
    /// Always present: a live row has a running process.
    pub status: LiveStatus,
    /// The row hasn't refreshed within `Settings::stale_after_s`.
    pub stale: bool,
    /// See `api::project_key`; null when the session has no project.
    pub project_key: Option<String>,
    pub meta: Option<UserMeta>,
    /// The session that started this one (`Session::parent_id`); null without one, or when the
    /// snapshot doesn't have it (SY-45).
    #[serde(default)]
    pub parent: Option<SessionLink>,
}

/// Another session a row links to (SY-45: the one that started it, or one it started): enough to
/// name it and open its drawer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SessionLink {
    pub id: String,
    pub provider: ProviderId,
    pub title: Option<String>,
    /// For a name when it has no title, as a tile is named.
    pub cwd: Option<String>,
    /// Live status; null when no process is running.
    pub status: Option<LiveStatus>,
    pub archived: bool,
}

/// An open item from a project's topic, for the Needs-you strip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OpenItem {
    #[serde(flatten)]
    pub item: TopicItem,
    pub project_key: String,
}

/// A pinned project or session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Pinned {
    pub kind: MetaKind,
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(flatten)]
    pub meta: UserMeta,
}

/// GET /api/live
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct LiveResponse {
    /// Epoch ms when the answer was made.
    pub now: i64,
    pub sessions: Vec<LiveRow>,
    pub open_items: Vec<OpenItem>,
    pub pinned: Vec<Pinned>,
    /// The config file's problems, while it has any: the last config that checked out stays in
    /// use (the defaults when the app started with them). Absent when it has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub config_error: Option<String>,
    /// The shared project-classes file's problems, while it has any: the last rules that checked
    /// out stay in use. Absent when it has none (or there is no file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub classes_error: Option<String>,
    /// The providers that are on, in registry order: how the UI names, tags and colours their
    /// sessions, and what they can do (plugin design §9).
    #[serde(default)]
    pub providers: Vec<ProviderInfo>,
    /// The worktree folders folded into their repo (`Config::worktree_dirs`), for the UI's folder
    /// names.
    #[serde(default)]
    pub worktree_dirs: Vec<String>,
}

/// A provider as the UI sees it, from its manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ProviderInfo {
    pub id: ProviderId,
    pub name: String,
    /// The agent tag on tiles ("CC").
    pub tag: String,
    /// `#rrggbb`.
    pub color: String,
    pub capabilities: Vec<Capability>,
    /// The app its `native` sessions open in ("Claude"); null without `native_open`.
    pub app_name: Option<String>,
    /// Labels for row fields the UI shows as they are (`host_session_id`: "Desktop ID"), by field.
    pub ext_labels: Vec<(String, String)>,
    /// How its instance tags (`Session::instance_tag`) are worded; null without `instances`.
    pub instance_wording: Option<TagWording>,
    /// How its account tags are worded; null without `accounts`.
    pub account_wording: Option<TagWording>,
}

impl ProviderInfo {
    pub fn of(m: &Manifest) -> ProviderInfo {
        let owned = |l: &[(&str, &str)]| {
            l.iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect()
        };
        ProviderInfo {
            id: m.id,
            name: m.name.to_owned(),
            tag: m.tag.to_owned(),
            color: m.color.to_owned(),
            capabilities: m.capabilities.to_vec(),
            app_name: m
                .app_name
                .filter(|_| m.has(Capability::NativeOpen))
                .map(str::to_owned),
            ext_labels: owned(m.ext_labels),
            instance_wording: m
                .instance_wording
                .filter(|_| m.has(Capability::Instances))
                .map(|w| w()),
            account_wording: m
                .account_wording
                .filter(|_| m.has(Capability::Accounts))
                .map(|w| w()),
        }
    }
}

/// A session in a list (project page, session list, drawer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SessionRow {
    #[serde(flatten)]
    pub session: Session,
    /// Live status; null when no process is running.
    pub status: Option<LiveStatus>,
    /// See `api::project_key`; null when the session has no project.
    pub project_key: Option<String>,
    pub meta: Option<UserMeta>,
}

/// The newest session of a project, for its card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ProjectLatest {
    pub id: String,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub last_prompt: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct Project {
    pub key: String,
    /// The class after the per-project flip.
    pub class: Class,
    /// The per-project flip, if set.
    #[serde(rename = "override")]
    pub class_override: Option<Class>,
    /// Internal tooling (the shared project-classes file's `tooling` list), and so work.
    #[serde(default)]
    pub tooling: bool,
    pub project: Option<String>,
    pub sessions: u32,
    pub first: Option<i64>,
    pub last: Option<i64>,
    /// Session count per account label.
    pub accounts: BTreeMap<String, u32>,
    /// Session count per provider.
    pub providers: BTreeMap<ProviderId, u32>,
    pub prs: Vec<Pr>,
    pub open_prs: u32,
    /// Whether the project's work is finished by its PRs (`classify::pr_finished`, over `prs`):
    /// a work project's once one is open or merged, a tooling or personal project's only once
    /// none is still open. Null when none is open or merged.
    #[serde(default)]
    pub pr_finished: Option<bool>,
    /// Live session count per status.
    pub live: BTreeMap<LiveStatus, u32>,
    pub latest: Option<ProjectLatest>,
    pub meta: Option<UserMeta>,
    pub topic: Option<Topic>,
}

/// GET /api/projects
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ProjectsResponse {
    pub projects: Vec<Project>,
}

/// GET /api/projects/{key}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct ProjectDetail {
    pub project: Project,
    pub sessions: Vec<SessionRow>,
    /// The summary switch and the run in progress or last failed (the summary is
    /// `project.topic`).
    pub summary: SummaryStatus,
}

/// Who wrote a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum TurnRole {
    User,
    Assistant,
}

/// One turn of a session's prose (a prompt or a reply, no tool calls), for the drawer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ProseTurn {
    pub role: TurnRole,
    /// Clipped to `api::PROSE_TURN_CLIP` characters.
    pub text: String,
    /// The text was cut (an ellipsis ends it).
    pub clipped: bool,
    /// Epoch ms, when known.
    pub at: Option<i64>,
}

/// GET /api/sessions/{id}: the session's row, its project's class flip and its newest turns (see
/// `api::session`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SessionDetail {
    pub session: SessionRow,
    /// The per-project class flip of the session's project, if set.
    #[serde(rename = "override")]
    pub class_override: Option<Class>,
    /// The newest turns that fit the bounds, oldest first.
    pub prose: Vec<ProseTurn>,
    /// Older turns left out.
    pub prose_omitted: u32,
    /// Why the turns couldn't be read; null when they were read (or there are none to read).
    pub prose_error: Option<String>,
    /// The session that started this one; null without one, or when the snapshot doesn't have it
    /// (archived sessions it has; SY-45).
    #[serde(default)]
    pub parent: Option<SessionLink>,
    /// The sessions this one started, most recently used first (SY-45).
    #[serde(default)]
    pub children: Vec<SessionLink>,
}

/// GET /api/sessions
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct SessionsResponse {
    /// Matching sessions before paging.
    pub total: u32,
    pub sessions: Vec<SessionRow>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ProjectHit {
    pub key: String,
    pub class: Class,
    /// See `Project::tooling`.
    #[serde(default)]
    pub tooling: bool,
    pub project: Option<String>,
    pub sessions: u32,
    /// Its last used matching session's last use (`Session::last_used`).
    pub last: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SessionHit {
    pub id: String,
    pub provider: ProviderId,
    pub class: Class,
    /// See `Project::tooling`.
    #[serde(default)]
    pub tooling: bool,
    pub project: Option<String>,
    /// See `api::project_key`; null when the session has no project.
    pub project_key: Option<String>,
    pub title: Option<String>,
    /// The session's last use (`Session::last_used`).
    pub last: Option<i64>,
    /// FTS5 snippet around the best match, on one line, each matched token between U+0002 and
    /// U+0003 (`store::SNIPPET_OPEN`, `SNIPPET_CLOSE`).
    pub snippet: String,
}

/// GET /api/search: sessions best match first, and projects whose name matches.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SearchResponse {
    pub projects: Vec<ProjectHit>,
    pub sessions: Vec<SessionHit>,
}

/// GET /api/facets: the values the dashboard's filters offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct Facets {
    pub accounts: Vec<String>,
    pub providers: Vec<ProviderId>,
    pub projects: Vec<(Class, String)>,
    pub tags: Vec<String>,
}

/// POST /api/meta: set some of a project's or session's meta; omitted fields keep their value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct MetaRequest {
    pub kind: MetaKind,
    #[serde(rename = "ref")]
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub pinned: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub done: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub tags: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub note: Option<String>,
    /// Hold (true) or unhold (false) the session (SY-42). Holding is a fresh hold, as of now,
    /// also over an existing one; unholding clears its note too.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub held: Option<bool>,
    /// The hold's note, replacing the old one: trimmed, cut to 200 characters, blank clears it.
    /// Without `held`, it edits a held session's note and keeps the hold's time. Ignored while
    /// not held and when `held` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub hold_note: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct MetaResponse {
    pub ok: bool,
    pub meta: UserMeta,
}

/// POST /api/sessions/{id}/archive: set or clear a Claude desktop record's archive flag (spec §3
/// Archive). Answered with `OkResponse`; refusals carry a `code` (see `api::archive`). Other keys
/// are ignored, as ccsession's `(body or {}).get("archived")` does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct ArchiveRequest {
    pub archived: bool,
}

/// POST /api/override: the per-project class flip. `class` is required (the router rejects a
/// body without it); an explicit `null` clears the flip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct OverrideRequest {
    /// Project key (see `api::project_key`).
    pub key: String,
    pub class: Option<Class>,
}

/// Where a session was opened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OpenVia {
    /// In its Claude desktop instance.
    Desktop,
    /// Resumed in a new terminal window.
    Terminal,
}

/// POST /api/sessions/{id}/open, when it worked. `instance` names the desktop instance the
/// session was routed to (null for a terminal resume, or when claude-open didn't say);
/// `launched` says whether a cold app or a terminal had to be started (null when unknown);
/// `pending`, for a terminal resume, is the token `GET /api/opens/{token}` answers for, which
/// says whether the terminal has run the resume yet (null otherwise). Refusals answer with an
/// error status and an `ApiErrorBody` whose `code` is ccsession's (see `open`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OpenResponse {
    pub ok: bool,
    pub via: OpenVia,
    pub instance: Option<String>,
    pub launched: Option<bool>,
    pub pending: Option<String>,
}

/// How a terminal resume is getting on (`OpenStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum OpenState {
    /// The resume script still waits for its terminal, for less than `RESUME_START_LIMIT`.
    Waiting,
    /// The script is gone: the terminal ran it (it deletes itself first thing).
    Started,
    /// The script still waits after `RESUME_START_LIMIT` (about 2 minutes): the terminal didn't
    /// start, or waits behind a dialog.
    Stalled,
}

/// GET /api/opens/{token}: the state of the terminal resume `OpenResponse::pending` named. 404
/// `not_found` for a token this run didn't hand out, or one forgotten: tokens older than
/// `STALE_SCRIPT` are dropped at the next resume.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct OpenStatus {
    pub state: OpenState,
}

/// Why a project's last summary run failed (`SummaryStatus::failure`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SummaryFailure {
    /// What went wrong, for code (the table in `crate::summaries`).
    pub code: String,
    /// What went wrong, for people.
    pub error: String,
    /// When the run ended, epoch ms.
    pub at: i64,
}

/// A project's summary switch and run (`ProjectDetail::summary`, and the answer of
/// `POST|PUT /api/projects/{key}/summary`). The summary itself is `Project::topic`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct SummaryStatus {
    /// Summaries are on for this project (off until turned on).
    pub enabled: bool,
    /// A run is in progress.
    pub running: bool,
    /// When the run in progress started, epoch ms; null when none runs.
    pub started: Option<i64>,
    /// The last run's failure, until the next run starts; null after a run that worked.
    pub failure: Option<SummaryFailure>,
}

/// PUT /api/projects/{key}/summary: turn summaries on or off for the project.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct SummaryRequest {
    pub enabled: bool,
}

/// A plugin's state (plugin design §10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum PluginState {
    /// Loaded (or loads on first use).
    Ready,
    /// Third-party, never approved: off.
    NeedsApproval,
    /// Its folder or permissions changed since approval: off until approved again.
    Changed,
    /// Turned off in the config.
    Disabled,
    /// First-party, under the rollback (`reader: "rust"`): the Rust reader serves its agent and
    /// the plugin runs beside it, never shown or stored.
    Shadow,
    /// First-party, its agent's reader (P6): its rows are served and stored, with the Rust
    /// reader beside it as its shadow (unless `shadow: false`).
    Reader,
    /// Its id is a first-party plugin's or another folder's: never loaded.
    Conflict,
    /// Its manifest or folder can't be used, or it imports from outside its folder.
    Invalid,
    /// It speaks another protocol version.
    Incompatible,
}

/// One plugin found, for the Plugins tab.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
pub struct PluginInfo {
    pub id: String,
    /// Its manifest's name, else its id.
    pub name: String,
    pub version: Option<String>,
    pub tag: Option<String>,
    pub color: Option<String>,
    /// Bundled with the app (needs no approval).
    pub first_party: bool,
    pub dir: String,
    pub state: PluginState,
    /// Why, for a conflict, an invalid or an incompatible plugin.
    pub message: Option<String>,
    /// Its permission hash now: what an approval approves.
    pub hash: Option<String>,
    /// What approving it grants, one line each.
    pub grants: Vec<String>,
    /// The deep-link schemes it may open.
    pub schemes: Vec<String>,
    /// The store holds an approval for it (current or not), which Revoke drops.
    pub approved: bool,
    /// Times its contexts were restarted since the app started.
    #[ts(type = "number")]
    pub restarts: u64,
    /// What it serves in place of the Rust reader beside it (its agent's
    /// `capabilities_from_plugin` is on and it runs); empty when the Rust reader serves.
    pub serves: Vec<String>,
}

/// GET /api/plugins
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, TS)]
pub struct PluginsResponse {
    pub plugins: Vec<PluginInfo>,
    /// Where third-party plugins go; null without an app data dir.
    pub folder: Option<String>,
    /// Why plugins can't run here (no Deno), if they can't.
    pub runtime_error: Option<String>,
}

/// POST /api/plugins/{id}/approve
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TS)]
#[serde(deny_unknown_fields)]
pub struct PluginApproveRequest {
    /// The permission hash shown (`PluginInfo::hash`).
    pub hash: String,
}
