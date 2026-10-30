//! opencode, from phase 0 R1 (`spikes/r1-formats/opencode.md`, reference rules in its
//! `tools/check_status.py`; fixtures in `tests/fixtures/opencode`).
//!
//! - **Store**: one SQLite DB, `<opencode_dir>/opencode.db` (`${XDG_DATA_HOME:-~/.local/share}/
//!   opencode`), opened read-only in place (`store`). Nothing is ever written to it or next to it.
//! - **Index**: `event_sequence(aggregate_id, seq)` is the change cursor: a session whose `seq`
//!   moved is read again; a session row that is gone is removed (R1 §5). Top-level sessions only:
//!   sub-agent sessions count for their parent's status, they are not rows.
//! - **Live**: there is no live file. `live()` matches opencode processes in the process table
//!   (`procs`: argv, cwd, start time), pairs each with the session it shows, and derives the
//!   status from the session's last message and its running tool parts (`status`). Waiting for
//!   bash and question is exact from storage; for other tools it is read from the shared log's
//!   `asking` line (`log`, decided 2026-10-08).
//! - **Summary runs** (spec §2) run in `Config::summary_dir`: sessions there and processes running
//!   there are left out (paths compared after `realpath`).
//! - **Resume**: `opencode -s <id>` in the session's directory (`resume_argv`).
//!
//! When opencode isn't installed (no DB) the index is a stat, `live()` reads nothing (no matching
//! process), and the engine keeps its slow process-table cadence (`live_needs_procs`).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::Connection;

use super::claude_code::{Projects, project_of, pytext};
use super::{
    IndexDelta, IndexJob, IndexResult, LiveSince, Owner, ProseEntry, ProseRole, ProseSource,
    ProseTail, ProviderError, ResumeCmd, Scan, SessionProvider, TailLimits, program, prose_tail,
    resume_in_cwd,
};
use crate::classify::base_class;
use crate::constants::{PROMPT_CLIP, TITLE_CLIP};
use crate::model::{
    Config, LiveSession, LiveStatus, OpenTarget, Outcome, ProjectSource, ProviderId, Session,
    SessionKind,
};
use crate::platform::{Platform, ProcInfo, ProcStart};

mod log;
mod procs;
mod status;
mod store;

pub use log::LogTail;
pub use procs::NON_SESSION_SUBCOMMANDS;
pub use status::{Detail, State, Verdict, status};
use store::{DbSlot, Head, sql_error};

use crate::providers::registry::{Capability, Manifest, ReplyFormat, SettingDef, SettingKind};

/// This provider's id.
pub const ID: ProviderId = ProviderId::from_static("opencode");

/// opencode's manifest (`registry`).
pub const MANIFEST: Manifest = Manifest {
    id: ID,
    name: "opencode",
    tag: "OC",
    color: "#4a90d9",
    capabilities: &[Capability::Resume, Capability::Summaries],
    cli_program: "opencode",
    app_name: None,
    summary_template: "opencode run --pure --agent plan",
    summary_reply: ReplyFormat::Text,
    worktree_dirs: &[],
    processes: &["opencode", "opencode.exe"],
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
    build: |cfg| Box::new(Opencode::new(cfg)),
};

/// The DB file inside `Config::opencode_dir`.
pub const DB_FILE: &str = "opencode.db";
/// The shared log inside `Config::opencode_dir`.
pub const LOG_FILE: &str = "log/opencode.log";

/// The title a session has until the title model renames it.
const UNTITLED: &str = "New session - ";

#[derive(Debug)]
pub struct Opencode {
    cfg: Config,
    /// Where projects are, for `project_of`.
    projects: Projects,
    db_path: PathBuf,
    /// Whether the DB existed when the provider was built.
    installed: bool,
    /// `live()`'s connection.
    live_db: DbSlot,
    /// The index's state, taken by `index_job` and handed back to `apply_index`.
    index: Option<IndexState>,
    /// Index rows by id, for the live rows.
    rows: HashMap<String, Session>,
    primed: bool,
    log: LogTail,
    canon: procs::Canon,
    /// Per live session: its status, what it waits for, and since when.
    since: HashMap<String, (LiveStatus, Option<String>, i64)>,
}

