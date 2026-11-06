//! Claude Code: desktop app (every instance) and CLI, ported from ccsession v0.5.1 `reader.py`
//! and `owner.py` (the reference; `tests/fixtures/claude` pins its behaviour), with ccsessiond's
//! incremental index (`daemon.py` `refresh_index`).
//!
//! Sources: live files `<claude_dir>/sessions/<pid>.json`, transcripts under
//! `<claude_dir>/projects`, desktop records `claude-code-sessions/<acct>/<org>/local_<uuid>.json` in
//! each instance's data dir (macOS `~/Library/Application Support/Claude*`, Linux
//! `${XDG_CONFIG_HOME:-~/.config}/Claude`; `Config::claude_data_root`).
//!
//! | ccsession | here |
//! |---|---|
//! | `reader.read_live`, `live_status`, `is_live`, `same_start` | `live` |
//! | `reader.discover_data_dirs`, `data_dirs`, `read_desktop_index` | `desktop` |
//! | `reader.TranscriptScan`, `_text`, `api_error`, `notifications`, `outcome_of` | `transcript` |
//! | `reader.project_of`, `attribute_project`, `build_session`, `scan_index`, `join_live`, `_lay_over`, `_same_session`, `live_rows` | `rows` |
//! | `reader.clip`, `iso_ms`, `to_ms`; Python's `str.split`, `strptime`, `normpath` | `pytext` |
//! | `json.loads`, `json.dumps` | `pyjson` |
//! | `owner.main_data_dir`, `instances`, `main_ancestor`, `resolve` | `owner` |
//! | `daemon.prose` | `ClaudeCode::prose` |
//! | `daemon.set_archived`, `ARCHIVED_FLAG`, `Refused` | `archive` |
//!
//! Deliberate differences from ccsession:
//! - `needs_user` comes from `postTurnSummary.needs_action` (current records write the action
//!   wording, `""` when nothing is needed): true for non-blank text (after `strip()`) or `true`,
//!   false for blank text or `false`; a `needs_action` that is missing, null or any other type
//!   falls back to a boolean `needs_user`. The stripped non-blank text is the extra field
//!   `needs_action_text` (fixture `divergences/needs-action`).
//! - Linux `procStart` is `/proc/<pid>/stat` field 22, compared exactly; the Linux desktop main
//!   process is matched by executable (phase 0 R2).
//! - Passing read failures keep what the provider had instead of dropping it for a scan: a dir that
//!   can't be listed or a file that can't be stat'ed or read keeps its rows and transcript scan
//!   state (only a missing file is gone); a desktop record or live file that doesn't parse (half
//!   written) is read as its last good content. Each is counted in `ReadStats`.
//! - A transcript read again that no longer makes a row (no turns, no record) removes its old row;
//!   ccsessiond keeps the stale row (fixture `divergences/stale-row-removed`).
//! - Values ccsession would crash on or coerce are read narrowly: a live file or record that isn't
//!   an object is a parse failure; a live file whose `pid` isn't a positive integer, or whose
//!   `sessionId` isn't a non-empty string, is skipped (`ReadStats::live_skipped`); a non-string
//!   cwd, timestamp or id reads as missing; a negative `completedTurns` reads as 0; a `created` of
//!   0 (record and transcript both) is null, where ccsession gives 0; a lone surrogate escape in
//!   JSON text becomes U+FFFD.
//! - A live session with no index row (a live file, no transcript yet) is a full row: the fields
//!   ccsession leaves out (project_source, branch, summary, needs_user, the prompts and reply,
//!   created, last, turns, prs) take their empty values.
//! - Directory listings are sorted (Python's glob returns directory order).
//! - `machine` is left empty: the engine stamps it. `class` is the base rule
//!   (`classify::base_class`); the engine applies the per-project flip.
//! - Summary runs (spec §2, phase 7): a session whose cwd is under `Config::summary_dir` (as given
//!   or resolved) is no session: neither an index row nor a live row.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use super::{
    IndexDelta, IndexJob, IndexResult, Owner, ProseEntry, ProseRole, ProseSource, ProviderError,
    ResumeCmd, Scan, SessionProvider, program, resume_in_cwd,
};
use crate::classify::base_class;
use crate::model::{
    Config, LiveSession, LiveStatus, OpenTarget, ProjectSource, ProviderId, Session, SessionKind,
};
use crate::platform::{Platform, ProcInfo};

mod archive;
mod desktop;
mod live;
mod owner;
// Public (hidden) for the fixture runner, which writes case files as Python's `json.dumps` does.
#[doc(hidden)]
pub mod pyjson;
// Shared with the other providers: `clip`, `iso_ms` and `project_of` (one rule for every agent).
pub(crate) mod pytext;
mod rows;
mod transcript;

