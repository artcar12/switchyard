//! A plugin as a `SessionProvider` (plugin design §5, §6): the engine drives it like a Rust
//! provider, and each call goes through the plugin host to the plugin's Worker.
//!
//! - `index` runs in the plugin's `index` context, `live`, `prose` and the rest in `main`, so a
//!   long scan never holds up live.
//! - `live` gets only the processes the manifest's `processes` match (pid, ppid, start, argv,
//!   executable, cwd, and with `open_files` their open files) and each one's ancestors (pid,
//!   ppid, start, executable): argv, cwd and open files of anything else never reach it (§5 Host
//!   services).
//! - A plugin row is JSON in the SDK's `Row` shape; the host fills what the plugin doesn't say
//!   (machine, account, class and project from the cwd) the same way for every plugin. A live row
//!   with `overlay` true (the default) is laid over the indexed row with its id; with `overlay`
//!   false it replaces it, and the record-only fields (archive state, the desktop summary, the
//!   owner) are cleared (§6).
//! - A live row's `if_unindexed` fields are used only when no indexed row has its id: `live`
//!   can't see the index, so that is how it says what the index would otherwise supply.
//! - Summary runs (spec §2) are the host's rule, the same for every plugin: a row whose cwd is
//!   under `Config::summary_dir` (as given or resolved) is dropped, and a process working there
//!   never reaches `live`.
//! - Resume runs the manifest's `cli.program` (or the user's `program_path` for it) with the
//!   arguments the plugin gives: never another program.
//!
//! A failed call is the provider's error, so the engine keeps the last good index rows and keeps
//! live rows through its grace period while the host restarts the plugin with backoff.

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};

use super::host::{CallError, Ctx, Host, PluginEntry};
use crate::constants::{PROMPT_CLIP, TITLE_CLIP};
use crate::model::{
    Config, LiveSession, LiveStatus, OpenTarget, ProjectSource, ProviderId, Session,
};
use crate::platform::{Platform, ProcInfo};
use crate::providers::claude_code::{Projects, project_of, pytext};
use crate::providers::prose_tail::{ProseTail, TailLimits};
use crate::providers::{
    IndexDelta, IndexJob, IndexResult, Owner, ProseEntry, ProseRole, ProseSource, ProviderError,
    ResumeCmd, Scan, SessionProvider,
};

/// Deadlines for each call (§5 Runtime): a call past its deadline is cancelled and the context
/// restarted.
pub const LIVE_DEADLINE: Duration = Duration::from_secs(2);
pub const PROSE_DEADLINE: Duration = Duration::from_secs(5);
pub const INDEX_DEADLINE: Duration = Duration::from_secs(120);

/// The most rows one index or live result may carry.
pub const ROWS_MAX: usize = 100_000;

/// Row keys a plugin may set; anything else is dropped.
const ROW_KEYS: &[&str] = &[
    "title",
    "cwd",
    "project",
    "branch",
    "kind",
    "open_via",
    "archivable",
    "dormant_eligible",
    "instance",
    "account_id",
    "instance_tag",
    "account_tag",
    "summary",
    "needs_user",
    "needs_action_text",
    "first_prompt",
    "last_prompt",
    "last_reply",
    "created",
    "last",
    "last_message",
    "turns",
    "archived",
    "dormant",
    "outcome",
    "error_kind",
    "api_status",
    "resets_at",
    "parent_id",
    "host_session_id",
    "entrypoint",
    "pid",
    "started",
    "status_since",
    "waiting_for",
    "last_prompt_at",
    "prs",
    "project_source",
];

/// Fields only a record holds: an `overlay: false` live row doesn't take them from the indexed
/// row (§6).
const RECORD_ONLY: &[&str] = &[
    "archived",
    "archivable",
    "dormant",
    "dormant_eligible",
    "summary",
    "needs_user",
    "needs_action_text",
    "instance",
    "account_id",
    "instance_tag",
    "account_tag",
    "host_session_id",
    "prs",
];

/// A row as the plugin sent it: its fields, and the resume arguments it attached.
#[derive(Debug, Clone, PartialEq)]
struct PluginRow {
    fields: Map<String, Value>,
    resume: Option<(Vec<String>, Option<String>)>,
    /// `owner`: opaque to the host, handed back to the plugin's `owner` (design §6).
    owner: Option<Value>,
    /// `raw`: the plugin clipped the title, prompts and reply itself, so they are taken as given
    /// (an empty one stays empty, a live title stays whole).
    raw: bool,
    /// `mentions`: repo names the session's tool calls touched, with counts, in first-mention
    /// order, for the host's project rule when the cwd gives no project (`attribute`).
    mentions: Vec<(String, u32)>,
}

/// The most `mentions` one row may carry.
const MENTIONS_MAX: usize = 4096;