/// What an index scan carries from one run to the next.
#[derive(Debug, Default)]
struct IndexState {
    db: DbSlot,
    canon: procs::Canon,
    /// `event_sequence.seq` per session id, as of the last scan.
    seqs: HashMap<String, i64>,
    /// The ids of the index rows.
    known: HashSet<String>,
    /// Sessions whose read failed, skipped until their `seq` moves: id → error.
    faults: BTreeMap<String, String>,
}

/// One detached index scan.
struct IndexRun {
    full: bool,
    cfg: Config,
    projects: Projects,
    db_path: PathBuf,
    state: IndexState,
}

struct IndexDone {
    state: IndexState,
    found: Result<Result<IndexDelta, ProviderError>, String>,
}

impl IndexRun {
    fn run(mut self) -> IndexDone {
        let found =
            catch_unwind(AssertUnwindSafe(|| self.scan())).map_err(|p| super::panic_message(&*p));
        let mut state = self.state;
        if found.is_err() {
            // A connection that panicked mid-statement isn't trusted again.
            state.db = DbSlot::default();
        }
        IndexDone { state, found }
    }

    /// Read what changed (all of it when `full`), and update the state for the next run only if
    /// the read succeeded.
    fn scan(&mut self) -> Result<IndexDelta, ProviderError> {
        let st = &mut self.state;
        let Some(conn) = st.db.get(&self.db_path)? else {
            // No store: everything the index had is gone.
            let delta = IndexDelta {
                full: self.full || !st.known.is_empty(),
                ..IndexDelta::default()
            };
            st.seqs.clear();
            st.known.clear();
            st.faults.clear();
            return Ok(delta);
        };
        let seqs: HashMap<String, i64> = store::event_seqs(conn)
            .map_err(sql_error)?
            .into_iter()
            .collect();
        let heads = store::heads(conn).map_err(sql_error)?;
        let summary = procs::real(&self.cfg.summary_dir);
        let top: Vec<&Head> = heads.iter().filter(|h| h.parent_id.is_none()).collect();
        let top_ids: HashSet<&str> = top.iter().map(|h| h.id.as_str()).collect();

        let mut known: HashSet<String> = if self.full {
            HashSet::new()
        } else {
            st.known
                .iter()
                .filter(|id| top_ids.contains(id.as_str()))
                .cloned()
                .collect()
        };
        let mut faults = if self.full {
            BTreeMap::new()
        } else {
            st.faults.clone()
        };
        faults.retain(|id, _| top_ids.contains(id.as_str()));
        let mut sessions = Vec::new();
        for h in top {
            let changed =
                self.full || !st.known.contains(&h.id) || seqs.get(&h.id) != st.seqs.get(&h.id);
            if !changed {
                continue;
            }
            if procs::private(st.canon.get(&h.directory), &summary) {
                continue;
            }
            known.insert(h.id.clone());
            match read_session(conn, h, &self.cfg, &self.projects) {
                Ok(s) => {
                    faults.remove(&h.id);
                    sessions.push(s);
                }
                Err(e) => {
                    faults.insert(h.id.clone(), e.to_string());
                }
            }
        }
        let mut removed: Vec<String> = if self.full {
            Vec::new()
        } else {
            st.known.difference(&known).cloned().collect()
        };
        removed.sort();
        sessions.sort_by(|a, b| a.id.cmp(&b.id));
        st.seqs = seqs;
        st.known = known;
        st.faults = faults;
        Ok(IndexDelta {
            full: self.full,
            sessions,
            removed,
        })
    }
}

impl Opencode {
    pub fn new(cfg: &Config) -> Self {
        let db_path = cfg.opencode_dir.join(DB_FILE);
        Opencode {
            cfg: cfg.clone(),
            projects: Projects::new(cfg),
            installed: db_path.is_file(),
            log: LogTail::file(cfg.opencode_dir.join(LOG_FILE)),
            db_path,
            live_db: DbSlot::default(),
            index: Some(IndexState::default()),
            rows: HashMap::new(),
            primed: false,
            canon: procs::Canon::default(),
            since: HashMap::new(),
        }
    }