pub use archive::{ArchiveError, Refused, set_archived, set_flag};
use desktop::{Cache, DesktopIndex};
use live::LiveCache;
pub use live::session_of_ancestor;
use rows::{Files, Row};
use transcript::TranscriptScan;

use crate::providers::registry::{
    ArchiveFailure, Build, Capability, Manifest, ReplyFormat, SettingDef, SettingKind, TagWording,
};

/// This provider's id.
pub const ID: ProviderId = ProviderId::from_static("claude_code");

/// Claude Code's manifest (`registry`).
pub const MANIFEST: Manifest = Manifest {
    id: ID,
    name: "Claude Code",
    tag: "CC",
    color: "#d97757",
    capabilities: &[
        Capability::Resume,
        Capability::NativeOpen,
        Capability::Archive,
        Capability::Instances,
        Capability::Accounts,
        Capability::Dormant,
        Capability::NeedsAction,
        Capability::Summaries,
        Capability::Linked,
    ],
    cli_program: "claude",
    app_name: Some("Claude"),
    summary_template: r#"claude -p --output-format json --tools "" --no-session-persistence --strict-mcp-config"#,
    summary_reply: ReplyFormat::JsonEnvelope,
    worktree_dirs: &[".claude/worktrees"],
    processes: &["Claude", "claude-desktop"],
    settings: &[
        SettingDef {
            name: "claude_dir",
            kind: SettingKind::Path,
        },
        SettingDef {
            name: "data_dirs",
            kind: SettingKind::Paths,
        },
        SettingDef {
            name: "data_root",
            kind: SettingKind::Path,
        },
    ],
    // The drawer shows these as they are: only the Desktop ID, as before P1.
    ext_labels: &[("host_session_id", "Desktop ID")],
    instance_tag: Some(instance_tag),
    account_tag: Some(account_tag),
    instance_wording: Some(instance_wording),
    account_wording: Some(account_wording),
    archive: Some(archive_record),
    builder: Build::Native(|cfg| Box::new(ClaudeCode::new(cfg))),
};

/// Archive (or unarchive) a session through its desktop record (`set_archived`), with
/// ccsessiond's refusals.
fn archive_record(record: &Path, archived: bool) -> Result<(), ArchiveFailure> {
    archive_flag(record, "isArchived", archived)
}

/// `archive_record` through flag `key` (`set_flag`): also how the host writes the record a
/// plugin serving Claude's capabilities names (`plugins::serve::archive`), with the same errors.
pub(crate) fn archive_flag(record: &Path, key: &str, archived: bool) -> Result<(), ArchiveFailure> {
    match set_flag(record, key, archived) {
        Ok(_) => Ok(()),
        Err(ArchiveError::Refused(r)) => Err(ArchiveFailure {
            status: r.status,
            code: r.code,
            detail: r.detail,
        }),
        Err(ArchiveError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(ArchiveFailure {
                status: 404,
                code: "record_gone",
                detail: "the desktop record no longer exists".into(),
            })
        }
        Err(ArchiveError::Io(e)) => Err(ArchiveFailure {
            status: 500,
            code: "archive_failed",
            detail: format!("could not write the desktop record: {e}"),
        }),
    }
}

/// Instance tag: the data folder's name with a leading "Claude" and any "-", "_" or spaces after
/// it taken off, then its first character, upper-cased ("Claude-personal" → "P", "Claude_2" →
/// "2"); the plain "Claude" folder is "D", and a configured folder whose name doesn't start with
/// "Claude" gives its own first character ("work" → "W"). session-tiles SessionTags.instance,
/// without its overrides.
fn instance_tag(name: &str) -> String {
    let suffix = name
        .strip_prefix("Claude")
        .unwrap_or(name)
        .trim_start_matches(['-', '_', ' ']);
    suffix
        .chars()
        .next()
        .map_or_else(|| "D".to_owned(), |c| c.to_uppercase().collect())
}

/// Account tag: the account id's first two characters, upper-cased.
fn account_tag(id: &str) -> String {
    id.chars().take(2).collect::<String>().to_uppercase()
}

fn instance_wording() -> TagWording {
    TagWording {
        title: "Desktop instance: one character".into(),
        rule: "Shown when the sessions the panel counts come from more than one Claude desktop data folder: the first character after “Claude” and any -, _ or space in the folder’s name, upper-cased (“Claude-personal” is P), D for the plain “Claude” folder, and the name’s own first character for a configured folder whose name doesn’t start with “Claude”.".into(),
        name: "Claude desktop instance “{source}”".into(),
        hint: "desktop instance {source}".into(),
        detail: "Sessions recorded in the Claude data folder “{source}”.".into(),
        details: vec![(
            "Claude".into(),
            "Sessions recorded in the default Claude data folder, “Claude”.".into(),
        )],
    }
}