fn plugin_row(v: &Value) -> Result<(String, PluginRow), String> {
    let o = v.as_object().ok_or("a row isn't an object")?;
    let id = o
        .get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 512)
        .ok_or("a row has no id")?;
    let fields: Map<String, Value> = o
        .iter()
        .filter(|(k, _)| ROW_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    let resume = o.get("resume").and_then(|r| {
        let args = r["args"]
            .as_array()?
            .iter()
            .map(|a| a.as_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        Some((args, r["cwd"].as_str().map(str::to_owned)))
    });
    let owner = o.get("owner").filter(|v| !v.is_null()).cloned();
    let raw = o.get("raw").and_then(Value::as_bool).unwrap_or(false);
    let mentions = o
        .get("mentions")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .take(MENTIONS_MAX)
        .filter_map(|m| {
            let name = m.get(0)?.as_str()?;
            let n = u32::try_from(m.get(1)?.as_u64()?).unwrap_or(u32::MAX);
            Some((name.to_owned(), n))
        })
        .collect();
    Ok((
        id.to_owned(),
        PluginRow {
            fields,
            resume,
            owner,
            raw,
            mentions,
        },
    ))
}

/// The process view `live` gets (§5 Host services): each process a manifest entry matches, with
/// its argv, executable, cwd and (with `open_files`) open files, and its ancestors with pid,
/// ppid, start and executable only.
/// A process whose cwd is under one of `skip` (the summary-run dir) is left out.
pub fn process_view(
    entry: &PluginEntry,
    platform: &dyn Platform,
    procs: &[ProcInfo],
    skip: &[PathBuf],
) -> Vec<Value> {
    let m = &entry.manifest;
    let by_pid: HashMap<u32, &ProcInfo> = procs.iter().map(|p| (p.pid, p)).collect();
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    let skipped = |p: &ProcInfo| {
        p.cwd
            .as_ref()
            .is_some_and(|c| crate::providers::under(&c.path, skip))
    };
    for p in procs.iter().filter(|p| matches(m, p) && !skipped(p)) {
        seen.insert(p.pid);
        let mut v = json!({
            "pid": p.pid,
            "ppid": p.ppid,
            "start": super::services::start_json(p.start),
            "exe": p.exe.as_ref().map(|e| e.path.display().to_string()),
            "matched": true,
            "argv": p.args,
            "cwd": p.cwd.as_ref().map(|c| c.path.display().to_string()),
        });
        if m.open_files {
            v["open_files"] = json!(
                platform
                    .open_files(p.pid)
                    .unwrap_or_default()
                    .iter()
                    .map(|f| f.display().to_string())
                    .collect::<Vec<_>>()
            );
        }
        out.push(v);
    }
    // Ancestors of the matched ones, nearest first, each once.
    let matched: Vec<u32> = seen.iter().copied().collect();
    for pid in matched {
        let mut cur = by_pid.get(&pid).map(|p| p.ppid);
        let mut n = 0;
        while let Some(a) = cur.filter(|&a| a != 0 && n < super::services::ANCESTORS_MAX) {
            n += 1;
            if !seen.insert(a) {
                break;
            }
            let (ppid, start) = match by_pid.get(&a) {
                Some(p) => (Some(p.ppid), p.start),
                None => (platform.parent_pid(a), platform.start_time(a)),
            };
            out.push(json!({
                "pid": a,
                "ppid": ppid.unwrap_or(0),
                "start": super::services::start_json(start),
                "exe": platform.exe(a).map(|e| e.path.display().to_string()),
                "matched": false,
            }));
            cur = ppid.filter(|&p| p != a);
        }
    }
    out
}

/// Whether a manifest `processes` entry matches `p`: its name is argv[0]'s or the executable's
/// file name (the table reads argv for these names and the host's `node` and `bun`, so a
/// retitled script is matched by its new argv[0]), and its `argv` pattern, if any, matches the
/// whole argv joined by spaces.
pub fn matches(m: &super::manifest::PluginManifest, p: &ProcInfo) -> bool {
    let argv0 = p.args.first().map(|a| a.rsplit('/').next().unwrap_or(a));
    let exe = p.exe.as_ref().and_then(|e| e.path.file_name());
    m.processes.iter().any(|e| {
        let named = argv0 == Some(e.name.as_str()) || exe.is_some_and(|n| n == e.name.as_str());
        named
            && e.argv
                .as_deref()
                .is_none_or(|pat| super::roots::glob_match(pat, &p.args.join(" ")))
    })
}

/// The scan state an index job takes with it and hands back.
struct JobState {
    /// The cursor the provider held before the job, put back if the job fails.
    kept: Option<Value>,
    /// A full scan, or the provider's first: its result holds every session.
    first: bool,
}

struct JobOut {
    state: JobState,
    reply: Result<Value, CallError>,
}

pub struct PluginProvider {
    id: ProviderId,
    host: Arc<Host>,
    entry: Arc<PluginEntry>,
    /// argv[0] for resume: the user's `program_path`, else `cli.program`.
    program: Option<String>,
    projects: Projects,
    cfg: Config,
    /// `Config::summary_dir`, as given and resolved: rows and processes there are summary runs.
    summary_roots: Vec<PathBuf>,
    cursor: Option<Value>,
    /// The indexed rows, by id, each with the resume arguments the plugin gave it.
    rows: HashMap<String, PluginRow>,
    /// Resume arguments of the last live call's sessions, by id: a live session's own, over its
    /// indexed row's while it is live. Replaced at each live call, so they never outlive the
    /// session's process or stand in for an indexed row that has none (SY-44.9: a Claude row
    /// indexed as CLI, then as a desktop session once its record appears, kept a CLI resume).
    live_resume: HashMap<String, (Vec<String>, Option<String>)>,
    /// Live sessions that replaced their indexed row (`overlay: false`).
    replaced: BTreeSet<String>,
    live_ids: Vec<String>,
    uses_procs: bool,
    /// The last index's faults, and the last live call's (cleared each call), each at most
    /// `FAULTS_MAX`.
    faults: Vec<String>,
    live_faults: Vec<String>,
    /// An index pass has been applied: the engine's rows of this agent are the plugin's.
    read: bool,
    /// How long `live` waits for its context to load (on a thread of its own) before it
    /// reports "still loading": the engine's live tick never waits out a slow load.
    pub load_wait: Duration,
    /// The roots changes were seen under since the last index (`index_changed`), for the next
    /// index call; `None` when not known.
    changed: Option<Vec<PathBuf>>,
    /// The clock `live` is given (epoch ms), fixed by `plugin test` and parity tests; `None`:
    /// the real one.
    pub clock: Option<i64>,
    /// The effective read roots at the last index call: `roots.changed` goes to the loaded
    /// contexts when they differ (a context loading later starts from the roots as they are).
    last_roots: Option<Vec<PathBuf>>,
    /// What the last index result shared with `live` (`IndexResult.shared`), with its version:
    /// `live` runs in its own context and can't see the index, so the index hands it what it
    /// needs (Claude: the desktop records and the facts its overlay reads). Sent to the main
    /// context with a `live` call only when that context doesn't hold this version yet.
    shared: Option<(u64, Value)>,
    /// The version the main context said it holds, after the last `live` call.
    shared_held: Option<u64>,
    /// The owner values of the last live rows, by id (an `overlay: false` row's own).
    live_owners: HashMap<String, Value>,
    /// The last few `owner` calls that asked only for sessions without a pid, with their
    /// answers, latest last: the engine asks again for every indexed session whenever any
    /// process starts or ends, while those answers depend only on what is asked (the owner
    /// values and the process view, which holds only the matched processes and their
    /// ancestors), so the same question isn't sent again (SY-44.12). A call with a pid isn't
    /// kept: it reads that pid's chain. Each is kept with the plugin's permission hash, so
    /// changed plugin code (reloaded in place) is asked again.
    owner_memo: Mutex<Vec<(String, Value, Vec<Value>)>>,
}

/// How many `owner` questions `PluginProvider::owner_memo` keeps.
const OWNER_MEMO_MAX: usize = 4;

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The provider for plugin `id` (`registry::Build::Plugin`). A plugin the host doesn't serve
/// builds a provider whose calls fail, so its rows stay hidden but kept.
pub fn build(id: ProviderId, cfg: &Config) -> Box<dyn SessionProvider> {
    match super::active::serving(id) {
        Some((host, entry)) => Box::new(PluginProvider::new(id, host, entry, cfg)),
        None => Box::new(Missing(id)),
    }
}

/// Every turn of session `id` from plugin `plugin`'s `prose`, on the serve context: a shadow's
/// comparison, kept off the contexts whose answers it compares.
pub(crate) fn shadow_prose(
    host: &Arc<Host>,
    plugin: ProviderId,
    id: &str,
) -> Result<Vec<ProseEntry>, ProviderError> {
    let v = host
        .call_shared(
            plugin.as_str(),
            Ctx::Serve,
            "prose",
            json!({"id": id}),
            PROSE_DEADLINE,
        )
        .map_err(|e| ProviderError::Format(format!("plugin {plugin}: {e}")))?;
    if v["entries"].is_null() {
        return Err(ProviderError::Format(format!(
            "plugin {plugin}: it has no prose"
        )));
    }
    Ok(prose_entries(&v))
}

impl PluginProvider {
    /// Every turn of session `id` from the plugin's `prose`, on the serve context: the shadow's
    /// comparison (`shadow_run`), kept off the contexts whose answers it compares.
    pub(crate) fn prose_for_shadow(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        shadow_prose(&self.host, self.id, id)
    }

    pub fn new(id: ProviderId, host: Arc<Host>, entry: Arc<PluginEntry>, cfg: &Config) -> Self {
        // Settings come from the config the provider is built with (a settings change builds it
        // again): the host reloads the plugin only when they differ.
        let settings = cfg
            .plugin(id)
            .map(|p| p.settings.clone())
            .unwrap_or_default();
        host.update_settings(id.as_str(), settings);
        let entry = host.entry(id.as_str()).unwrap_or(entry);
        let program = entry
            .manifest
            .cli_program
            .as_deref()
            .map(|p| crate::providers::program(cfg, id, p));
        PluginProvider {
            id,
            uses_procs: !entry.manifest.processes.is_empty(),
            host,
            entry,
            program,
            projects: Projects::new(cfg),
            summary_roots: summary_roots(&cfg.summary_dir),
            cfg: cfg.clone(),
            cursor: None,
            rows: HashMap::new(),
            live_resume: HashMap::new(),
            replaced: BTreeSet::new(),
            live_ids: Vec::new(),
            faults: Vec::new(),
            live_faults: Vec::new(),
            read: false,
            load_wait: LIVE_DEADLINE,
            changed: None,
            clock: None,
            last_roots: None,
            shared: None,
            shared_held: None,
            live_owners: HashMap::new(),
            owner_memo: Mutex::new(Vec::new()),
        }
    }

    fn call(
        &self,
        ctx: Ctx,
        method: &str,
        params: Value,
        d: Duration,
    ) -> Result<Value, ProviderError> {
        self.host
            .call(self.id.as_str(), ctx, method, params, d)
            .map_err(|e| ProviderError::Format(format!("plugin {}: {e}", self.id)))
    }

    /// A `Session` from a plugin row's fields: the plugin's values over the host's defaults.
    /// `raw`: the title, prompts and reply are taken as the plugin gave them (`PluginRow::raw`).
    fn session(&self, id: &str, fields: &Map<String, Value>, raw: bool) -> Result<Session, String> {
        let open_via = if self.program.is_some() {
            OpenTarget::Terminal
        } else {
            OpenTarget::None
        };
        let mut base = serde_json::to_value(blank(id, self.id, &self.cfg.cli_account, open_via))
            .map_err(|e| e.to_string())?;
        for (k, v) in fields {
            if !v.is_null()
                || !matches!(
                    k.as_str(),
                    "kind" | "open_via" | "outcome" | "turns" | "prs" | "project_source"
                )
            {
                base[k] = v.clone();
            }
        }
        // `last_prompt_at` (what clears a hold, SY-42) isn't in the row's JSON form: set here.
        let last_prompt_at = base["last_prompt_at"].as_i64();
        let mut s: Session =
            serde_json::from_value(base).map_err(|e| format!("row {id:?}: {e}"))?;
        s.last_prompt_at = last_prompt_at;
        if !raw {
            s.title = s
                .title
                .as_deref()
                .map(|t| pytext::clip(Some(t), TITLE_CLIP))
                .filter(|t| !t.is_empty());
            for p in [&mut s.first_prompt, &mut s.last_prompt, &mut s.last_reply] {
                *p = p
                    .as_deref()
                    .map(|t| pytext::clip(Some(t), PROMPT_CLIP))
                    .filter(|t| !t.is_empty());
            }
        }
        // A session of a desktop instance belongs to that instance's account (the user's
        // `instance_accounts`, else the instance's own name), as the Claude reader has it.
        if let Some(i) = fields.get("instance").and_then(Value::as_str) {
            s.account = self
                .cfg
                .instance_accounts
                .get(i)
                .cloned()
                .unwrap_or_else(|| i.to_owned());
        }
        // A plugin that names the project (null included) keeps it; else the cwd's.
        if !fields.contains_key("project") {
            s.project = project_of(s.cwd.as_deref(), &self.projects);
        }
        if !fields.get("project_source").is_some_and(|v| !v.is_null()) {
            s.project_source = if s.project.is_some() {
                ProjectSource::Cwd
            } else {
                ProjectSource::None
            };
        }
        // The engine's `Rules` and `registry::finish` do the rest, as for every provider.
        s.class = crate::classify::base_class(&self.cfg, s.project.as_deref(), &s.account);
        Ok(s)
    }

    /// Whether a session is a summary run's: its cwd is under the summary-run dir.
    fn summary_run(&self, s: &Session) -> bool {
        s.cwd
            .as_deref()
            .is_some_and(|c| crate::providers::under(std::path::Path::new(c), &self.summary_roots))
    }

    /// `{root, worktree_dirs}`: where projects are, for a plugin that works out a project itself
    /// (the SDK's `projectOf`, the host's rule).
    fn projects_json(&self) -> Value {
        json!({"root": self.projects.root, "worktree_dirs": self.projects.worktree_dirs})
    }

    fn shared_version(&self) -> Option<u64> {
        self.shared.as_ref().map(|(n, _)| *n)
    }

    /// The version a `live` reply says its context holds.
    fn held(&self, reply: &Value) -> Option<u64> {
        reply["shared_version"].as_u64()
    }

    /// Put what the index shared into `params` (always its version; the value itself when the
    /// main context may not hold it, or `force`). Whether the value went.
    fn share(&self, params: &mut Value, force: bool) -> bool {
        let Some((version, value)) = &self.shared else {
            return false;
        };
        params["shared_version"] = json!(version);
        if force || self.shared_held != Some(*version) {
            params["shared"] = value.clone();
            return true;
        }
        false
    }

    /// The project rule's second half (the Claude reader's `attribute_project`), for a row whose
    /// plugin found no project from its cwd but sent `mentions`: the repo its tool calls touched
    /// most (the first mentioned on a tie) whose folder exists under the projects root, with at
    /// least `MIN_PATH_MENTIONS`; else none. The result goes into the row's fields, so a live row
    /// laid over it keeps it.
    fn attribute(&self, row: &mut PluginRow) {
        if row.mentions.is_empty() || row.fields.get("project").is_some_and(|p| !p.is_null()) {
            return;
        }
        let root = std::path::Path::new(&self.projects.root);
        let mut best: Option<&(String, u32)> = None;
        for m in &row.mentions {
            if root.join(&m.0).is_dir() && best.is_none_or(|b| m.1 > b.1) {
                best = Some(m);
            }
        }
        let (project, source) = match best {
            Some((p, n)) if *n >= crate::constants::MIN_PATH_MENTIONS => {
                (json!(p), ProjectSource::Mentions)
            }
            _ => (Value::Null, ProjectSource::None),
        };
        row.fields.insert("project".into(), project);
        row.fields.insert("project_source".into(), json!(source));
    }

    fn rows_of(&mut self, v: &Value, key: &str) -> Vec<(String, PluginRow)> {
        let mut out = Vec::new();
        for r in v[key].as_array().into_iter().flatten().take(ROWS_MAX) {
            match plugin_row(r) {
                Ok(row) => out.push(row),
                Err(e) => fault(&mut self.faults, format!("{}: {e}", self.id)),
            }
        }
        out
    }
}

impl PluginProvider {
    /// The resume command of indexed row `s` alone, as the plugin gave it with the row: what the
    /// shadow compares with the Rust reader's `resume_cmd` of its own indexed row, so a live
    /// session's arguments (`resume_cmd` prefers them) never stand in for its row's.
    pub fn index_resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        self.resume_with(s, self.rows.get(&s.id)?.resume.as_ref())
    }

    fn resume_with(
        &self,
        s: &Session,
        args: Option<&(Vec<String>, Option<String>)>,
    ) -> Option<ResumeCmd> {
        let program = self.program.clone()?;
        let (args, cwd) = args?;
        let mut argv = vec![program];
        argv.extend(args.iter().cloned());
        let mut at = s.clone();
        if let Some(c) = cwd {
            at.cwd = Some(c.clone());
        }
        crate::providers::resume_in_cwd(&at, argv)
    }
}

