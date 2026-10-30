//! agy, the Antigravity CLI (phase 0 R1, `spikes/r1-formats/agy.md`).
//!
//! Store `Config::agy_dir` (`~/.gemini/antigravity-cli/`):
//! - `conversation_summaries.db`: one row per conversation (title, workspace, run status,
//!   `not_fully_idle`, times). The index and the live status read it.
//! - `conversations/<uuid>.db`: the `steps` table with each step's status. Live status only.
//! - `presence/<uuid>.lock`: held open (and flock'ed) by the agy process that opened the
//!   conversation first. Its existence means nothing; being open in an agy process means live.
//! - `brain/<uuid>/.system_generated/logs/transcript.jsonl`: one line per settled step. Prompts,
//!   replies and turn counts for the index, and `prose`.
//!
//! Both SQLite stores are read through a private copy (`copy`), and only when the pair
//! (`X.db`, `X.db-wal`) changed since the last read. agy's files are only stat'ed and read.
//!
//! Live (R1 §4): agy processes in the engine's table (argv[0] `agy`, not a non-session
//! subcommand, cwd not under the summary-run dir), then per process its open files: an open
//! `presence/<uuid>.lock` names the conversation. A second instance on the same conversation never
//! takes the lock, so a process with `--conversation=<uuid>` counts too (the lock holder first).
//! The status comes from the steps and the summary row (`status`), with the stale guard against
//! the owning process's start.
//!
//! Decisions where R1 was silent:
//! - The index reads every summaries row each time the DB changed (it is tens of KB) and diffs
//!   them, instead of R1's `last_modified_time` text cursor; deletions then show as removals.
//! - `created` is the transcript's first `created_at` (the summary has no creation time); `last`
//!   is `last_modified_time`, else `last_user_input_time`.
//! - `status_since` is when this provider first saw the current status.
//! - A live conversation whose steps DB can't be read (and never was) is `unknown`.
//! - Sessions and processes whose cwd is under `Config::summary_dir` (after `realpath`) are
//!   summary runs and never sessions.

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use super::claude_code::{Projects, clip, project_of};
use super::{
    IndexDelta, IndexJob, IndexResult, LiveSince, Owner, ProseEntry, ProseRole, ProseSource,
    ProviderError, ResumeCmd, Scan, SessionProvider, program, resume_in_cwd,
};
use crate::classify::base_class;
use crate::constants::{PROMPT_CLIP, TITLE_CLIP};
use crate::model::{
    Config, LiveSession, LiveStatus, OpenTarget, Outcome, ProjectSource, ProviderId, Session,
    SessionKind,
};
use crate::platform::{Platform, ProcInfo, ProcStart};

mod copy;
mod status;
mod store;

use copy::{CopyError, CopyFs, PairSig, RealFs, pair_sig, read_copy};
use store::{Step, SummaryRow, TranscriptScan, read_steps, read_summaries, valid_id};

use crate::providers::registry::{Capability, Manifest, ReplyFormat, SettingDef, SettingKind};

/// This provider's id.
pub const ID: ProviderId = ProviderId::from_static("agy");

/// agy's manifest (`registry`).
pub const MANIFEST: Manifest = Manifest {
    id: ID,
    name: "agy",
    tag: "AGY",
    color: "#34a853",
    capabilities: &[Capability::Resume, Capability::Summaries],
    cli_program: "agy",
    app_name: None,
    summary_template: crate::summaries::template::AGY_DEFAULT,
    summary_reply: ReplyFormat::Text,
    worktree_dirs: &[],
    processes: &["agy"],
    settings: &[SettingDef {
        name: "data_dir",
        kind: SettingKind::Path,
    }],
    ext_labels: &[],
    instance_tag: None,
    account_tag: None,
    instance_wording: None,
    account_wording: None,
    archive: None,
    build: |cfg| Box::new(Agy::new(cfg)),
};

/// `agy` subcommands that are not sessions; process matching skips them (R1 agy.md §4 item 1a).
pub const NON_SESSION_SUBCOMMANDS: &[&str] = &[
    "agent",
    "agents",
    "agentapi",
    "changelog",
    "help",
    "install",
    "mcp",
    "mic-serve",
    "models",
    "plugin",
    "plugins",
    "remote-control",
    "update",
];

