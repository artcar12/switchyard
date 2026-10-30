//! Session rows (ccsession `project_of`, `attribute_project`, `build_session`, `scan_index`,
//! `join_live`, `_lay_over`, `_same_session`, `live_rows`): the index rows from transcripts and
//! desktop records, and the live rows laid over them.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use super::desktop::{DesktopIndex, Meta};
use super::live::LiveFile;
use super::pytext::{clip, glob1};
use super::transcript::{Facts, TranscriptScan, stem};
use crate::constants::{MIN_PATH_MENTIONS, PROMPT_CLIP, TITLE_CLIP};
use crate::model::{LiveStatus, Outcome, Pr, ProjectSource, SessionKind};

/// One session row, as ccsession's reader builds it: the public Session v1 fields plus the
/// private ones (`_error_newest`, `_agents`, paths) the live overlay and the actions need.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Row {
    pub id: String,
    pub instance: Option<String>,
    /// The account-id folder of the desktop record.
    pub account: Option<String>,
    pub kind: SessionKind,
    pub project: Option<String>,
    /// `None` for a live row with no index row (ccsession leaves the key out).
    pub project_source: Option<ProjectSource>,
    pub cwd: Option<String>,
    pub branch: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub needs_user: Option<bool>,
    pub needs_action_text: Option<String>,
    pub first_prompt: Option<String>,
    pub last_prompt: Option<String>,
    pub last_reply: Option<String>,
    pub created: Option<i64>,
    pub last: Option<i64>,
    /// The transcript's last real message (`Facts::last_message`).
    pub last_message: Option<i64>,
    /// The transcript's last real prompt (`Facts::last_prompt_at`).
    pub last_prompt_at: Option<i64>,
    pub turns: u32,
    pub archived: bool,
    pub prs: Vec<Pr>,
    pub host_session_id: Option<String>,
    /// `owner.data_dir` before owner resolution: the record's data dir.
    pub owner_dir: Option<String>,
    pub status: Option<LiveStatus>,
    pub status_since: Option<i64>,
    pub dormant: bool,
    pub outcome: Outcome,
    pub error_kind: Option<String>,
    pub api_status: Option<u16>,
    pub resets_at: Option<i64>,
    pub waiting_for: Option<String>,
    pub pid: Option<u32>,
    pub started: Option<i64>,
    pub entrypoint: Option<String>,
    // Private.
    pub error_newest: bool,
    pub error_at: Option<i64>,
    pub agents: Vec<Option<i64>>,
    pub agents_done_at: Option<i64>,
    pub transcript: Option<PathBuf>,
    pub record: Option<PathBuf>,
}

/// Where projects are: `Config::projects_root` as text, and the worktree folders folded back into
/// their repo (`Config::worktree_dirs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Projects {
    pub root: String,
    pub worktree_dirs: Vec<String>,
}

impl Projects {
    pub(crate) fn new(cfg: &crate::model::Config) -> Projects {
        Projects {
            root: super::pytext::text(&cfg.projects_root),
            worktree_dirs: cfg.worktree_dirs(),
        }
    }
}

/// ccsession `project_of`: the first path segment under the projects root, with
/// `<repo>/<worktree dir>/<x>` folded back into its repo, for each of `worktree_dirs`. `None` for
/// the root itself or outside it.
pub(crate) fn project_of(cwd: Option<&str>, projects: &Projects) -> Option<String> {
    let mut cwd = cwd.filter(|c| !c.is_empty())?;
    for d in &projects.worktree_dirs {
        let d = format!("/{}/", d.trim_matches('/'));
        cwd = cwd.split(d.as_str()).next().unwrap_or(cwd);
    }
    let cwd = cwd.trim_end_matches('/');
    let root = format!("{}/", projects.root.trim_end_matches('/'));
    let rest = cwd.strip_prefix(&root)?;
    let first = rest.split('/').next().unwrap_or("");
    (!first.is_empty()).then(|| first.to_owned())
}