impl SessionProvider for PluginProvider {
    fn provider(&self) -> ProviderId {
        self.id
    }

    fn reads_through_plugin(&self) -> bool {
        true
    }

    /// The engine's rows of this agent are this plugin's once it has applied a pass (none
    /// found included).
    fn plugin_read(&self) -> bool {
        self.read
    }

    fn live(
        &mut self,
        platform: &dyn Platform,
        procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        // A failed call leaves no live session's resume standing in for its row's.
        self.live_resume.clear();
        self.host
            .load_for(self.id.as_str(), Ctx::Main, self.load_wait)
            .map_err(|e| ProviderError::Format(format!("plugin {}: {e}", self.id)))?;
        let view = process_view(&self.entry, platform, procs, &self.summary_roots);
        let summary_roots: Vec<String> = self
            .summary_roots
            .iter()
            .map(|r| r.display().to_string())
            .collect();
        let now = self.clock.unwrap_or_else(now_ms);
        let mut params = json!({
            "procs": view,
            "now": now,
            "summary_roots": summary_roots,
            "projects": self.projects_json(),
        });
        let sent = self.share(&mut params, false);
        let mut v = self.call(Ctx::Main, "live", params.clone(), LIVE_DEADLINE)?;
        // A context that doesn't hold what it was last sent (it was loaded again since): the
        // same call again, with it.
        if !sent && self.shared.is_some() && self.held(&v) != self.shared_version() {
            self.share(&mut params, true);
            v = self.call(Ctx::Main, "live", params, LIVE_DEADLINE)?;
        }
        self.shared_held = self.held(&v);
        if let Some(u) = v["live_uses_procs"].as_bool() {
            self.uses_procs = u;
        }
        self.live_faults.clear();
        let mut out = Vec::new();
        let mut replaced = BTreeSet::new();
        let mut owners = HashMap::new();
        let mut live_resume = HashMap::new();
        let rows = v["sessions"].as_array().cloned().unwrap_or_default();
        for r in rows.iter().take(ROWS_MAX) {
            // A bad row is a fault and skipped; the rest still count.
            let (id, row) = match plugin_row(r) {
                Ok(x) => x,
                Err(e) => {
                    fault(&mut self.live_faults, format!("live: {e}"));
                    continue;
                }
            };
            let Ok(status) = serde_json::from_value::<LiveStatus>(r["status"].clone()) else {
                fault(
                    &mut self.live_faults,
                    format!("live: row {id:?} has no valid status"),
                );
                continue;
            };
            let overlay = r["overlay"].as_bool().unwrap_or(true);
            let mut fields = Map::new();
            let mut raw = row.raw;
            let mut owner = row.owner.clone();
            match self.rows.get(&id) {
                Some(indexed) if overlay => {
                    fields.clone_from(&indexed.fields);
                    raw |= indexed.raw;
                    owner = owner.or_else(|| indexed.owner.clone());
                }
                Some(indexed) => {
                    raw |= indexed.raw;
                    replaced.insert(id.clone());
                    for (k, v) in &indexed.fields {
                        if !RECORD_ONLY.contains(&k.as_str()) {
                            fields.insert(k.clone(), v.clone());
                        }
                    }
                    for k in RECORD_ONLY {
                        fields.remove(*k);
                    }
                }
                None => {
                    if let Some(u) = r["if_unindexed"].as_object() {
                        for (k, v) in u.iter().filter(|(k, _)| ROW_KEYS.contains(&k.as_str())) {
                            fields.insert(k.clone(), v.clone());
                        }
                        if owner.is_none() {
                            owner = u.get("owner").filter(|v| !v.is_null()).cloned();
                        }
                    }
                }
            }
            // An `overlay: false` row's own fields replace the indexed row's, record-only ones
            // included (§6): the plugin may say this process's own state.
            for (k, v) in row.fields {
                fields.insert(k, v);
            }
            match self.session(&id, &fields, raw) {
                Ok(session) if self.summary_run(&session) => {}
                Ok(session) => {
                    if let Some(o) = owner {
                        owners.insert(id.clone(), o);
                    }
                    if let Some(r) = row.resume {
                        live_resume.insert(id.clone(), r);
                    }
                    out.push(LiveSession { session, status });
                }
                Err(e) => fault(&mut self.live_faults, format!("live: {e}")),
            }
        }
        self.live_owners = owners;
        self.live_resume = live_resume;
        self.replaced = replaced;
        self.live_ids = out.iter().map(|l| l.session.id.clone()).collect();
        Ok(out)
    }