    /// `opencode -s <id>` (R1 §5: run it in the session's directory, as `resume_cmd` does; the
    /// TUI prints exactly this on exit). `None` for another provider's session, or an id that
    /// could pass for an option.
    pub fn resume_argv(&self, s: &Session) -> Option<Vec<String>> {
        if s.provider != crate::providers::opencode::ID || s.id.is_empty() || s.id.starts_with('-')
        {
            return None;
        }
        let opencode = program(&self.cfg, crate::providers::opencode::ID, "opencode");
        Some(vec![opencode, "-s".into(), s.id.clone()])
    }

    /// `live()` at `now` (epoch ms).
    pub fn live_at(
        &mut self,
        platform: &dyn Platform,
        table: &[ProcInfo],
        now: i64,
    ) -> Result<Vec<LiveSession>, ProviderError> {
        let summary = procs::real(&self.cfg.summary_dir);
        let found = candidates(platform, table, &summary);
        if found.is_empty() {
            self.since.clear();
            return Ok(Vec::new());
        }
        let Some(conn) = self.live_db.get(&self.db_path)? else {
            self.since.clear();
            return Ok(Vec::new());
        };
        let heads = store::heads(conn).map_err(sql_error)?;
        let dirs: Vec<(&Head, PathBuf)> = heads
            .iter()
            .filter(|h| h.parent_id.is_none())
            .map(|h| (h, self.canon.get(&h.directory).to_path_buf()))
            .filter(|(_, d)| !procs::private(d, &summary))
            .collect();
        let dirs: Vec<(&Head, &Path)> = dirs.iter().map(|(h, d)| (*h, d.as_path())).collect();
        let by_id: HashMap<&str, &Head> = dirs.iter().map(|(h, _)| (h.id.as_str(), *h)).collect();
        self.log.new_poll();
        let mut out = Vec::new();
        let mut since = HashMap::new();
        for owned in procs::assign(&found, &dirs) {
            let p = &found[owned.proc];
            let Some(v) = status(conn, &owned.session, Some(p.start_ms), now, &mut self.log)
                .map_err(sql_error)?
            else {
                continue;
            };
            let mut s = match self.rows.get(&owned.session) {
                Some(s) => s.clone(),
                // Not indexed yet (a new session): read it now.
                None => match by_id.get(owned.session.as_str()) {
                    Some(h) => {
                        read_session(conn, h, &self.cfg, &self.projects).map_err(sql_error)?
                    }
                    None => continue,
                },
            };
            let state = if owned.ambiguous {
                LiveStatus::Unknown
            } else {
                match v.state {
                    State::Waiting => LiveStatus::Waiting,
                    State::Busy => LiveStatus::Busy,
                    State::Idle | State::Archived => LiveStatus::Idle,
                    State::Error => LiveStatus::Error,
                }
            };
            let waiting_for = (state == LiveStatus::Waiting)
                .then(|| v.waiting_for.map(str::to_owned))
                .flatten();
            if let Some(Detail::Error {
                name, status_code, ..
            }) = &v.detail
                && state == LiveStatus::Error
            {
                s.error_kind.clone_from(name);
                s.api_status = status_code.and_then(|c| u16::try_from(c).ok());
            }
            let began = match self.since.get(&s.id) {
                Some((st, w, t)) if *st == state && *w == waiting_for => *t,
                Some(_) => now,
                None => v.since.unwrap_or(now).min(now),
            };
            since.insert(s.id.clone(), (state, waiting_for.clone(), began));
            s.pid = Some(p.pid);
            s.started = Some(p.start_ms);
            s.status_since = Some(began);
            s.waiting_for = waiting_for;
            out.push(LiveSession {
                session: s,
                status: state,
            });
        }
        self.since = since;
        Ok(out)
    }
}