const SUMMARIES_DB: &str = "conversation_summaries.db";

/// `<program> --conversation=<uuid>`, run in the session's workspace (R1 §5; agy prints exactly
/// this on exit). argv[0] is `Config::provider_paths[agy]` when set. Don't resume a conversation
/// that is live: the second instance would run without the presence lock (R1 §3).
pub fn resume_argv(cfg: &Config, id: &str) -> Vec<String> {
    vec![
        program(cfg, crate::providers::agy::ID, "agy"),
        format!("--conversation={id}"),
    ]
}

/// What a read needs, shared by the provider and its detached index jobs.
#[derive(Clone)]
struct Ctx {
    cfg: Config,
    /// `cfg.agy_dir`.
    root: PathBuf,
    /// Where summary runs work (`Config::summary_dir`).
    summary_root: PathBuf,
    fs: Arc<dyn CopyFs>,
    /// Where the private copies go.
    tmp: PathBuf,
}

impl Ctx {
    fn summaries_db(&self) -> PathBuf {
        self.root.join(SUMMARIES_DB)
    }

    fn transcript(&self, id: &str) -> PathBuf {
        self.root
            .join("brain")
            .join(id)
            .join(".system_generated/logs/transcript.jsonl")
    }

    /// The summary-run dir as given and resolved, for `under`.
    fn summary_roots(&self) -> Vec<PathBuf> {
        let mut roots = vec![self.summary_root.clone()];
        let real = realish(&self.summary_root);
        if real != self.summary_root {
            roots.push(real);
        }
        roots
    }

    fn session(&self, row: &SummaryRow, facts: Option<&store::Facts>) -> Session {
        let project = project_of(row.workspace.as_deref(), &Projects::new(&self.cfg));
        let account = self.cfg.cli_account.clone();
        let clipped = |t: Option<&String>, n| {
            let c = clip(t.map(String::as_str), n);
            (!c.is_empty()).then_some(c)
        };
        let facts = facts.cloned().unwrap_or_default();
        Session {
            id: row.id.clone(),
            provider: crate::providers::agy::ID,
            machine: String::new(),
            open_via: OpenTarget::Terminal,
            archivable: false,
            dormant_eligible: false,
            instance_tag: None,
            account_tag: None,
            class: base_class(&self.cfg, project.as_deref(), &account),
            tooling: false,
            account,
            instance: None,
            account_id: None,
            kind: SessionKind::Cli,
            project_source: if project.is_some() {
                ProjectSource::Cwd
            } else {
                ProjectSource::None
            },
            project,
            cwd: row.workspace.clone(),
            branch: None,
            title: clipped(Some(&row.title), TITLE_CLIP),
            summary: None,
            needs_user: None,
            needs_action_text: None,
            first_prompt: clipped(facts.first_prompt.as_ref(), PROMPT_CLIP),
            last_prompt: clipped(facts.last_prompt.as_ref(), PROMPT_CLIP),
            last_reply: clipped(facts.last_reply.as_ref(), PROMPT_CLIP),
            created: facts.created,
            last: row.last_modified.or(row.last_user_input),
            last_message: facts.last_message,
            last_prompt_at: facts.last_prompt_at.max(row.last_user_input),
            turns: facts.turns,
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
}

/// `path` with symlinks resolved as far as it exists: the deepest existing ancestor is
/// `realpath`ed and the rest appended (macOS `/tmp` → `/private/tmp`, also for a run dir that is
/// gone).
fn realish(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut p = path;
    loop {
        if let Ok(real) = fs::canonicalize(p) {
            return rest.iter().rev().fold(real, |acc, c| acc.join(c));
        }
        match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                p = parent;
            }
            _ => return path.to_path_buf(),
        }
    }
}

/// Whether `path` is under one of `roots` (as given, or resolved).
fn under(path: &Path, roots: &[PathBuf]) -> bool {
    if roots.iter().any(|r| path.starts_with(r)) {
        return true;
    }
    let real = realish(path);
    roots.iter().any(|r| real.starts_with(r))
}

/// The index's incremental state, taken by a job while it runs.
#[derive(Debug, Clone, Default)]
struct IndexState {
    /// The summaries pair as last read; `None` before the first good read.
    db: Option<PairSig>,
    /// The session rows (top-level, not summary runs), by id.
    rows: BTreeMap<String, SummaryRow>,
    transcripts: HashMap<String, TranscriptScan>,
}