fn account_wording() -> TagWording {
    TagWording {
        title: "Account: two letters".into(),
        rule: "Shown when the sessions the panel counts come from more than one Claude desktop account: the first two characters of the account id, as Claude’s data doesn’t name the account. The legend says which instances’ sessions use it.".into(),
        name: "Claude account {source}".into(),
        hint: "account {source}".into(),
        detail: "The tag is the first two characters of the account id: Claude’s data doesn’t name its accounts.".into(),
        details: Vec::new(),
    }
}
// Shared with the other providers: ccsession's project rule and clip.
pub(crate) use {
    pytext::clip,
    rows::{Projects, project_of},
};

/// What the provider read and failed to read, for health reporting. Nothing here stops a read: a
/// bad file or line is skipped, or read as it last was.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadStats {
    /// Transcripts found by the last index scan.
    pub transcripts: usize,
    /// Transcripts the last index scan read (changed ones).
    pub scanned: usize,
    /// Desktop records with a `cliSessionId`, as of the last index scan.
    pub desktop: usize,
    /// Desktop records the last index scan parsed (the others came from its cache).
    pub desktop_parsed: usize,
    /// Live files the last `live()` couldn't parse (not JSON, or not an object); each was read
    /// as its last good content, if any.
    pub live_failures: Vec<PathBuf>,
    /// Live files the last `live()` skipped for a value: a `pid` that isn't a positive integer,
    /// or no non-empty string `sessionId`.
    pub live_skipped: Vec<PathBuf>,
    /// Desktop records the last index scan couldn't parse; each kept its last good entry.
    pub desktop_failures: Vec<PathBuf>,
    /// Dirs the last reads couldn't list and files they couldn't stat or read (not missing
    /// ones): what the provider had from them was kept.
    pub unreadable: Vec<PathBuf>,
    /// Transcript lines that weren't a JSON object, over the transcripts' current scans.
    pub bad_lines: u64,
}

#[derive(Debug, Clone)]
pub struct ClaudeCode {
    cfg: Config,
    /// `projects_root` as ccsession holds it (text), and the worktree dirs.
    projects: Projects,
    files: Files,
    scans: HashMap<PathBuf, TranscriptScan>,
    desktop_cache: Cache,
    desktop: DesktopIndex,
    /// The last good content of each live file.
    live_cache: LiveCache,
    /// The index rows, without a live overlay.
    rows: HashMap<String, Row>,
    primed: bool,
    stats: ReadStats,
    /// `unreadable` from the last `live()` and the last `index()`.
    live_unreadable: Vec<PathBuf>,
    index_unreadable: Vec<PathBuf>,
    /// Session ids of the last `live()` read's files, for `Scan::Live`.
    live_ids: HashSet<String>,
    faults: Faults,
    /// The `parent_id` each index row was last handed out with: a row whose parent resolves
    /// differently after a scan (its parent's record appeared, went or changed its id) is handed
    /// out again although its own files didn't change.
    parents: HashMap<String, Option<String>>,
}

/// Files whose read panicked, skipped by the index scans until they change (`index_faults`).
#[derive(Debug, Clone, Default)]
struct Faults {
    transcripts: rows::Faults,
    records: desktop::Faults,
}

/// One detached index scan (`index_job`): the scan state it took from the provider.
struct IndexRun {
    full: bool,
    only: Option<HashSet<String>>,
    cfg: Config,
    projects: Projects,
    files: Files,
    scans: HashMap<PathBuf, TranscriptScan>,
    cache: Cache,
    faults: Faults,
}

/// What an `IndexRun` read, with the scan state to hand back.
struct IndexDone {
    full: bool,
    /// What the scan found, or the message of its panic.
    found: Result<Found, String>,
    /// The signatures the scan started from, restored after a panic.
    files: Files,
    scans: HashMap<PathBuf, TranscriptScan>,
    cache: Cache,
    faults: Faults,
}

struct Found {
    desk: DesktopIndex,
    failures: desktop::DesktopFailures,
    scan: rows::ScanResult,
}

impl IndexRun {
    /// The scan, its panic caught. A panic reading one transcript or record is caught there:
    /// that file is skipped until it changes (`Faults`) and the scan goes on. After a panic
    /// anywhere else the state handed back is still consistent: `files` is the one the scan
    /// started from (so every transcript it got to is read again), each transcript scan it holds
    /// has read exactly the lines it says, the record cache holds parsed records only, and each
    /// fault is a file that panicked.
    fn run(mut self) -> IndexDone {
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut failures = desktop::DesktopFailures::default();
            let dirs = desktop::data_dirs(&self.cfg);
            let desk = desktop::read_desktop_index(
                &dirs,
                &mut self.cache,
                &mut self.faults.records,
                &mut failures,
            );
            let scan = rows::scan_index(
                &self.cfg.claude_dir,
                &self.projects,
                &desk,
                &self.files,
                &mut self.scans,
                &mut self.faults.transcripts,
                self.only.as_ref(),
            );
            Found {
                desk,
                failures,
                scan,
            }
        }))
        .map_err(|p| super::panic_message(&*p));
        IndexDone {
            full: self.full,
            found,
            files: self.files,
            scans: self.scans,
            cache: self.cache,
            faults: self.faults,
        }
    }
}