/// ccsession `attribute_project`: the cwd's project, else the repo the main thread's tool calls
/// mention most (first mentioned on a tie), if its dir exists and it has at least
/// `MIN_PATH_MENTIONS`.
fn attribute_project(
    scan: &Facts,
    cwd: Option<&str>,
    projects: &Projects,
) -> (Option<String>, ProjectSource) {
    if let Some(p) = project_of(cwd, projects) {
        return (Some(p), ProjectSource::Cwd);
    }
    let mut best: Option<&(String, u32)> = None;
    for m in &scan.mentions {
        if Path::new(&projects.root).join(&m.0).is_dir() && best.is_none_or(|b| m.1 > b.1) {
            best = Some(m);
        }
    }
    match best {
        Some((p, n)) if *n >= MIN_PATH_MENTIONS => (Some(p.clone()), ProjectSource::Mentions),
        _ => (None, ProjectSource::None),
    }
}

/// `a or b` for optional strings: `a` when non-empty, else `b` as it is (`""` stays `""`).
fn or_text(a: Option<&str>, b: Option<&str>) -> Option<String> {
    a.filter(|s| !s.is_empty()).or(b).map(str::to_owned)
}

/// `a or b` for optional numbers (0 is false).
fn or_num(a: Option<i64>, b: Option<i64>) -> Option<i64> {
    a.filter(|&v| v != 0).or(b.filter(|&v| v != 0))
}

/// ccsession `build_session`: one index row from a transcript scan and its desktop record.
pub(crate) fn build_session(scan: &Facts, meta: Option<&Meta>, projects: &Projects) -> Row {
    let m = meta;
    let cwd = or_text(m.and_then(|m| m.cwd.as_deref()), scan.cwd.as_deref());
    let (project, source) = attribute_project(scan, cwd.as_deref(), projects);
    let title = or_text(m.and_then(|m| m.title.as_deref()), scan.title.as_deref());
    let err = scan.error.as_ref();
    let turns = if scan.turns != 0 {
        scan.turns
    } else {
        // `meta.turns` is completedTurns through to_ms: any integer; negative ones read as 0.
        m.and_then(|m| m.turns)
            .map_or(0, |t| u32::try_from(t.max(0)).unwrap_or(u32::MAX))
    };
    Row {
        id: scan.id.clone(),
        instance: m.map(|m| m.instance.clone()),
        account: m.map(|m| m.account.clone()),
        kind: m.map_or(SessionKind::Cli, |m| m.kind),
        project,
        project_source: Some(source),
        cwd,
        branch: or_text(
            scan.branch.as_deref(),
            m.and_then(|m| m.last_branch.as_deref()),
        ),
        title: title
            .filter(|t| !t.is_empty())
            .map(|t| clip(Some(&t), TITLE_CLIP)),
        summary: m.and_then(|m| m.summary.clone()),
        needs_user: m.and_then(|m| m.needs_user),
        needs_action_text: m.and_then(|m| m.needs_action_text.clone()),
        first_prompt: Some(clip(
            or_text(
                scan.first_prompt.as_deref(),
                m.and_then(|m| m.initial.as_deref()),
            )
            .as_deref(),
            PROMPT_CLIP,
        )),
        last_prompt: Some(clip(scan.last_prompt.as_deref(), PROMPT_CLIP)),
        last_reply: Some(clip(scan.last_reply.as_deref(), PROMPT_CLIP)),
        created: or_num(m.and_then(|m| m.created), scan.created),
        last: [m.and_then(|m| m.last), scan.last]
            .into_iter()
            .flatten()
            .filter(|&v| v != 0)
            .max(),
        last_message: scan.last_message.filter(|&v| v != 0),
        last_prompt_at: scan.last_prompt_at.filter(|&v| v != 0),
        turns,
        archived: m.is_some_and(|m| m.archived),
        prs: m.map(|m| m.prs.clone()).unwrap_or_default(),
        host_session_id: m.and_then(|m| m.desktop_id.clone()),
        owner_dir: m.map(|m| m.data_dir.clone()).filter(|d| !d.is_empty()),
        status: None,
        status_since: None,
        dormant: m.is_some(),
        outcome: scan.outcome,
        error_kind: err.and_then(|e| e.kind.clone()),
        api_status: err.and_then(|e| e.api_status),
        resets_at: err.and_then(|e| e.resets_at),
        waiting_for: None,
        pid: None,
        started: None,
        entrypoint: None,
        error_newest: scan.error_newest,
        error_at: err.and_then(|e| e.at),
        agents: scan.agents.clone(),
        agents_done_at: scan.agents_done_at,
        transcript: scan.path.clone(),
        record: m.map(|m| m.path.clone()),
    }
}