struct IndexRun {
    full: bool,
    ctx: Ctx,
    state: IndexState,
}

struct IndexDone {
    full: bool,
    /// The state to keep: the job's on success, the one it started from otherwise.
    state: IndexState,
    /// Every session, or `None` when nothing changed.
    found: Result<Option<BTreeMap<String, Session>>, ProviderError>,
}

impl IndexRun {
    fn run(self) -> IndexDone {
        let IndexRun { full, ctx, state } = self;
        let start = state.clone();
        let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let mut state = state;
            scan(&ctx, &mut state, full).map(|found| (state, found))
        }));
        match out {
            Ok(Ok((state, found))) => IndexDone {
                full,
                state,
                found: Ok(found),
            },
            Ok(Err(e)) => IndexDone {
                full,
                state: start,
                found: Err(e),
            },
            Err(p) => IndexDone {
                full,
                state: start,
                found: Err(ProviderError::Panicked(super::panic_message(&*p))),
            },
        }
    }
}

/// The DB, or its table, isn't there yet: agy hasn't written anything.
fn nothing_yet(e: &CopyError) -> bool {
    match e {
        CopyError::Missing => true,
        CopyError::Sql(e) => e.to_string().starts_with("no such table"),
        _ => false,
    }
}

fn copy_error(what: &Path, e: CopyError) -> ProviderError {
    match e {
        CopyError::Io(e) => ProviderError::Io(e),
        e => ProviderError::Format(format!("{}: {e}", what.display())),
    }
}

/// One index scan: the summaries (when the pair changed, or `full`), then each session's
/// transcript from where its last read stopped (only stat'ed when unchanged). Every session, by
/// id, or `None` when nothing changed.
fn scan(
    ctx: &Ctx,
    state: &mut IndexState,
    full: bool,
) -> Result<Option<BTreeMap<String, Session>>, ProviderError> {
    if full {
        *state = IndexState::default();
    }
    let mut changed = full;
    let db = ctx.summaries_db();
    let sig = pair_sig(&*ctx.fs, &db)?;
    if state.db != Some(sig) {
        match read_copy(&*ctx.fs, &db, &ctx.tmp, read_summaries) {
            Ok((rows, sig)) => {
                let roots = ctx.summary_roots();
                state.rows = rows
                    .into_iter()
                    .filter(|r| r.top_level && !summary_run(r, &roots))
                    .map(|r| (r.id.clone(), r))
                    .collect();
                state.db = Some(sig);
            }
            // agy not installed, the store was removed, or agy hasn't created the table yet.
            Err(e) if nothing_yet(&e) => {
                state.rows.clear();
                state.db = Some((None, None));
            }
            Err(e) => return Err(copy_error(&db, e)),
        }
        changed = true;
    }
    let mut transcripts = HashMap::new();
    for id in state.rows.keys() {
        let mut t = state.transcripts.remove(id).unwrap_or_default();
        // An unreadable transcript keeps what was read from it.
        changed |= t.update(&ctx.transcript(id)).unwrap_or(false);
        transcripts.insert(id.clone(), t);
    }
    state.transcripts = transcripts;
    if !changed {
        return Ok(None);
    }
    Ok(Some(
        state
            .rows
            .values()
            .map(|r| {
                let facts = state.transcripts.get(&r.id).map(|t| &t.facts);
                (r.id.clone(), ctx.session(r, facts))
            })
            .collect(),
    ))
}

/// Whether a row is a summary run's: its workspace is under the summary-run dir.
fn summary_run(row: &SummaryRow, roots: &[PathBuf]) -> bool {
    row.workspace
        .as_deref()
        .is_some_and(|w| under(Path::new(w), roots))
}

/// One conversation's steps as last read.
#[derive(Debug, Clone)]
struct Conv {
    sig: PairSig,
    steps: Vec<Step>,
}

/// The process that has a conversation open.
#[derive(Debug, Clone, Copy)]
struct Holder {
    pid: u32,
    start: ProcStart,
}