impl ClaudeCode {
    pub fn new(cfg: &Config) -> Self {
        ClaudeCode {
            cfg: cfg.clone(),
            projects: Projects::new(cfg),
            files: Files::new(),
            scans: HashMap::new(),
            desktop_cache: Cache::new(),
            desktop: DesktopIndex::default(),
            live_cache: LiveCache::new(),
            rows: HashMap::new(),
            primed: false,
            stats: ReadStats::default(),
            live_unreadable: Vec::new(),
            index_unreadable: Vec::new(),
            live_ids: HashSet::new(),
            faults: Faults::default(),
            parents: HashMap::new(),
        }
    }

    fn set_unreadable(&mut self) {
        self.stats.unreadable = self
            .index_unreadable
            .iter()
            .chain(&self.live_unreadable)
            .cloned()
            .collect();
    }

    /// What the last reads skipped.
    pub fn stats(&self) -> &ReadStats {
        &self.stats
    }

    /// ccsession `TranscriptScan.stale()` for a transcript, as of now: `None` when the provider
    /// hasn't scanned it or it can't be stat'ed.
    pub fn transcript_stale(&self, path: &Path) -> Option<bool> {
        use std::os::unix::fs::MetadataExt;
        let ts = self.scans.get(path)?;
        let md = fs::metadata(path).ok()?;
        Some(ts.stale(md.ino(), md.size()))
    }

    fn session(&self, r: &Row) -> Session {
        let account = match &r.instance {
            Some(i) => self
                .cfg
                .instance_accounts
                .get(i)
                .cloned()
                .unwrap_or_else(|| i.clone()),
            None => self.cfg.cli_account.clone(),
        };
        let project_source = r.project_source.unwrap_or(if r.project.is_some() {
            ProjectSource::Cwd
        } else {
            ProjectSource::None
        });
        Session {
            id: r.id.clone(),
            provider: crate::providers::claude_code::ID,
            machine: String::new(),
            // A desktop Code session opens in the app; a Cowork one can't be opened; the rest
            // resume in a terminal. Only a desktop record can be archived.
            open_via: match r.kind {
                SessionKind::Code => OpenTarget::Native,
                SessionKind::Cowork => OpenTarget::None,
                SessionKind::Cli => OpenTarget::Terminal,
            },
            archivable: r.record.is_some(),
            dormant_eligible: r.kind == SessionKind::Code,
            // The engine sets them (`registry::finish`).
            instance_tag: None,
            account_tag: None,
            class: base_class(&self.cfg, r.project.as_deref(), &account),
            tooling: false,
            account,
            instance: r.instance.clone(),
            account_id: r.account.clone(),
            kind: r.kind,
            project: r.project.clone(),
            project_source,
            cwd: r.cwd.clone(),
            branch: r.branch.clone(),
            title: r.title.clone(),
            summary: r.summary.clone(),
            needs_user: r.needs_user,
            needs_action_text: r.needs_action_text.clone(),
            first_prompt: r.first_prompt.clone(),
            last_prompt: r.last_prompt.clone(),
            last_reply: r.last_reply.clone(),
            created: r.created,
            last: r.last,
            last_message: r.last_message,
            last_prompt_at: r.last_prompt_at,
            turns: r.turns,
            archived: r.archived,
            dormant: r.dormant,
            outcome: r.outcome,
            error_kind: r.error_kind.clone(),
            api_status: r.api_status,
            resets_at: r.resets_at,
            prs: r.prs.clone(),
            pr_finished: None,
            parent_id: self.parent_of(&r.id, r.host_session_id.as_deref()),
            host_session_id: r.host_session_id.clone(),
            entrypoint: r.entrypoint.clone(),
            pid: r.pid,
            started: r.started,
            status_since: r.status_since,
            waiting_for: r.waiting_for.clone(),
        }
    }

    /// The desktop record behind a session row: by its id when the record's `sessionId` is the
    /// row's `host_session_id` (index rows, and live rows of the same session), else by
    /// `host_session_id` (a live process running under another record).
    fn meta_of(&self, of: &Session) -> Option<&desktop::Meta> {
        self.record_of(&of.id, of.host_session_id.as_deref())
    }

    fn record_of(&self, id: &str, host: Option<&str>) -> Option<&desktop::Meta> {
        match self.desktop.get(id) {
            Some(m) if m.desktop_id.as_deref() == host => Some(m),
            _ => {
                let host = host?;
                self.desktop.by_host().get(host).copied()
            }
        }
    }