    fn live_needs_procs(&self) -> bool {
        self.uses_procs
    }

    /// The plugin's read roots as they resolve now (globs expanded), ones not there yet
    /// included; the engine watches a file root through its folder.
    fn watch_roots(&self) -> Option<Vec<PathBuf>> {
        Some(super::services::read_roots(&self.entry).candidates())
    }

    fn index_changed(&mut self, changed: Option<Vec<PathBuf>>) {
        self.changed = changed;
    }

    fn index_job(&mut self, scan: Scan) -> IndexJob {
        // The host's change notifications for the read roots (plugin design §5): the roots' own
        // set, when a glob match came or went, and with each index call, what changed.
        let roots = super::services::read_roots(&self.entry).granted();
        if self.last_roots.as_ref().is_some_and(|r| *r != roots) {
            let list: Vec<String> = roots.iter().map(|r| r.display().to_string()).collect();
            for ctx in Ctx::ALL {
                self.host.notify(
                    self.id.as_str(),
                    ctx,
                    "roots.changed",
                    json!({"roots": list}),
                );
            }
        }
        self.last_roots = Some(roots);
        let changed: Value = match self.changed.take() {
            Some(c) => json!(
                c.iter()
                    .map(|r| r.display().to_string())
                    .collect::<Vec<_>>()
            ),
            None => Value::Null,
        };
        let kept = self.cursor.take();
        let first = kept.is_none() || scan == Scan::Full;
        let cursor = match scan {
            Scan::Full => Value::Null,
            _ => kept.clone().unwrap_or(Value::Null),
        };
        let scan = match scan {
            Scan::Changed => "changed",
            Scan::Full => "full",
            Scan::Live => "live",
        };
        let (host, id) = (Arc::clone(&self.host), self.id);
        let projects = self.projects_json();
        let live_ids = self.live_ids.clone();
        let summary_roots: Vec<String> = self
            .summary_roots
            .iter()
            .map(|r| r.display().to_string())
            .collect();
        Box::new(move || {
            let reply = host.call(
                id.as_str(),
                Ctx::Index,
                "index",
                json!({
                    "scan": scan,
                    "cursor": cursor,
                    "live_ids": live_ids,
                    "summary_roots": summary_roots,
                    "changed": changed,
                    "projects": projects,
                }),
                INDEX_DEADLINE,
            );
            Box::new(JobOut {
                state: JobState { kept, first },
                reply,
            }) as IndexResult
        })
    }