pub struct Agy {
    ctx: Ctx,
    /// Whether the store existed when the provider was built (`live_needs_procs`).
    installed: bool,
    /// `None` while an index job holds it.
    index: Option<IndexState>,
    primed: bool,
    /// The index rows.
    sessions: BTreeMap<String, Session>,
    /// The summaries as `live()` last read them (its own copy: the index may be on another
    /// thread), with the pair they came from.
    live_rows: Option<(PairSig, HashMap<String, SummaryRow>)>,
    /// Steps of the live conversations.
    convs: HashMap<String, Conv>,
    /// Each live conversation's status and when this provider first saw it.
    since: HashMap<String, (LiveStatus, i64)>,
}

impl Agy {
    pub fn new(cfg: &Config) -> Self {
        Self::with_parts(
            cfg,
            cfg.summary_dir.clone(),
            Arc::new(RealFs),
            std::env::temp_dir(),
        )
    }

    fn with_parts(cfg: &Config, summary_root: PathBuf, fs: Arc<dyn CopyFs>, tmp: PathBuf) -> Self {
        Agy {
            installed: store::is_dir(&cfg.agy_dir),
            ctx: Ctx {
                cfg: cfg.clone(),
                root: cfg.agy_dir.clone(),
                summary_root,
                fs,
                tmp,
            },
            index: Some(IndexState::default()),
            primed: false,
            sessions: BTreeMap::new(),
            live_rows: None,
            convs: HashMap::new(),
            since: HashMap::new(),
        }
    }

    fn clear_live(&mut self) {
        self.convs.clear();
        self.since.clear();
    }

    /// The summaries for `live()`, re-read when the pair changed. A failed read keeps the last.
    fn refresh_live_rows(&mut self) {
        let db = self.ctx.summaries_db();
        let Ok(sig) = pair_sig(&*self.ctx.fs, &db) else {
            return;
        };
        if self.live_rows.as_ref().is_some_and(|(s, _)| *s == sig) {
            return;
        }
        match read_copy(&*self.ctx.fs, &db, &self.ctx.tmp, read_summaries) {
            Ok((rows, sig)) => {
                let rows = rows.into_iter().map(|r| (r.id.clone(), r)).collect();
                self.live_rows = Some((sig, rows));
            }
            Err(e) if nothing_yet(&e) => self.live_rows = Some(((None, None), HashMap::new())),
            Err(_) => {}
        }
    }

    /// A live conversation's steps, re-read when its pair changed. `None` when they can't be
    /// read and never were; a failed re-read keeps the last.
    fn refresh_conv(&mut self, id: &str) -> Option<&[Step]> {
        let db = self.ctx.root.join("conversations").join(format!("{id}.db"));
        let fresh = match pair_sig(&*self.ctx.fs, &db) {
            Ok(sig) if self.convs.get(id).is_some_and(|c| c.sig == sig) => None,
            Ok(_) => match read_copy(&*self.ctx.fs, &db, &self.ctx.tmp, read_steps) {
                Ok((steps, sig)) => Some(Conv { sig, steps }),
                // No steps yet.
                Err(e) if nothing_yet(&e) => Some(Conv {
                    sig: (None, None),
                    steps: Vec::new(),
                }),
                Err(_) => None,
            },
            Err(_) => None,
        };
        if let Some(c) = fresh {
            self.convs.insert(id.to_owned(), c);
        }
        self.convs.get(id).map(|c| c.steps.as_slice())
    }
}

/// Whether a process is an agy session process: argv[0] is `agy` and its first argument isn't a
/// non-session subcommand.
fn is_session_proc(args: &[String]) -> bool {
    let Some(name) = args.first().and_then(|a| Path::new(a).file_name()) else {
        return false;
    };
    name == "agy"
        && !args
            .get(1)
            .is_some_and(|a| NON_SESSION_SUBCOMMANDS.contains(&a.as_str()))
}

/// `--conversation=<uuid>` or `--conversation <uuid>` (Go's flag package also takes one dash).
fn conversation_arg(args: &[String]) -> Option<&str> {
    let mut it = args.iter().skip(1);
    while let Some(a) = it.next() {
        let Some(flag) = a.strip_prefix("--").or_else(|| a.strip_prefix('-')) else {
            continue;
        };
        let id = match flag.split_once('=') {
            Some(("conversation", v)) => v,
            None if flag == "conversation" => it.next()?,
            _ => continue,
        };
        return valid_id(id).then_some(id);
    }
    None
}