/// What a file contributes to the index, for change detection (ccsession `scan_index`'s
/// `files`): a transcript by path, a desktop record without a transcript by session id.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum FileKey {
    Transcript(PathBuf),
    Desktop(String),
}

impl FileKey {
    /// The session id the file stands for.
    pub(crate) fn id(&self) -> String {
        match self {
            FileKey::Transcript(p) => stem(p),
            FileKey::Desktop(id) => id.clone(),
        }
    }
}

/// `[int(mtime), size, record mtime or 0]` for a transcript; `[record mtime]` for a record alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileSig {
    Transcript(i64, u64, i128),
    Desktop(i128),
}

pub(crate) type Files = HashMap<FileKey, FileSig>;

/// Transcripts whose read panicked: the signature they had then and the panic's message. Each is
/// skipped until its signature changes.
pub(crate) type Faults = HashMap<PathBuf, (FileSig, String)>;

/// Counts from one index scan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ScanCounts {
    pub transcripts: usize,
    pub scanned: usize,
    /// Dirs that couldn't be listed and files that couldn't be stat'ed or read (not missing ones):
    /// what the index had from them is kept.
    pub unreadable: Vec<PathBuf>,
}

/// What one index scan found.
#[derive(Debug, Clone, Default)]
pub(crate) struct ScanResult {
    /// Rows for the transcripts and records whose signature changed.
    pub rows: HashMap<String, Row>,
    /// The signature of every file the index now stands on.
    pub files: Files,
    /// Ids whose transcript was read again and now makes no row (no turns, no record).
    pub dropped: Vec<String>,
    pub counts: ScanCounts,
}

/// `<claude_dir>/projects/*/*.jsonl`, then each Cowork record's own
/// `<record dir>/.claude/projects/*/*.jsonl`. Dirs that couldn't be listed go to `failed`.
fn transcript_paths(
    claude_dir: &Path,
    desktop: &DesktopIndex,
    failed: &mut Vec<PathBuf>,
) -> Vec<PathBuf> {
    let mut jsonl = |root: &Path| -> Vec<PathBuf> {
        let mut out = Vec::new();
        for d in glob1(root, "", "", true, failed) {
            out.extend(glob1(&d, "", ".jsonl", false, failed));
        }
        out
    };
    let mut out = jsonl(&claude_dir.join("projects"));
    for (_, meta) in desktop.iter() {
        if let Some(dir) = &meta.cowork_dir {
            out.extend(jsonl(&dir.join(".claude").join("projects")));
        }
    }
    out
}

/// A file that exists but can't be stat'ed or read (unlike one that is gone).
fn unreadable(e: &std::io::Error) -> bool {
    e.kind() != std::io::ErrorKind::NotFound
}