/// The live opencode session processes in `table`: running now (and the same process the table
/// saw), not in the summary dir, one per wrapper chain.
fn candidates(platform: &dyn Platform, table: &[ProcInfo], summary: &Path) -> Vec<procs::Proc> {
    let mut found: Vec<(procs::Proc, &ProcInfo)> = Vec::new();
    for row in table {
        let Some(argv) = procs::parse(&row.args) else {
            continue;
        };
        let Some(now) = platform.start_time(row.pid) else {
            continue;
        };
        if row.start.is_some_and(|then| !same_start(then, now)) {
            continue;
        }
        let Some(start_ms) = now.epoch_ms else {
            continue;
        };
        let cwd = row.cwd.as_ref().map(|c| procs::real(&c.path));
        if cwd.as_deref().is_some_and(|c| procs::private(c, summary)) {
            continue;
        }
        let dir = match (&cwd, &argv.dir) {
            (Some(c), Some(d)) => procs::real(&c.join(d)),
            (None, Some(d)) => procs::real(Path::new(d)),
            (Some(c), None) => c.clone(),
            (None, None) => PathBuf::new(),
        };
        if procs::private(&dir, summary) {
            continue;
        }
        found.push((
            procs::Proc {
                pid: row.pid,
                start_ms,
                dir,
                argv,
            },
            row,
        ));
    }
    // A launcher that runs opencode as a child with the same arguments is one session process:
    // keep the child.
    let wrappers: HashSet<u32> = found
        .iter()
        .filter(|(_, row)| {
            found
                .iter()
                .any(|(_, parent)| parent.pid == row.ppid && parent.args[1..] == row.args[1..])
        })
        .map(|(_, row)| row.ppid)
        .collect();
    found
        .into_iter()
        .filter(|(p, _)| !wrappers.contains(&p.pid))
        .map(|(p, _)| p)
        .collect()
}

/// Whether two start times are the same process start (Linux: exact ticks; macOS: µs-exact).
fn same_start(a: ProcStart, b: ProcStart) -> bool {
    match (a.ticks, b.ticks) {
        (Some(x), Some(y)) => x == y,
        _ => a.epoch_ms == b.epoch_ms,
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| i64::try_from(d.as_millis()).ok())
        .unwrap_or(0)
}

/// A message's text: its non-synthetic `text` parts, joined.
fn message_text(conn: &Connection, mid: &str) -> rusqlite::Result<Option<String>> {
    let texts: Vec<String> = store::texts(conn, mid)?
        .into_iter()
        .filter(|(t, synthetic)| !synthetic && !t.trim().is_empty())
        .map(|(t, _)| t)
        .collect();
    Ok((!texts.is_empty()).then(|| texts.join("\n")))
}

/// The first message (in `msgs`' order) of the wanted role with text.
fn first_text<'a>(
    conn: &Connection,
    msgs: impl Iterator<Item = &'a store::Msg>,
    user: bool,
) -> rusqlite::Result<Option<String>> {
    for m in msgs.filter(|m| m.user == user) {
        if let Some(t) = message_text(conn, &m.id)? {
            return Ok(Some(pytext::clip(Some(&t), PROMPT_CLIP)));
        }
    }
    Ok(None)
}

/// When the user last sent the session a prompt (SY-42's hold clear): the creation of the newest
/// user message with text of its own (`message_text`), so not the synthetic ones opencode writes
/// itself (a compaction, the auto-continue after it, a `!cmd` shell run).
fn last_prompt_at(conn: &Connection, msgs: &[store::Msg]) -> rusqlite::Result<Option<i64>> {
    for m in msgs.iter().rev().filter(|m| m.user && m.created != 0) {
        if message_text(conn, &m.id)?.is_some() {
            return Ok(Some(m.created));
        }
    }
    Ok(None)
}