    fn apply_index(&mut self, result: IndexResult) -> Result<IndexDelta, ProviderError> {
        let out = result
            .downcast::<JobOut>()
            .map_err(|_| ProviderError::Format("index result from another provider".into()))?;
        let v = match out.reply {
            Ok(v) => v,
            Err(e) => {
                self.cursor = out.state.kept;
                return Err(ProviderError::Format(format!("plugin {}: {e}", self.id)));
            }
        };
        let full = v["full"].as_bool().unwrap_or(false) || out.state.first;
        self.read = true;
        self.faults = v["faults"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .take(FAULTS_MAX)
            .map(|f| pytext::clip(Some(f), 300))
            .collect();
        let rows = self.rows_of(&v, "upserts");
        let mut removed: Vec<String> = if full {
            Vec::new()
        } else {
            v["removals"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        };
        if full {
            self.rows.clear();
        }
        for id in &removed {
            self.rows.remove(id);
        }
        let mut sessions = Vec::new();
        for (id, mut row) in rows {
            self.attribute(&mut row);
            match self.session(&id, &row.fields, row.raw) {
                // A summary run's row is no session; one that became one is gone.
                Ok(s) if self.summary_run(&s) => {
                    if self.rows.remove(&id).is_some() && !full {
                        removed.push(id.clone());
                    }
                    continue;
                }
                Ok(s) => sessions.push(s),
                Err(e) => {
                    fault(&mut self.faults, e);
                    continue;
                }
            }
            // The row's resume arguments come with it, so a row now without any has none.
            self.rows.insert(id, row);
        }
        self.cursor = Some(v.get("cursor").cloned().unwrap_or(Value::Null));
        let shared = v.get("shared").filter(|s| !s.is_null());
        if let Some(shared) = shared {
            let version = self.shared_version().map_or(1, |n| n + 1);
            self.shared = Some((version, shared.clone()));
        }
        self.host.indexed(self.id.as_str(), shared);
        Ok(IndexDelta {
            full,
            sessions,
            removed,
        })
    }

    fn index_faults(&self) -> Vec<String> {
        self.faults
            .iter()
            .chain(&self.live_faults)
            .cloned()
            .collect()
    }

    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        let v = self.call(Ctx::Main, "prose", json!({"id": id}), PROSE_DEADLINE)?;
        Ok(prose_entries(&v))
    }

    fn prose_source(&self, of: &Session) -> Option<ProseSource> {
        Some(ProseSource {
            provider: self.id,
            path: PathBuf::new(),
            id: of.id.clone(),
            search: false,
        })
    }

    fn owner(&self, of: &Session, procs: &[ProcInfo]) -> Option<Owner> {
        self.owners(&[of], procs).pop().flatten()
    }

    /// The plugin's `owner` for each session whose row carries an owner value (a live session's
    /// own, else its indexed row's), against one process view; `None` for the rest, and for
    /// every session when the call fails.
    fn owners(&self, of: &[&Session], procs: &[ProcInfo]) -> Vec<Option<Owner>> {
        let values: Vec<Option<&Value>> = of
            .iter()
            .map(|s| {
                // A live session's owner is the one its live row settled on (the indexed row's,
                // unless the live row replaced it): none stays none.
                if s.pid.is_some() && self.live_ids.contains(&s.id) {
                    return self.live_owners.get(&s.id);
                }
                self.rows.get(&s.id)?.owner.as_ref()
            })
            .collect();
        let asked: Vec<Value> = of
            .iter()
            .zip(&values)
            .filter_map(|(s, v)| Some(json!({"owner": (*v)?, "pid": s.pid})))
            .collect();
        if asked.is_empty() {
            return vec![None; of.len()];
        }
        let view = process_view(
            &self.entry,
            self.host.platform(),
            procs,
            &self.summary_roots,
        );
        let home = std::env::var("HOME").ok();
        let keep = asked.iter().all(|a| a["pid"].is_null());
        let params = json!({"sessions": asked, "procs": view, "home": home});
        let code = self
            .host
            .entry(self.id.as_str())
            .map_or_else(String::new, |e| e.hash.clone());
        let memo = || {
            self.owner_memo
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        let had = if keep {
            let mut m = memo();
            m.retain(|(h, _, _)| *h == code);
            let at = m.iter().position(|(_, q, _)| *q == params);
            at.map(|i| {
                let e = m.remove(i);
                let a = e.2.clone();
                m.push(e);
                a
            })
        } else {
            None
        };
        let answers = match had {
            Some(a) => a,
            None => {
                let reply = self.call(Ctx::Main, "owner", params.clone(), LIVE_DEADLINE);
                let answers = reply.ok().and_then(|v| v["owners"].as_array().cloned());
                if let Some(a) = answers.as_ref().filter(|_| keep) {
                    let mut m = memo();
                    if m.len() >= OWNER_MEMO_MAX {
                        m.remove(0);
                    }
                    m.push((code, params, a.clone()));
                }
                answers.unwrap_or_default()
            }
        };
        let mut answers = answers.into_iter();
        values
            .iter()
            .map(|v| {
                v.as_ref()?;
                let a = answers.next()?;
                Some(Owner {
                    pid: a["pid"].as_u64().and_then(|p| u32::try_from(p).ok()),
                    data_dir: Some(PathBuf::from(a["data_dir"].as_str()?)),
                })
            })
            .collect()
    }

    /// The live session's resume arguments while it is live, else its indexed row's.
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        let args = self
            .live_resume
            .get(&s.id)
            .or_else(|| self.rows.get(&s.id)?.resume.as_ref());
        self.resume_with(s, args)
    }

    fn live_keeps_record(&self, live: &Session) -> bool {
        !self.replaced.contains(&live.id)
    }
}

/// The summary-run dir as given and resolved.
fn summary_roots(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut roots = vec![dir.to_path_buf()];
    let real = crate::providers::realish(dir);
    if real != dir {
        roots.push(real);
    }
    roots
}

/// The most faults kept from one index or one live call.
const FAULTS_MAX: usize = 100;

fn fault(list: &mut Vec<String>, f: String) {
    if list.len() < FAULTS_MAX {
        list.push(f);
    }
}

/// A row with nothing but its identity and the host's defaults.
fn blank(id: &str, provider: ProviderId, account: &str, open_via: OpenTarget) -> Session {
    use crate::model::{Class, Outcome, SessionKind};
    Session {
        id: id.to_owned(),
        provider,
        machine: String::new(),
        account: account.to_owned(),
        instance: None,
        account_id: None,
        kind: SessionKind::Cli,
        open_via,
        archivable: false,
        dormant_eligible: false,
        instance_tag: None,
        account_tag: None,
        class: Class::Personal,
        tooling: false,
        project: None,
        project_source: ProjectSource::None,
        cwd: None,
        branch: None,
        title: None,
        summary: None,
        needs_user: None,
        needs_action_text: None,
        first_prompt: None,
        last_prompt: None,
        last_reply: None,
        created: None,
        last: None,
        last_message: None,
        last_prompt_at: None,
        turns: 0,
        archived: false,
        dormant: false,
        outcome: Outcome::Ok,
        error_kind: None,
        api_status: None,
        resets_at: None,
        prs: Vec::new(),
        pr_finished: None,
        parent_id: None,
        host_session_id: None,
        entrypoint: None,
        pid: None,
        started: None,
        status_since: None,
        waiting_for: None,
    }
}

pub(super) fn prose_entries(v: &Value) -> Vec<ProseEntry> {
    v["entries"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let role = match e["role"].as_str()? {
                "user" => ProseRole::User,
                "assistant" => ProseRole::Assistant,
                _ => return None,
            };
            Some(ProseEntry {
                role,
                text: e["text"].as_str()?.to_owned(),
                at: e["at"].as_i64(),
            })
        })
        .collect()
}

