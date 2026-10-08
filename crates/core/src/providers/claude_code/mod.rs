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
//!
//! Deliberate differences from ccsession:
//! - `needs_user` prefers `postTurnSummary.needs_action` (current records), with `needs_user` as
//!   the fallback (fixture `divergences/needs-action`).
//! - Linux `procStart` is `/proc/<pid>/stat` field 22, compared exactly; the Linux desktop main
//!   process is matched by executable (phase 0 R2).
//! - Malformed files and values ccsession would crash on (a live file or record that isn't an
//!   object, a non-string cwd or timestamp) are skipped or read as missing, and counted.
//! - Directory listings are sorted (Python's glob returns directory order).
//! - `machine` is left empty: the engine stamps it. `class` is the base rule
//!   (`classify::base_class`); the engine applies the per-project flip.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use super::{
    IndexDelta, IndexJob, IndexResult, Owner, ProseEntry, ProseRole, ProviderError, ResumeCmd,
    Scan, SessionProvider, program, resume_in_cwd,
};
use crate::classify::base_class;
use crate::model::{
    Config, LiveSession, LiveStatus, ProjectSource, Provider, Session, SessionKind,
};
use crate::platform::{Platform, ProcInfo};

mod desktop;
mod live;
mod owner;
// Public (hidden) for the fixture runner, which writes case files as Python's `json.dumps` does.
#[doc(hidden)]
pub mod pyjson;
mod pytext;
mod rows;
mod transcript;

use desktop::{Cache, DesktopIndex};
use rows::{Files, Row};
use transcript::TranscriptScan;

/// What the provider failed to read, for health reporting. Nothing here stops a read: a bad file
/// or line is skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReadStats {
    /// Transcripts found by the last index scan.
    pub transcripts: usize,
    /// Transcripts the last index scan read (changed ones).
    pub scanned: usize,
    /// Desktop records with a `cliSessionId`, as of the last index scan.
    pub desktop: usize,
    /// Live files the last `live()` couldn't parse (not JSON, or not an object).
    pub live_failures: Vec<PathBuf>,
    /// Desktop records the last index scan couldn't parse.
    pub desktop_failures: Vec<PathBuf>,
    /// Transcript lines that weren't a JSON object, over the transcripts' current scans.
    pub bad_lines: u64,
}

#[derive(Debug, Clone)]
pub struct ClaudeCode {
    cfg: Config,
    /// `projects_root` as ccsession holds it (text).
    root: String,
    files: Files,
    scans: HashMap<PathBuf, TranscriptScan>,
    desktop_cache: Cache,
    desktop: DesktopIndex,
    /// The index rows, without a live overlay.
    rows: HashMap<String, Row>,
    primed: bool,
    stats: ReadStats,
    /// Session ids of the last `live()` read's files, for `Scan::Live`.
    live_ids: HashSet<String>,
}

/// One detached index scan (`index_job`): the scan state it took from the provider.
struct IndexRun {
    full: bool,
    only: Option<HashSet<String>>,
    cfg: Config,
    root: String,
    files: Files,
    scans: HashMap<PathBuf, TranscriptScan>,
    cache: Cache,
}

/// What an `IndexRun` read, with the scan state to hand back.
struct IndexDone {
    full: bool,
    desk: DesktopIndex,
    failures: Vec<PathBuf>,
    changed: HashMap<String, Row>,
    files: Files,
    counts: rows::ScanCounts,
    scans: HashMap<PathBuf, TranscriptScan>,
    cache: Cache,
}

impl IndexRun {
    fn run(mut self) -> IndexDone {
        let mut failures = Vec::new();
        let dirs = desktop::data_dirs(&self.cfg);
        let desk = desktop::read_desktop_index(&dirs, &mut self.cache, &mut failures);
        let (changed, files, counts) = rows::scan_index(
            &self.cfg.claude_dir,
            &self.root,
            &desk,
            &self.files,
            &mut self.scans,
            self.only.as_ref(),
        );
        IndexDone {
            full: self.full,
            desk,
            failures,
            changed,
            files,
            counts,
            scans: self.scans,
            cache: self.cache,
        }
    }
}