/// ccsession `scan_index` with `files` and `scans` kept between calls (the daemon's
/// `refresh_index`): rows for every transcript or record whose signature changed since `files`,
/// and the new `files`. A transcript is read from where its `TranscriptScan` stopped. `only` (a
/// set of session ids) skips every other transcript.
///
/// Unlike ccsession, a transcript under a dir that can't be listed, or one that can't be stat'ed
/// or read, keeps its previous signature (and so its row and scan state) instead of dropping out
/// of the index for a scan. A transcript whose read panics is in `faults` and keeps what the
/// index had from it until its signature changes; the scan goes on with the others.
pub(crate) fn scan_index(
    claude_dir: &Path,
    projects: &Projects,
    desktop: &DesktopIndex,
    files: &Files,
    scans: &mut HashMap<PathBuf, TranscriptScan>,
    faults: &mut Faults,
    only: Option<&HashSet<String>>,
) -> ScanResult {
    let mut out = ScanResult::default();
    let mut have: HashSet<String> = HashSet::new();
    let mut failed = Vec::new();
    // Faulted transcripts this scan skipped or saw panic.
    let mut faulted: HashSet<PathBuf> = HashSet::new();
    let skipped = |p: &Path| only.is_some_and(|o| !o.contains(&stem(p)));
    let paths = transcript_paths(claude_dir, desktop, &mut failed);
    for p in paths {
        // ccsession `only`: other transcripts are left out of the returned files, so the next
        // call reads them.
        if skipped(&p) {
            continue;
        }
        out.counts.transcripts += 1;
        let sid = stem(&p);
        let key = FileKey::Transcript(p.clone());
        // Keeps what the index had for this file (nothing if it had nothing).
        let keep = |out: &mut ScanResult, have: &mut HashSet<String>| {
            if let Some(old) = files.get(&key) {
                out.files.insert(key.clone(), *old);
                have.insert(sid.clone());
            }
        };
        let md = match fs::metadata(&p) {
            Ok(md) => md,
            Err(e) => {
                if unreadable(&e) {
                    out.counts.unreadable.push(p.clone());
                    keep(&mut out, &mut have);
                }
                continue;
            }
        };
        // A FIFO, socket or device named *.jsonl is not a transcript (reading one could block).
        if !md.is_file() {
            continue;
        }
        have.insert(sid.clone());
        let meta = desktop.get(&sid);
        let sig = FileSig::Transcript(md.mtime(), md.size(), meta.map_or(0, |m| m.mtime));
        if files.get(&key) == Some(&sig) {
            out.files.insert(key, sig);
            continue;
        }
        if faults.get(&p).is_some_and(|(at, _)| *at == sig) {
            // Its read panicked at this signature: as it was, until it changes.
            faulted.insert(p.clone());
            have.remove(&sid);
            keep(&mut out, &mut have);
            continue;
        }
        let resume = scans
            .get(&p)
            .is_some_and(|ts| !ts.stale(md.ino(), md.size()));
        let mut ts = if resume {
            scans
                .remove(&p)
                .unwrap_or_else(|| TranscriptScan::new(&p, &projects.root))
        } else {
            // A replaced scan stays until the new one has read the file.
            TranscriptScan::new(&p, &projects.root)
        };
        let read = catch_unwind(AssertUnwindSafe(|| {
            ts.read(false)?;
            let facts = ts.facts();
            Ok((facts.turns != 0 || meta.is_some()).then(|| build_session(&facts, meta, projects)))
        }));
        let read: std::io::Result<Option<Row>> = match read {
            Ok(read) => read,
            Err(panic) => {
                // The scan state is dropped (the next read starts over).
                faults.insert(p.clone(), (sig, crate::providers::panic_message(&*panic)));
                faulted.insert(p.clone());
                have.remove(&sid);
                keep(&mut out, &mut have);
                continue;
            }
        };
        let row = match read {
            Ok(row) => row,
            Err(e) => {
                if resume {
                    // Lines read before the error stay read.
                    scans.insert(p.clone(), ts);
                }
                if unreadable(&e) {
                    out.counts.unreadable.push(p.clone());
                    keep(&mut out, &mut have);
                } else {
                    have.remove(&sid);
                }
                continue;
            }
        };
        scans.insert(p.clone(), ts);
        out.files.insert(key, sig);
        out.counts.scanned += 1;
        match row {
            Some(row) => {
                out.rows.insert(sid, row);
            }
            None => out.dropped.push(sid),
        }
    }
    faults.retain(|p, _| {
        faulted.contains(p) || skipped(p) || failed.iter().any(|d| p.starts_with(d))
    });
    // Transcripts under a dir that couldn't be listed: as they were.
    for (key, sig) in files {
        if let FileKey::Transcript(p) = key
            && !out.files.contains_key(key)
            && !skipped(p)
            && failed.iter().any(|d| p.starts_with(d))
        {
            out.files.insert(key.clone(), *sig);
            have.insert(stem(p));
        }
    }
    out.counts.unreadable.extend(failed);
    // Desktop records whose transcript is gone still get a row (title, dates, summary).
    for (cli, meta) in desktop.iter() {
        if have.contains(cli) {
            continue;
        }
        let key = FileKey::Desktop(cli.to_owned());
        let sig = FileSig::Desktop(meta.mtime);
        out.files.insert(key.clone(), sig);
        if files.get(&key) == Some(&sig) {
            continue;
        }
        let turns = meta
            .turns
            .filter(|&t| t != 0)
            .map_or(0, |t| u32::try_from(t.max(0)).unwrap_or(u32::MAX));
        out.rows.insert(
            cli.to_owned(),
            build_session(&Facts::bare(cli, turns), Some(meta), projects),
        );
    }
    out
}