/// `ProseSource::read_tail` for a plugin's session: its `prose`, within `limits`.
pub fn prose_tail(src: &ProseSource, limits: TailLimits) -> Result<ProseTail, ProviderError> {
    let Some((host, _)) = super::active::serving(src.provider) else {
        return Ok(ProseTail::default());
    };
    let v = host
        .call(
            src.provider.as_str(),
            Ctx::Main,
            "prose",
            json!({"id": src.id}),
            PROSE_DEADLINE,
        )
        .map_err(|e| ProviderError::Format(format!("plugin {}: {e}", src.provider)))?;
    Ok(ProseTail::of(prose_entries(&v), limits))
}

/// A plugin in the registry that the host doesn't serve (it went between a rebuild's start and
/// end): every call fails, so its rows are kept but not refreshed.
struct Missing(ProviderId);

impl SessionProvider for Missing {
    fn provider(&self) -> ProviderId {
        self.0
    }
    fn reads_through_plugin(&self) -> bool {
        true
    }
    fn live(
        &mut self,
        _: &dyn Platform,
        _: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        Err(ProviderError::Format(format!(
            "plugin {} isn't loaded",
            self.0
        )))
    }
    fn index_job(&mut self, _: Scan) -> IndexJob {
        let id = self.0;
        Box::new(move || Box::new(id) as IndexResult)
    }
    fn apply_index(&mut self, _: IndexResult) -> Result<IndexDelta, ProviderError> {
        Err(ProviderError::Format(format!(
            "plugin {} isn't loaded",
            self.0
        )))
    }
    fn prose(&self, _: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        Ok(Vec::new())
    }
    fn owner(&self, _: &Session, _: &[ProcInfo]) -> Option<Owner> {
        None
    }
}

#[cfg(test)]
#[path = "provider_tests.rs"]
mod tests;