    /// The id of the session that started this one: its record's `spawnedFrom.sessionId` as the
    /// id of the record that has it (in any instance); `None` when no record has it, or when it
    /// names the session itself.
    fn parent_of(&self, id: &str, host: Option<&str>) -> Option<String> {
        let parent = self.record_of(id, host)?.parent.as_deref()?;
        self.desktop
            .cli_of_host(parent)
            .filter(|cli| *cli != id)
            .map(str::to_owned)
    }
}

/// Whether a live row is the same session as the index row with its id (ccsession
/// `_same_session`): then the live row replaces the index row in a session list, as ccsession's
/// `read_all` lays the live status over it. Otherwise (a desktop transcript resumed from a
/// terminal) the index row stays as it is, dormant.
pub fn same_session(index: &Session, live: &Session) -> bool {
    rows::same_session(
        index.kind,
        index.host_session_id.as_deref(),
        live.host_session_id.as_deref(),
    )
}

/// The summary-run dir as given and as resolved (`realpath` of its longest existing ancestor, the
/// rest joined on): a run's cwd may be recorded either way (`/var` and `/private/var` on macOS).
fn summary_roots(dir: &Path) -> Vec<PathBuf> {
    let mut roots = vec![dir.to_path_buf()];
    let mut rest = Vec::new();
    let mut p = dir;
    let real = loop {
        if let Ok(real) = fs::canonicalize(p) {
            break Some(rest.iter().rev().fold(real, |acc: PathBuf, c| acc.join(c)));
        }
        match (p.parent(), p.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                p = parent;
            }
            _ => break None,
        }
    };
    if let Some(real) = real.filter(|r| *r != dir) {
        roots.push(real);
    }
    roots.retain(|r| !r.as_os_str().is_empty());
    roots
}

/// Whether a session whose cwd is `cwd` is a summary run: its cwd is a summary-run dir or inside
/// one (spec §2 Summaries).
fn summary_run(cwd: Option<&str>, roots: &[PathBuf]) -> bool {
    cwd.filter(|c| !c.is_empty())
        .is_some_and(|c| roots.iter().any(|r| Path::new(c).starts_with(r)))
}

impl SessionProvider for ClaudeCode {
    /// The CLI transcripts (`<claude_dir>/projects`) and, in each desktop data dir, the Code and
    /// Cowork record folders (Cowork's transcripts are inside its records' folders). The engine
    /// asks again every 2 s, so a desktop data dir that appears later is watched then.
    fn watch_roots(&self) -> Option<Vec<PathBuf>> {
        let mut roots = vec![self.cfg.claude_dir.join("projects")];
        for d in desktop::data_dirs(&self.cfg) {
            roots.push(d.join("claude-code-sessions"));
            roots.push(d.join("local-agent-mode-sessions"));
        }
        Some(roots)
    }

    fn provider(&self) -> ProviderId {
        crate::providers::claude_code::ID
    }

    /// ccsessiond `refresh_live` + `_rebuild`: the live files whose process is running, joined
    /// with their desktop record and laid over copies of their index rows.
    fn live(
        &mut self,
        platform: &dyn Platform,
        _procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        let mut failures = live::LiveFailures::default();
        let raw = live::read_live(
            &self.cfg.claude_dir.join("sessions"),
            platform,
            &mut self.live_cache,
            &mut failures,
        );
        self.stats.live_failures = failures.files;
        self.stats.live_skipped = failures.skipped;
        self.live_unreadable = failures.unreadable;
        self.set_unreadable();
        self.live_ids = raw.iter().map(|lv| lv.id.clone()).collect();
        let mut joined = rows::join_live(&raw, &self.desktop, &self.projects);
        let roots = summary_roots(&self.cfg.summary_dir);
        joined.retain(|lv| !summary_run(lv.cwd.as_deref(), &roots));
        let mut copies: HashMap<String, Row> = joined
            .iter()
            .filter_map(|lv| self.rows.get(&lv.id).map(|r| (lv.id.clone(), r.clone())))
            .collect();
        Ok(rows::live_rows(&mut copies, &joined)
            .iter()
            .map(|r| LiveSession {
                session: self.session(r),
                status: r.status.unwrap_or(LiveStatus::Unknown),
            })
            .collect())
    }

    /// ccsessiond `refresh_index`: every desktop record (re-read only when changed), then the
    /// transcripts and records whose signature changed, each transcript read from where its last
    /// read stopped. `Scan::Live` reads only the transcripts of the last `live()`'s sessions
    /// (ccsessiond `prime`'s `only`). The job takes the scan state (signatures, transcript scans,
    /// record cache); `live()` keeps using the rows and desktop index until `apply_index`.
    fn index_job(&mut self, scan: Scan) -> IndexJob {
        let job = IndexRun {
            full: scan == Scan::Full || !self.primed,
            only: (scan == Scan::Live).then(|| self.live_ids.clone()),
            cfg: self.cfg.clone(),
            projects: self.projects.clone(),
            files: std::mem::take(&mut self.files),
            scans: std::mem::take(&mut self.scans),
            cache: std::mem::take(&mut self.desktop_cache),
            // Kept by a full scan too: a file that panicked would panic again.
            faults: std::mem::take(&mut self.faults),
        };
        let job = if scan == Scan::Full {
            IndexRun {
                files: Files::new(),
                scans: HashMap::new(),
                cache: Cache::new(),
                ..job
            }
        } else {
            job
        };
        Box::new(move || Box::new(job.run()) as IndexResult)
    }

