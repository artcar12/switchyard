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
use std::sync::Arc;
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
];

/// A row as the plugin sent it: its fields, and the resume arguments it attached.
#[derive(Debug, Clone, PartialEq)]
struct PluginRow {
    fields: Map<String, Value>,
    resume: Option<(Vec<String>, Option<String>)>,
}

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
    Ok((id.to_owned(), PluginRow { fields, resume }))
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
    /// The indexed rows, by id.
    rows: HashMap<String, PluginRow>,
    /// Resume arguments of the rows last seen (index and live), by id.
    resume: HashMap<String, (Vec<String>, Option<String>)>,
    /// Live sessions that replaced their indexed row (`overlay: false`).
    replaced: BTreeSet<String>,
    live_ids: Vec<String>,
    uses_procs: bool,
    /// The last index's faults, and the last live call's (cleared each call), each at most
    /// `FAULTS_MAX`.
    faults: Vec<String>,
    live_faults: Vec<String>,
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
}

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

impl PluginProvider {
    /// Every turn of session `id` from the plugin's `prose`, on the serve context: the shadow's
    /// comparison (`shadow_run`), kept off the contexts whose answers it compares.
    pub(crate) fn prose_for_shadow(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        let v = self.call(Ctx::Serve, "prose", json!({"id": id}), PROSE_DEADLINE)?;
        if v["entries"].is_null() {
            return Err(ProviderError::Format(format!(
                "plugin {}: it has no prose",
                self.id
            )));
        }
        Ok(prose_entries(&v))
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
            resume: HashMap::new(),
            replaced: BTreeSet::new(),
            live_ids: Vec::new(),
            faults: Vec::new(),
            live_faults: Vec::new(),
            load_wait: LIVE_DEADLINE,
            changed: None,
            clock: None,
            last_roots: None,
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
    fn session(&self, id: &str, fields: &Map<String, Value>) -> Result<Session, String> {
        let open_via = if self.program.is_some() {
            OpenTarget::Terminal
        } else {
            OpenTarget::None
        };
        let mut base = serde_json::to_value(blank(id, self.id, &self.cfg.cli_account, open_via))
            .map_err(|e| e.to_string())?;
        for (k, v) in fields {
            if !v.is_null() || !matches!(k.as_str(), "kind" | "open_via" | "outcome" | "turns") {
                base[k] = v.clone();
            }
        }
        // `last_prompt_at` (what clears a hold, SY-42) isn't in the row's JSON form: set here.
        let last_prompt_at = base["last_prompt_at"].as_i64();
        let mut s: Session =
            serde_json::from_value(base).map_err(|e| format!("row {id:?}: {e}"))?;
        s.last_prompt_at = last_prompt_at;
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
        if s.project.is_none() {
            s.project = project_of(s.cwd.as_deref(), &self.projects);
        }
        s.project_source = if s.project.is_some() {
            ProjectSource::Cwd
        } else {
            ProjectSource::None
        };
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

impl SessionProvider for PluginProvider {
    fn provider(&self) -> ProviderId {
        self.id
    }

    fn live(
        &mut self,
        platform: &dyn Platform,
        procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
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
        let v = self.call(
            Ctx::Main,
            "live",
            json!({"procs": view, "now": now, "summary_roots": summary_roots}),
            LIVE_DEADLINE,
        )?;
        if let Some(u) = v["live_uses_procs"].as_bool() {
            self.uses_procs = u;
        }
        self.live_faults.clear();
        let mut out = Vec::new();
        let mut replaced = BTreeSet::new();
        let raw = v["sessions"].as_array().cloned().unwrap_or_default();
        for r in raw.iter().take(ROWS_MAX) {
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
            match self.rows.get(&id) {
                Some(indexed) if overlay => fields.clone_from(&indexed.fields),
                Some(indexed) => {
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
                    }
                }
            }
            // An `overlay: false` row's own fields replace the indexed row's, record-only ones
            // included (§6): the plugin may say this process's own state.
            for (k, v) in row.fields {
                fields.insert(k, v);
            }
            if let Some(r) = row.resume {
                self.resume.insert(id.clone(), r);
            }
            match self.session(&id, &fields) {
                Ok(session) if self.summary_run(&session) => {}
                Ok(session) => out.push(LiveSession { session, status }),
                Err(e) => fault(&mut self.live_faults, format!("live: {e}")),
            }
        }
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
            self.resume.clear();
        }
        for id in &removed {
            self.rows.remove(id);
            self.resume.remove(id);
        }
        let mut sessions = Vec::new();
        for (id, row) in rows {
            match self.session(&id, &row.fields) {
                // A summary run's row is no session; one that became one is gone.
                Ok(s) if self.summary_run(&s) => {
                    if self.rows.remove(&id).is_some() && !full {
                        removed.push(id.clone());
                    }
                    self.resume.remove(&id);
                    continue;
                }
                Ok(s) => sessions.push(s),
                Err(e) => {
                    fault(&mut self.faults, e);
                    continue;
                }
            }
            if let Some(r) = &row.resume {
                self.resume.insert(id.clone(), r.clone());
            }
            self.rows.insert(id, row);
        }
        self.cursor = Some(v.get("cursor").cloned().unwrap_or(Value::Null));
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

    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        let program = self.program.clone()?;
        let (args, cwd) = self.resume.get(&s.id)?;
        let mut argv = vec![program];
        argv.extend(args.iter().cloned());
        let mut at = s.clone();
        if let Some(c) = cwd {
            at.cwd = Some(c.clone());
        }
        crate::providers::resume_in_cwd(&at, argv)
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