/// ccsession `join_live`: a live row per live file, with the desktop record its
/// `hostSessionId` names and the project.
pub(crate) fn join_live(
    live: &[LiveFile],
    desktop: &DesktopIndex,
    projects: &Projects,
) -> Vec<Row> {
    let by_host = desktop.by_host();
    live.iter()
        .map(|lv| {
            let meta: Option<&Meta> = lv
                .host_session_id
                .as_deref()
                .and_then(|h| by_host.get(h).copied());
            let m = meta;
            Row {
                id: lv.id.clone(),
                instance: m.map(|m| m.instance.clone()),
                account: m.map(|m| m.account.clone()),
                kind: m.map_or(SessionKind::Cli, |m| m.kind),
                project: project_of(
                    or_text(m.and_then(|m| m.cwd.as_deref()), lv.cwd.as_deref()).as_deref(),
                    projects,
                ),
                project_source: None,
                cwd: lv.cwd.clone(),
                branch: None,
                title: or_text(m.and_then(|m| m.title.as_deref()), lv.title.as_deref()),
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
                archived: m.is_some_and(|m| m.archived),
                prs: Vec::new(),
                host_session_id: lv.host_session_id.clone(),
                owner_dir: m.map(|m| m.data_dir.clone()).filter(|d| !d.is_empty()),
                status: Some(lv.status),
                status_since: lv.status_since,
                dormant: false,
                outcome: Outcome::Ok,
                error_kind: None,
                api_status: None,
                resets_at: None,
                waiting_for: lv.waiting_for.clone(),
                pid: Some(lv.pid),
                started: lv.started,
                entrypoint: lv.entrypoint.clone(),
                error_newest: false,
                error_at: None,
                agents: Vec::new(),
                agents_done_at: None,
                transcript: None,
                record: None,
            }
        })
        .collect()
}

/// ccsession `_lay_over`: the live status on a row. A newest-entry API error is status error from
/// that entry; idle with a subagent or background shell this process launched still running is
/// busy from the earliest such launch; after the last one finishes, idle from then. A task
/// launched more than a second before the process started is left over from an earlier run.
fn lay_over(row: &mut Row, lv: &Row) {
    row.status = lv.status;
    row.status_since = lv.status_since;
    row.waiting_for = lv.waiting_for.clone();
    row.pid = lv.pid;
    row.started = lv.started;
    row.entrypoint = lv.entrypoint.clone();
    if let Some(t) = lv.title.as_deref().filter(|t| !t.is_empty()) {
        row.title = Some(t.to_owned());
    }
    row.dormant = false;
    if row.error_newest {
        row.status = Some(LiveStatus::Error);
        row.status_since = row.error_at.filter(|&a| a != 0).or(lv.status_since);
        row.waiting_for = None;
    } else if lv.status == Some(LiveStatus::Idle)
        && let Some(started) = lv.started.filter(|&s| s != 0)
    {
        let running = row
            .agents
            .iter()
            .flatten()
            .copied()
            .filter(|&ms| ms != 0 && ms >= started.saturating_sub(1000))
            .min();
        if let Some(first) = running {
            row.status = Some(LiveStatus::Busy);
            row.status_since = Some(first);
        } else if let Some(done) = row.agents_done_at.filter(|&d| d != 0)
            && done > row.status_since.unwrap_or(0)
        {
            row.status_since = Some(done);
        }
    }
}