/// One index row.
fn read_session(
    conn: &Connection,
    h: &Head,
    cfg: &Config,
    projects: &Projects,
) -> rusqlite::Result<Session> {
    let msgs = store::messages(conn, &h.id)?;
    let verdict = status(conn, &h.id, None, 0, &mut LogTail::default())?;
    let (outcome, error_kind, api_status) = match verdict.as_ref().map(|v| (v.outcome, &v.detail)) {
        Some((
            Some("error"),
            Some(Detail::Error {
                name, status_code, ..
            }),
        )) => (
            Outcome::Error,
            name.clone(),
            status_code.and_then(|c| u16::try_from(c).ok()),
        ),
        Some((Some("error"), _)) => (Outcome::Error, None, None),
        Some((Some("interrupted"), _)) => (Outcome::Interrupted, None, None),
        _ => (Outcome::Ok, None, None),
    };
    let project = project_of(Some(&h.directory), projects);
    let account = cfg.cli_account.clone();
    let title = Some(h.title.as_str())
        .filter(|t| !t.trim().is_empty() && !t.starts_with(UNTITLED))
        .map(|t| pytext::clip(Some(t), TITLE_CLIP));
    Ok(Session {
        id: h.id.clone(),
        provider: crate::providers::opencode::ID,
        machine: String::new(),
        open_via: OpenTarget::Terminal,
        archivable: false,
        dormant_eligible: false,
        instance_tag: None,
        account_tag: None,
        class: base_class(cfg, project.as_deref(), &account),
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
        cwd: Some(h.directory.clone()).filter(|d| !d.is_empty()),
        branch: None,
        title,
        summary: None,
        needs_user: None,
        needs_action_text: None,
        first_prompt: first_text(conn, msgs.iter(), true)?,
        last_prompt: first_text(conn, msgs.iter().rev(), true)?,
        last_reply: first_text(conn, msgs.iter().rev(), false)?,
        created: Some(h.time_created).filter(|&t| t != 0),
        last: Some(h.time_updated).filter(|&t| t != 0),
        // The latest message end (a reply's completion, else a message's creation): the session
        // row's `time_updated` also moves on title and metadata updates.
        last_message: msgs
            .iter()
            .map(|m| m.completed.unwrap_or(m.created))
            .filter(|&t| t != 0)
            .max(),
        last_prompt_at: last_prompt_at(conn, &msgs)?,
        turns: u32::try_from(msgs.iter().filter(|m| m.user).count()).unwrap_or(u32::MAX),
        archived: h.time_archived.is_some(),
        dormant: false,
        outcome,
        error_kind,
        api_status,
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
    })
}

impl SessionProvider for Opencode {
    fn provider(&self) -> ProviderId {
        crate::providers::opencode::ID
    }

    fn live_since(&self) -> LiveSince {
        self.since.clone()
    }

    fn adopt_live_since(&mut self, since: LiveSince) {
        self.since = since;
    }

    /// The sessions shown by running opencode processes, with their status (module docs).
    fn live(
        &mut self,
        platform: &dyn Platform,
        procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        self.live_at(platform, procs, now_ms())
    }

    /// Live sessions are found in the process table, so a new opencode process must show up
    /// within the fast cadence. Only when opencode is installed (its DB existed when the
    /// provider was built; a config reload rebuilds it): otherwise the engine keeps its slow
    /// cadence for opencode's sake.
    fn live_needs_procs(&self) -> bool {
        self.installed
    }

    /// `Scan::Live` reads like `Scan::Changed`: the change cursor is already cheap.
    fn index_job(&mut self, scan: Scan) -> IndexJob {
        let mut state = self.index.take().unwrap_or_default();
        let full = scan == Scan::Full || !self.primed;
        if scan == Scan::Full {
            state.canon.clear();
        }
        let job = IndexRun {
            full,
            cfg: self.cfg.clone(),
            projects: self.projects.clone(),
            db_path: self.db_path.clone(),
            state,
        };
        Box::new(move || Box::new(job.run()) as IndexResult)
    }

    fn apply_index(&mut self, result: IndexResult) -> Result<IndexDelta, ProviderError> {
        let done = *result
            .downcast::<IndexDone>()
            .map_err(|_| ProviderError::Format("index result from another provider".into()))?;
        self.index = Some(done.state);
        let delta = match done.found {
            Ok(Ok(d)) => d,
            Ok(Err(e)) => return Err(e),
            Err(panic) => return Err(ProviderError::Panicked(panic)),
        };
        if delta.full {
            self.rows.clear();
        }
        for id in &delta.removed {
            self.rows.remove(id);
        }
        for s in &delta.sessions {
            self.rows.insert(s.id.clone(), s.clone());
        }
        if delta.full || !delta.sessions.is_empty() || !delta.removed.is_empty() {
            self.canon.clear();
        }
        self.primed = true;
        Ok(delta)
    }