/// Whether two reads of a process's start are the same process: Linux start ticks when both
/// have them (the epoch estimate moves with the clock), else the epoch ms.
fn same_start(a: ProcStart, b: ProcStart) -> bool {
    match (a.ticks, b.ticks) {
        (Some(x), Some(y)) => x == y,
        _ => a.epoch_ms == b.epoch_ms,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

impl SessionProvider for Agy {
    fn provider(&self) -> ProviderId {
        crate::providers::agy::ID
    }

    fn live_since(&self) -> LiveSince {
        let since = self.since.iter();
        since
            .map(|(id, &(st, at))| (id.clone(), (st, None, at)))
            .collect()
    }

    fn adopt_live_since(&mut self, since: LiveSince) {
        let since = since.into_iter();
        self.since = since.map(|(id, (st, _, at))| (id, (st, at))).collect();
    }

    /// The conversations open in an agy process, with their status (see the module docs).
    /// Without an agy process this reads nothing but the process table it is given.
    fn live(
        &mut self,
        platform: &dyn Platform,
        procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        let cands: Vec<&ProcInfo> = procs.iter().filter(|p| is_session_proc(&p.args)).collect();
        if cands.is_empty() {
            self.clear_live();
            return Ok(Vec::new());
        }
        let roots = self.ctx.summary_roots();
        let mut alive: Vec<(&ProcInfo, ProcStart)> = Vec::new();
        for p in cands {
            if p.cwd.as_ref().is_some_and(|c| under(&c.path, &roots)) {
                continue;
            }
            // The table may be a few seconds old: the process must still be the same one.
            let Some(start) = platform.start_time(p.pid) else {
                continue;
            };
            if p.start.is_some_and(|t| !same_start(t, start)) {
                continue;
            }
            alive.push((p, start));
        }
        let mut owners: BTreeMap<String, (Holder, &ProcInfo)> = BTreeMap::new();
        let mut locking: Vec<u32> = Vec::new();
        if let Ok(presence) = fs::canonicalize(self.ctx.root.join("presence")) {
            for &(p, start) in &alive {
                for f in platform.open_files(p.pid).unwrap_or_default() {
                    if f.parent() != Some(presence.as_path())
                        || f.extension().is_none_or(|e| e != "lock")
                    {
                        continue;
                    }
                    if let Some(id) = f.file_stem().and_then(|s| s.to_str())
                        && valid_id(id)
                    {
                        let holder = Holder { pid: p.pid, start };
                        owners.entry(id.to_owned()).or_insert((holder, p));
                        locking.push(p.pid);
                    }
                }
            }
        }
        // Only a process holding no lock: one that holds a lock is on that conversation, whatever
        // its argv says (it forked or switched away from it).
        for &(p, start) in alive.iter().filter(|(p, _)| !locking.contains(&p.pid)) {
            if let Some(id) = conversation_arg(&p.args) {
                let holder = Holder { pid: p.pid, start };
                owners.entry(id.to_owned()).or_insert((holder, p));
            }
        }
        if owners.is_empty() {
            self.clear_live();
            return Ok(Vec::new());
        }
        self.refresh_live_rows();
        let now = now_ms();
        let mut out = Vec::new();
        for (id, (h, p)) in &owners {
            let row = self
                .live_rows
                .as_ref()
                .and_then(|(_, rows)| rows.get(id))
                .cloned();
            if row
                .as_ref()
                .is_some_and(|r| !r.top_level || summary_run(r, &roots))
            {
                continue;
            }
            let (status, waiting_for) = match self.refresh_conv(id) {
                Some(steps) => status::status(row.as_ref(), steps, h.start.epoch_ms),
                None => (LiveStatus::Unknown, None),
            };
            let mut s = match (self.sessions.get(id), &row) {
                (Some(s), _) => s.clone(),
                (None, Some(r)) => self.ctx.session(r, None),
                (None, None) => {
                    let cwd = p
                        .cwd
                        .as_ref()
                        .map(|c| c.path.to_string_lossy().into_owned());
                    let r = SummaryRow {
                        id: id.clone(),
                        title: String::new(),
                        workspace: cwd,
                        last_modified: None,
                        last_user_input: None,
                        status: String::new(),
                        not_fully_idle: false,
                        top_level: true,
                    };
                    self.ctx.session(&r, None)
                }
            };
            let since = match self.since.get(id) {
                Some(&(st, at)) if st == status => at,
                _ => now,
            };
            self.since.insert(id.clone(), (status, since));
            s.pid = Some(h.pid);
            s.started = h.start.epoch_ms;
            s.status_since = Some(since);
            s.waiting_for = waiting_for.map(str::to_owned);
            out.push(LiveSession { session: s, status });
        }
        let live: Vec<&String> = out.iter().map(|l| &l.session.id).collect();
        self.convs.retain(|id, _| live.contains(&id));
        self.since.retain(|id, _| live.contains(&id));
        Ok(out)
    }

    /// Finds its sessions in the process table, so the engine re-reads it every
    /// `PROCS_POLL_FAST`, but only when agy's store existed when the provider was built: without
    /// agy this costs the engine nothing. (Installed later, agy sessions show up within
    /// `PROCS_POLL` until the next config reload or restart.)
    fn live_needs_procs(&self) -> bool {
        self.installed
    }

    /// The summaries (copied only when the pair changed) and each conversation's transcript from
    /// where its last read stopped; `Scan::Full` reads everything again. `Scan::Live` is
    /// `Changed`: the whole summaries table is one small read.
    fn index_job(&mut self, scan: Scan) -> IndexJob {
        let run = IndexRun {
            full: scan == Scan::Full || !self.primed,
            ctx: self.ctx.clone(),
            state: self.index.take().unwrap_or_default(),
        };
        Box::new(move || Box::new(run.run()) as IndexResult)
    }

    fn apply_index(&mut self, result: IndexResult) -> Result<IndexDelta, ProviderError> {
        let done = *result
            .downcast::<IndexDone>()
            .map_err(|_| ProviderError::Format("index result from another provider".into()))?;
        self.index = Some(done.state);
        let full = done.full;
        let Some(found) = done.found? else {
            return Ok(IndexDelta::default());
        };
        self.primed = true;
        let removed: Vec<String> = if full {
            Vec::new()
        } else {
            self.sessions
                .keys()
                .filter(|id| !found.contains_key(*id))
                .cloned()
                .collect()
        };
        let sessions: Vec<Session> = found
            .values()
            .filter(|s| full || self.sessions.get(&s.id) != Some(s))
            .cloned()
            .collect();
        self.sessions = found;
        Ok(IndexDelta {
            full,
            sessions,
            removed,
        })
    }

    /// The user prompts and model replies of `transcript.jsonl`, in order.
    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        if !self.sessions.contains_key(id) {
            return Ok(Vec::new());
        }
        prose_at(&self.ctx.transcript(id))
    }

    /// The session's `transcript.jsonl`, live sessions the index doesn't know yet included (one
    /// not written yet has no turns).
    fn prose_source(&self, of: &Session) -> Option<ProseSource> {
        super::file_safe_id(&of.id).then(|| ProseSource {
            provider: crate::providers::agy::ID,
            path: self.ctx.transcript(&of.id),
            id: of.id.clone(),
            search: false,
        })
    }

    /// Not meaningful for agy: the lock holder's pid folds into `live()`.
    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    /// `resume_argv` in `workspace_uris[0]` (R1).
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        resume_in_cwd(s, resume_argv(&self.ctx.cfg, &s.id))
    }
}

/// The user prompts and model replies of a `transcript.jsonl`, in order.
pub(crate) fn prose_at(transcript: &Path) -> Result<Vec<ProseEntry>, ProviderError> {
    Ok(store::read_prose(transcript)?
        .into_iter()
        .map(|(user, text, at)| ProseEntry {
            role: if user {
                ProseRole::User
            } else {
                ProseRole::Assistant
            },
            text,
            at,
        })
        .collect())
}

/// The turns of one `transcript.jsonl` line, for the drawer's bounded read (`prose_tail`).
pub(crate) fn prose_line(raw: &[u8], out: &mut dyn FnMut(ProseEntry)) {
    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(raw)
        && let Some((user, text, at)) = store::line_prose(&v)
    {
        out(ProseEntry {
            role: if user {
                ProseRole::User
            } else {
                ProseRole::Assistant
            },
            text,
            at,
        });
    }
}

#[cfg(test)]
mod tests;