    fn apply_index(&mut self, result: IndexResult) -> Result<IndexDelta, ProviderError> {
        let done = *result
            .downcast::<IndexDone>()
            .map_err(|_| ProviderError::Format("index result from another provider".into()))?;
        let IndexDone {
            full,
            found,
            files,
            scans,
            cache,
            faults,
        } = done;
        self.scans = scans;
        self.desktop_cache = cache;
        self.faults = faults;
        let Found {
            desk,
            failures,
            scan: found,
        } = match found {
            Ok(f) => f,
            Err(panic) => {
                self.files = files;
                return Err(ProviderError::Panicked(panic));
            }
        };
        if full {
            self.rows.clear();
        }
        let mut changed = found.rows;
        // Summary runs (spec §2): never sessions; one that had a row (an older build) loses it.
        let roots = summary_roots(&self.cfg.summary_dir);
        let private: HashSet<String> = changed
            .iter()
            .filter(|(_, r)| summary_run(r.cwd.as_deref(), &roots))
            .map(|(id, _)| id.clone())
            .collect();
        changed.retain(|id, _| !private.contains(id));
        let files = found.files;
        self.scans
            .retain(|p, _| files.contains_key(&rows::FileKey::Transcript(p.clone())));
        // ccsessiond `_apply`: rows whose files are gone are removed. Here also (a divergence)
        // rows whose transcript, read again, no longer makes one.
        let present: HashSet<String> = files.keys().map(|k| k.id()).collect();
        let dropped: HashSet<&String> = found.dropped.iter().collect();
        let mut removed: Vec<String> = self
            .rows
            .keys()
            .filter(|id| {
                (!present.contains(*id) || dropped.contains(id) || private.contains(*id))
                    && !changed.contains_key(*id)
            })
            .cloned()
            .collect();
        removed.sort();
        for id in &removed {
            self.rows.remove(id);
        }
        let mut changed_ids: Vec<String> = changed.keys().cloned().collect();
        changed_ids.sort();
        self.rows.extend(changed);
        self.files = files;
        self.desktop = desk;
        self.primed = true;
        self.stats.transcripts = found.counts.transcripts;
        self.stats.scanned = found.counts.scanned;
        self.stats.desktop = self.desktop.len();
        self.stats.desktop_parsed = failures.parsed;
        self.stats.desktop_failures = failures.records;
        self.index_unreadable = failures.unreadable;
        self.index_unreadable.extend(found.counts.unreadable);
        self.set_unreadable();
        self.stats.bad_lines = self.scans.values().map(|s| s.bad_lines).sum();

        if full {
            let mut ids: Vec<&String> = self.rows.keys().collect();
            ids.sort();
            let sessions: Vec<Session> = ids
                .into_iter()
                .map(|id| self.session(&self.rows[id]))
                .collect();
            self.parents = sessions
                .iter()
                .map(|s| (s.id.clone(), s.parent_id.clone()))
                .collect();
            return Ok(IndexDelta {
                full: true,
                sessions,
                removed: Vec::new(),
            });
        }
        for id in &removed {
            self.parents.remove(id);
        }
        // Rows whose parent resolves differently now (SY-45), though their own files didn't change.
        let mut relinked: Vec<String> = self
            .rows
            .iter()
            .filter(|(id, r)| {
                !changed_ids.contains(id)
                    && self.parents.get(*id).cloned().flatten()
                        != self.parent_of(id, r.host_session_id.as_deref())
            })
            .map(|(id, _)| id.clone())
            .collect();
        relinked.sort();
        changed_ids.extend(relinked);
        let sessions: Vec<Session> = changed_ids
            .iter()
            .map(|id| self.session(&self.rows[id]))
            .collect();
        for s in &sessions {
            self.parents.insert(s.id.clone(), s.parent_id.clone());
        }
        Ok(IndexDelta {
            full: false,
            sessions,
            removed,
        })
    }

    fn index_faults(&self) -> Vec<String> {
        let transcripts = self.faults.transcripts.iter().map(|(p, (_, m))| (p, m));
        let records = self.faults.records.iter().map(|(p, (_, m))| (p, m));
        let mut out: Vec<String> = transcripts
            .chain(records)
            .map(|(p, m)| format!("{}: panicked: {m}", p.display()))
            .collect();
        out.sort();
        out
    }