impl ClaudeCode {
    pub fn new(cfg: &Config) -> Self {
        ClaudeCode {
            cfg: cfg.clone(),
            root: pytext::text(&cfg.projects_root),
            files: Files::new(),
            scans: HashMap::new(),
            desktop_cache: Cache::new(),
            desktop: DesktopIndex::default(),
            rows: HashMap::new(),
            primed: false,
            stats: ReadStats::default(),
            live_ids: HashSet::new(),
        }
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
            provider: Provider::ClaudeCode,
            machine: String::new(),
            class: base_class(&self.cfg, r.project.as_deref(), &account),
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
            first_prompt: r.first_prompt.clone(),
            last_prompt: r.last_prompt.clone(),
            last_reply: r.last_reply.clone(),
            created: r.created,
            last: r.last,
            turns: r.turns,
            archived: r.archived,
            dormant: r.dormant,
            outcome: r.outcome,
            error_kind: r.error_kind.clone(),
            api_status: r.api_status,
            resets_at: r.resets_at,
            prs: r.prs.clone(),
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
        match self.desktop.get(&of.id) {
            Some(m) if m.desktop_id == of.host_session_id => Some(m),
            _ => {
                let host = of.host_session_id.as_deref()?;
                self.desktop.by_host().get(host).copied()
            }
        }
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

impl SessionProvider for ClaudeCode {
    fn provider(&self) -> Provider {
        Provider::ClaudeCode
    }

    /// ccsessiond `refresh_live` + `_rebuild`: the live files whose process is running, joined
    /// with their desktop record and laid over copies of their index rows.
    fn live(
        &mut self,
        platform: &dyn Platform,
        _procs: &[ProcInfo],
    ) -> Result<Vec<LiveSession>, ProviderError> {
        let mut failures = Vec::new();
        let raw = live::read_live(
            &self.cfg.claude_dir.join("sessions"),
            platform,
            &mut failures,
        );
        self.stats.live_failures = failures;
        self.live_ids = raw.iter().map(|lv| lv.id.clone()).collect();
        let joined = rows::join_live(&raw, &self.desktop, &self.root);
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
            root: self.root.clone(),
            files: std::mem::take(&mut self.files),
            scans: std::mem::take(&mut self.scans),
            cache: std::mem::take(&mut self.desktop_cache),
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
            desk,
            failures,
            changed,
            files,
            counts,
            scans,
            cache,
        } = done;
        self.scans = scans;
        self.desktop_cache = cache;
        if full {
            self.rows.clear();
        }
        self.scans
            .retain(|p, _| files.contains_key(&rows::FileKey::Transcript(p.clone())));
        // ccsessiond `_apply`: rows whose files are gone are removed.
        let present: std::collections::HashSet<String> = files.keys().map(|k| k.id()).collect();
        let mut removed: Vec<String> = self
            .rows
            .keys()
            .filter(|id| !present.contains(*id) && !changed.contains_key(*id))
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
        self.stats.transcripts = counts.transcripts;
        self.stats.scanned = counts.scanned;
        self.stats.desktop = self.desktop.len();
        self.stats.desktop_failures = failures;
        self.stats.bad_lines = self.scans.values().map(|s| s.bad_lines).sum();

        if full {
            let mut ids: Vec<&String> = self.rows.keys().collect();
            ids.sort();
            return Ok(IndexDelta {
                full: true,
                sessions: ids
                    .into_iter()
                    .map(|id| self.session(&self.rows[id]))
                    .collect(),
                removed: Vec::new(),
            });
        }
        Ok(IndexDelta {
            full: false,
            sessions: changed_ids
                .iter()
                .map(|id| self.session(&self.rows[id]))
                .collect(),
            removed,
        })
    }

    /// ccsessiond `prose`: user prompts and assistant prose, without tool calls, results,
    /// thinking, command or system entries, or API error notices.
    fn prose(&self, id: &str) -> Result<Vec<ProseEntry>, ProviderError> {
        let Some(path) = self.rows.get(id).and_then(|r| r.transcript.as_ref()) else {
            return Ok(Vec::new());
        };
        let bytes = fs::read(path)?;
        let text = String::from_utf8_lossy(&bytes);
        // Python's text mode: universal newlines.
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let mut out = Vec::new();
        for line in text.split_inclusive('\n') {
            let Ok(e) = pyjson::loads(line) else { continue };
            let d = Some(&e);
            if !e.is_obj()
                || pyjson::get_truthy(d, "isSidechain")
                || pyjson::get_truthy(d, "isMeta")
                || pyjson::get_truthy(d, "isApiErrorMessage")
            {
                continue;
            }
            let role = match pyjson::get_str(d, "type") {
                Some("user") => ProseRole::User,
                Some("assistant") => ProseRole::Assistant,
                _ => continue,
            };
            let msg = pyjson::get(d, "message").filter(|m| m.is_obj());
            let txt = transcript::text_of(pyjson::get(msg, "content"));
            let txt = pytext::strip(&txt);
            if txt.is_empty()
                || (role == ProseRole::User
                    && (txt.starts_with('<') || txt.starts_with(transcript::INTERRUPTED)))
            {
                continue;
            }
            out.push(ProseEntry {
                role,
                text: txt.to_owned(),
                at: pytext::iso_ms_json(pyjson::get(d, "timestamp")),
            });
        }
        Ok(out)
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

    /// CLI sessions only: desktop sessions open in their owning instance instead.
    fn resume_cmd(&self, s: &Session) -> Option<ResumeCmd> {
        if s.kind != SessionKind::Cli {
            return None;
        }
        let claude = program(&self.cfg, Provider::ClaudeCode, "claude");
        resume_in_cwd(s, vec![claude, "--resume".into(), s.id.clone()])
    }
}