/// ccsession `_same_session`: a live process is the index row's session unless the row is a
/// desktop record the process isn't running under.
pub(crate) fn same_session(
    row_kind: SessionKind,
    row_host: Option<&str>,
    live_host: Option<&str>,
) -> bool {
    row_kind == SessionKind::Cli || row_host == live_host
}

/// ccsession `live_rows`: the index row with the live status laid over it, or the live row
/// itself when there is no index row. A desktop transcript resumed outside the app keeps the
/// transcript's facts, not the record's. `rows` are copies; the overlay changes them.
pub(crate) fn live_rows(rows: &mut HashMap<String, Row>, live: &[Row]) -> Vec<Row> {
    for lv in live {
        if let Some(row) = rows.get_mut(&lv.id)
            && same_session(
                row.kind,
                row.host_session_id.as_deref(),
                lv.host_session_id.as_deref(),
            )
        {
            lay_over(row, lv);
        }
    }
    live.iter()
        .map(|lv| match rows.get(&lv.id) {
            None => lv.clone(),
            Some(row)
                if same_session(
                    row.kind,
                    row.host_session_id.as_deref(),
                    lv.host_session_id.as_deref(),
                ) =>
            {
                row.clone()
            }
            Some(row) => {
                let mut r = row.clone();
                r.summary = None;
                r.needs_user = None;
                r.needs_action_text = None;
                r.prs = Vec::new();
                r.record = None;
                r.kind = lv.kind;
                r.instance = lv.instance.clone();
                r.account = lv.account.clone();
                r.owner_dir = lv.owner_dir.clone();
                r.host_session_id = lv.host_session_id.clone();
                r.project = lv.project.clone();
                r.archived = lv.archived;
                lay_over(&mut r, lv);
                r
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_of_folds_worktrees() {
        let at = |root: &str| Projects {
            root: root.into(),
            worktree_dirs: vec![".claude/worktrees".into(), "wt".into()],
        };
        let r = &at("/h/Projects");
        assert_eq!(
            project_of(Some("/h/Projects/garden/src"), r).as_deref(),
            Some("garden")
        );
        assert_eq!(
            project_of(Some("/h/Projects/toys/.claude/worktrees/x/y"), r).as_deref(),
            Some("toys")
        );
        assert_eq!(
            project_of(Some("/h/Projects/garden/.claude/worktrees/"), r).as_deref(),
            Some("garden")
        );
        assert_eq!(project_of(Some("/h/Projects"), r), None);
        assert_eq!(project_of(Some("/h/Projects/"), r), None);
        assert_eq!(project_of(Some("/h/Projects//x"), r), None);
        assert_eq!(project_of(Some("/h/elsewhere/garden"), r), None);
        assert_eq!(
            project_of(Some("/h/Projects/garden"), &at("/h/Projects/")).as_deref(),
            Some("garden")
        );
        assert_eq!(project_of(None, r), None);
        // Any worktree dir of the config's, at any depth.
        let r = &at("/h/Projects/garden/wt");
        assert_eq!(project_of(Some("/h/Projects/garden/wt/x/src"), r), None);
        assert_eq!(
            project_of(Some("/h/Projects/garden/wt/x/wt/y"), &at("/h/Projects")).as_deref(),
            Some("garden")
        );
    }
}