    /// ccsessiond `prose` over the session's transcript (`prose_at`).
    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        match self.rows.get(id).and_then(|r| r.transcript.as_deref()) {
            Some(path) => prose_at(path),
            None => Ok(Vec::new()),
        }
    }

    /// The session's transcript; for one the index has no transcript for (a live session not
    /// indexed yet), `<claude_dir>/projects` to look for it in when read.
    fn prose_source(&self, of: &Session) -> Option<ProseSource> {
        let known = self.rows.get(&of.id).and_then(|r| r.transcript.clone());
        Some(ProseSource {
            provider: crate::providers::claude_code::ID,
            search: known.is_none(),
            path: known.unwrap_or_else(|| self.cfg.claude_dir.join("projects")),
            id: of.id.clone(),
        })
    }

    /// ccsession `owner.resolve` for one session: the record's data dir, and that instance's
    /// main pid (the live process's ppid chain first, else the data dir's running instance).
    fn owner(&self, of: &Session, procs: &[ProcInfo]) -> Option<Owner> {
        self.owners(&[of], procs).pop().flatten()
    }

    /// `owner` for each session, with the process table worked out once (and only when a
    /// desktop session needs it).
    fn owners(&self, of: &[&Session], procs: &[ProcInfo]) -> Vec<Option<Owner>> {
        let mut table: Option<owner::OwnerTable> = None;
        of.iter()
            .map(|s| {
                if s.kind == SessionKind::Cli {
                    return None;
                }
                let meta = self.meta_of(s)?;
                let data_dir = pytext::normpath(&meta.data_dir);
                let table = table.get_or_insert_with(|| {
                    let default = owner::default_data_dir(&self.cfg.claude_data_root);
                    owner::OwnerTable::new(procs, &default)
                });
                Some(Owner {
                    pid: table.resolve(&data_dir, s.pid),
                    data_dir: Some(PathBuf::from(data_dir)),
                })
            })
            .collect()
    }

    /// CLI sessions only: desktop sessions open in their owning instance instead. An id starting
    /// with `-` would be read as an option, so it has no resume command (`resume_in_cwd`).
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        if s.kind != SessionKind::Cli {
            return None;
        }
        let claude = program(&self.cfg, crate::providers::claude_code::ID, "claude");
        resume_in_cwd(s, vec![claude, "--resume".into(), s.id.clone()])
    }

    /// ccsession's `_record`: the desktop record whose `cliSessionId` is the session's id (code
    /// and Cowork alike); CLI sessions have none.
    fn record(&self, of: &Session) -> Option<PathBuf> {
        self.desktop.get(&of.id).map(|m| m.path.clone())
    }
}

/// ccsessiond `prose` over one transcript: user prompts and assistant prose, without tool calls,
/// results, thinking, command or system entries, or API error notices.
pub(crate) fn prose_at(path: &Path) -> Result<Vec<ProseEntry>, ProviderError> {
    let mut r = BufReader::new(super::open_regular(path)?);
    let mut raw = Vec::new();
    let mut out = Vec::new();
    loop {
        raw.clear();
        if r.read_until(b'\n', &mut raw)? == 0 {
            break;
        }
        prose_line(raw.strip_suffix(b"\n").unwrap_or(&raw), &mut |e| {
            out.push(e)
        });
    }
    Ok(out)
}

/// The turns of one transcript line (its newline removed), for `prose_at` and the drawer's
/// bounded read (`prose_tail`).
pub(crate) fn prose_line(raw: &[u8], out: &mut dyn FnMut(ProseEntry)) {
    // Python's text mode: universal newlines, so a lone `\r` also ends a line.
    let chunk = String::from_utf8_lossy(raw);
    let chunk = chunk.strip_suffix('\r').unwrap_or(&chunk);
    for line in chunk.split('\r') {
        if let Some(entry) = prose_entry(line) {
            out(entry);
        }
    }
}

/// A session's transcript under `projects` (`<claude_dir>/projects`): `<dir>/<id>.jsonl` in the
/// first project dir that has it. None when there is none, or `id` can't name a file.
pub(crate) fn find_transcript(projects: &Path, id: &str) -> Option<PathBuf> {
    if !super::file_safe_id(id) {
        return None;
    }
    let name = format!("{id}.jsonl");
    let mut dirs: Vec<PathBuf> = fs::read_dir(projects)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .collect();
    dirs.sort();
    dirs.into_iter()
        .map(|d| d.join(&name))
        .find(|p| fs::metadata(p).is_ok_and(|m| m.is_file()))
}