    fn index_faults(&self) -> Vec<String> {
        self.index
            .as_ref()
            .map(|st| {
                st.faults
                    .iter()
                    .map(|(id, e)| format!("session {id}: {e}"))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// User prompts and assistant prose (`prose_at`).
    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        prose_at(&self.db_path, id)
    }

    /// The store and the session's id.
    fn prose_source(&self, of: &Session) -> Option<ProseSource> {
        Some(ProseSource {
            provider: crate::providers::opencode::ID,
            path: self.db_path.clone(),
            id: of.id.clone(),
            search: false,
        })
    }

    /// Not meaningful for opencode: the pid folds into `live()`.
    fn owner(&self, _of: &Session, _procs: &[ProcInfo]) -> Option<Owner> {
        None
    }

    /// `resume_argv` in the session's directory (R1 §5).
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        resume_in_cwd(s, self.resume_argv(s)?)
    }
}

/// A session's user prompts and assistant prose in the store at `db` (`text` parts, synthetic
/// ones skipped), oldest first. Empty without a store.
pub(crate) fn prose_at(db: &Path, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
    let mut slot = DbSlot::default();
    let Some(conn) = slot.get(db)? else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for m in store::messages(conn, id).map_err(sql_error)? {
        let texts = store::texts(conn, &m.id).map_err(sql_error)?;
        out.extend(message_prose(texts, &m));
    }
    Ok(out)
}

/// `prose_at` within `limits`, for the drawer: messages read newest first until enough turns are
/// in, each part cut in the store (`store::texts_clipped`). The turns of the messages left unread
/// are counted by the store; when every message was read, the count is what was read.
pub(crate) fn prose_tail(
    db: &Path,
    id: &str,
    limits: TailLimits,
) -> Result<ProseTail, ProviderError> {
    let mut slot = DbSlot::default();
    let Some(conn) = slot.get(db)? else {
        return Ok(ProseTail::default());
    };
    // Each message's turns, newest message first; and the store's count over the messages read.
    let mut newest: Vec<Vec<ProseEntry>> = Vec::new();
    let (mut kept, mut counted_read) = (0, 0);
    let mut unread = false;
    let chars = limits.turn_chars.saturating_add(2);
    store::messages_newest_first(conn, id, |m| {
        if kept >= limits.turns {
            unread = true;
            return Ok(false);
        }
        let turns = message_prose(store::texts_clipped(conn, &m.id, chars)?, &m);
        counted_read += store::message_text_count(conn, &m.id)?;
        kept += turns.len();
        newest.push(turns);
        Ok(true)
    })
    .map_err(sql_error)?;
    let older_unread = if unread {
        store::text_count(conn, id)
            .map_err(sql_error)?
            .saturating_sub(counted_read)
    } else {
        0
    };
    let all: Vec<ProseEntry> = newest.into_iter().rev().flatten().collect();
    let total = all.len() + older_unread;
    let older = all.len().saturating_sub(limits.turns);
    let entries: Vec<ProseEntry> = all
        .into_iter()
        .skip(older)
        .map(|e| prose_tail::clip(e, limits.turn_chars))
        .collect();
    Ok(ProseTail { total, entries })
}

/// One message's turns from its `text` parts: trimmed, synthetic and blank ones skipped.
fn message_prose(texts: Vec<(String, bool)>, m: &store::Msg) -> Vec<ProseEntry> {
    let role = if m.user {
        ProseRole::User
    } else {
        ProseRole::Assistant
    };
    texts
        .into_iter()
        .filter(|(text, synthetic)| !synthetic && !text.trim().is_empty())
        .map(|(text, _)| ProseEntry {
            role,
            text: text.trim().to_owned(),
            at: Some(m.created),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::native;
    use crate::platform::testing::{Fakes, cheap_and_full};

    /// SY-17: the session processes found in the process table as read (argv and cwd only for
    /// agents) are the ones a full read gives, for this machine's processes plus fake opencode
    /// processes (one by its file name, one by argv[0] only).
    #[test]
    fn candidates_from_the_process_table_match_a_full_read() {
        let fakes = Fakes::spawn();
        let (cheap, full) = cheap_and_full();
        let summary = Path::new("/nonexistent/switchyard-summaries");
        let p = native();
        let found = candidates(&p, &cheap, summary);
        assert_eq!(found, candidates(&p, &full, summary));
        let pids = fakes.pids();
        assert_eq!(found.iter().filter(|c| pids.contains(&c.pid)).count(), 2);
    }
}