/// One transcript line as `prose` keeps it: a user prompt or assistant prose, else `None`.
fn prose_entry(line: &str) -> Option<ProseEntry> {
    let e = pyjson::loads_wanted(line, transcript::ENTRY).ok()?;
    let d = Some(&e);
    if !e.is_obj()
        || pyjson::get_truthy(d, "isSidechain")
        || pyjson::get_truthy(d, "isMeta")
        || pyjson::get_truthy(d, "isApiErrorMessage")
    {
        return None;
    }
    let role = match pyjson::get_str(d, "type") {
        Some("user") => ProseRole::User,
        Some("assistant") => ProseRole::Assistant,
        _ => return None,
    };
    let msg = pyjson::get(d, "message").filter(|m| m.is_obj());
    let txt = transcript::text_of(pyjson::get(msg, "content"));
    let txt = pytext::strip(&txt);
    let txt = match role {
        ProseRole::User => transcript::unwrap_context(txt),
        ProseRole::Assistant => txt,
    };
    if txt.is_empty()
        || (role == ProseRole::User
            && (txt.starts_with('<') || txt.starts_with(transcript::INTERRUPTED)))
    {
        return None;
    }
    Some(ProseEntry {
        role,
        text: txt.to_owned(),
        at: pytext::iso_ms_json(pyjson::get(d, "timestamp")),
    })
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;
    use crate::engine::Engine;
    use crate::model::Paths;
    use crate::platform::native;
    use pyjson::TEST_PANIC;

    /// A temp home, removed on drop.
    struct Home(PathBuf);

    impl Home {
        fn new(tag: &str) -> Home {
            let dir =
                std::env::temp_dir().join(format!("switchyard-cc-{}-{tag}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Home(dir)
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn line(text: &str) -> String {
        format!(
            "{{\"type\": \"user\", \"timestamp\": \"2026-10-01T12:00:00.000Z\", \
             \"message\": {{\"role\": \"user\", \"content\": \"{text}\"}}}}\n"
        )
    }

    fn ids(d: &IndexDelta) -> Vec<&str> {
        d.sessions.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn a_file_whose_read_panics_is_skipped_until_it_changes() {
        let home = Home::new("faults");
        let cfg = Config::defaults(&Paths {
            home: home.0.clone(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        let projects = cfg.claude_dir.join("projects/-p");
        let records = cfg
            .claude_data_root
            .join("Claude/claude-code-sessions/acct/org");
        fs::create_dir_all(&projects).unwrap();
        fs::create_dir_all(&records).unwrap();
        let (good, bad) = (projects.join("s-good.jsonl"), projects.join("s-bad.jsonl"));
        let record = records.join("local_bad.json");
        fs::write(&good, line("hello")).unwrap();
        fs::write(&bad, line("hello") + &line(TEST_PANIC)).unwrap();
        let rec = format!("{{\"cliSessionId\": \"s-rec\", \"title\": \"{TEST_PANIC}\"}}");
        fs::write(&record, rec).unwrap();

        let mut p = ClaudeCode::new(&cfg);
        let first = p.index(Scan::Changed).unwrap();
        assert!(first.full);
        assert_eq!(ids(&first), ["s-good"]);
        let faults = p.index_faults();
        assert_eq!(faults.len(), 2, "{faults:?}");
        for (f, path) in faults.iter().zip([&bad, &record]) {
            let want = format!("{}: panicked: a test panic in the parser", path.display());
            assert_eq!(*f, want);
        }

        // The other files go on being indexed; the faulted ones aren't read again.
        let mut f = fs::OpenOptions::new().append(true).open(&good).unwrap();
        f.write_all(line("again").as_bytes()).unwrap();
        let next = p.index(Scan::Changed).unwrap();
        assert_eq!(ids(&next), ["s-good"]);
        assert_eq!((p.stats().scanned, p.stats().desktop_parsed), (1, 0));
        assert_eq!(p.index_faults(), faults);
        // A full scan doesn't read them either.
        assert_eq!(ids(&p.index(Scan::Full).unwrap()), ["s-good"]);
        assert_eq!(p.index_faults(), faults);

        // Through the engine: indexed, and reported.
        let mut engine = Engine::with_providers(native(), vec![Box::new(ClaudeCode::new(&cfg))]);
        engine.set_inline_index(true);
        let now = std::time::Instant::now();
        engine.prime(now);
        engine.index_now(now).unwrap();
        let snap = engine.snapshot();
        let indexed: Vec<&str> = snap
            .sessions
            .iter()
            .map(|r| r.session.id.as_str())
            .collect();
        assert_eq!(indexed, ["s-good"]);
        assert_eq!(
            engine.errors(),
            [format!(
                "claude_code index files: skipped until changed: {}",
                faults.join("; ")
            )]
        );

        // Changed: read again.
        fs::write(&bad, line("fixed")).unwrap();
        fs::write(&record, "{\"cliSessionId\": \"s-rec\"}").unwrap();
        let fixed = p.index(Scan::Changed).unwrap();
        assert_eq!(ids(&fixed), ["s-bad", "s-rec"]);
        assert!(p.index_faults().is_empty());
    }
}
