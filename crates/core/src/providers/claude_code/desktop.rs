//! Desktop records: `<data dir>/claude-code-sessions/<acct>/<org>/local_<uuid>.json` (Code) and
//! `<data dir>/local-agent-mode-sessions/...` (Cowork), in every desktop data dir (ccsession
//! `discover_data_dirs`, `data_dirs`, `read_desktop_index`).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use super::pyjson::{self, Json, get, get_str, get_text, get_truthy};
use super::pytext::{basename, glob1, normpath, strip, text, to_ms};
use crate::model::{Config, Pr, SessionKind};

/// A file's change signature: mtime (ns) and size.
pub(crate) type Sig = (i128, u64);

pub(crate) fn sig(md: &fs::Metadata) -> Sig {
    (
        i128::from(md.mtime()) * 1_000_000_000 + i128::from(md.mtime_nsec()),
        md.size(),
    )
}

/// One desktop record, as ccsession's desktop index holds it (keyed by `cliSessionId`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Meta {
    /// The data dir's name (`Claude`, `Claude-personal`).
    pub instance: String,
    /// The account-id folder.
    pub account: String,
    pub kind: SessionKind,
    /// The record's `sessionId` (`local_<uuid>`); live files carry it as `hostSessionId`.
    pub desktop_id: Option<String>,
    /// `spawnedFrom.sessionId`: the desktop id of the session that started this one (a linked
    /// session: side session, proposal or fork). Its record may be in another instance.
    pub parent: Option<String>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub summary: Option<String>,
    pub needs_user: Option<bool>,
    /// `postTurnSummary.needs_action` when it is text: stripped, `None` when blank.
    pub needs_action_text: Option<String>,
    pub prs: Vec<Pr>,
    /// `writtenBranches[-1]`.
    pub last_branch: Option<String>,
    pub archived: bool,
    pub created: Option<i64>,
    pub last: Option<i64>,
    pub turns: Option<i64>,
    pub initial: Option<String>,
    /// The record's mtime, part of its transcript's change signature.
    pub mtime: i128,
    /// Cowork: the record's folder (the path without `.json`), which holds its transcript.
    pub cowork_dir: Option<PathBuf>,
    /// The data dir, normalised.
    pub data_dir: String,
    pub path: PathBuf,
}

/// cliSessionId -> record, in first-read order (a Python dict: a repeated id keeps its first
/// position and takes the last record).
#[derive(Debug, Clone, Default)]
pub(crate) struct DesktopIndex {
    order: Vec<String>,
    map: HashMap<String, Meta>,
}

impl DesktopIndex {
    fn insert(&mut self, cli: String, meta: Meta) {
        if !self.map.contains_key(&cli) {
            self.order.push(cli.clone());
        }
        self.map.insert(cli, meta);
    }

    pub(crate) fn get(&self, cli: &str) -> Option<&Meta> {
        self.map.get(cli)
    }

    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &Meta)> {
        self.order.iter().map(|k| (k.as_str(), &self.map[k]))
    }

    /// The id (`cliSessionId`) of the record whose `sessionId` is `host`: the last such record
    /// when several claim it, as in `by_host`.
    pub(crate) fn cli_of_host(&self, host: &str) -> Option<&str> {
        self.iter()
            .filter(|(_, m)| m.desktop_id.as_deref() == Some(host))
            .last()
            .map(|(cli, _)| cli)
    }

    /// `{m["desktop_id"]: m for m in desktop.values() if m.get("desktop_id")}`.
    pub(crate) fn by_host(&self) -> HashMap<&str, &Meta> {
        self.iter()
            .filter_map(|(_, m)| {
                m.desktop_id
                    .as_deref()
                    .filter(|d| !d.is_empty())
                    .map(|d| (d, m))
            })
            .collect()
    }
}

/// Every `Claude*` dir under `root` with a `claude-code-sessions` dir, sorted.
pub(crate) fn discover_data_dirs(root: &Path) -> Vec<PathBuf> {
    glob1(root, "Claude", "", false, &mut Vec::new())
        .into_iter()
        .filter(|d| d.join("claude-code-sessions").is_dir())
        .collect()
}

/// The configured data dirs, else the discovered ones.
pub(crate) fn data_dirs(cfg: &Config) -> Vec<PathBuf> {
    match &cfg.claude_data_dirs {
        Some(dirs) => dirs.clone(),
        None => discover_data_dirs(&cfg.claude_data_root),
    }
}

/// What a record file held the last time it was read: its signature and its entry (`None` for a
/// record without `cliSessionId`).
pub(crate) type Cache = HashMap<PathBuf, (Sig, Option<(String, Meta)>)>;

/// Records whose read panicked: the signature they had then and the panic's message. Each is
/// skipped until its signature changes.
pub(crate) type Faults = HashMap<PathBuf, (Sig, String)>;

/// `<base>/<sub>/*/*/local_*.json`, with the account folder of each. Dirs that couldn't be listed
/// go to `failed`.
fn records(base: &Path, sub: &str, failed: &mut Vec<PathBuf>) -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for acct in glob1(&base.join(sub), "", "", true, failed) {
        let name = acct
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        for org in glob1(&acct, "", "", true, failed) {
            for f in glob1(&org, "local_", ".json", false, failed) {
                out.push((name.clone(), f));
            }
        }
    }
    out
}

/// What reading the desktop records did and ran into.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DesktopFailures {
    /// Records read and parsed (the rest came from the cache).
    pub parsed: usize,
    /// Records that couldn't be read or parsed, or weren't a JSON object (a record being
    /// written, usually). Their last good entry is kept.
    pub records: Vec<PathBuf>,
    /// Dirs that couldn't be listed and records that couldn't be stat'ed: their cached entries
    /// are kept.
    pub unreadable: Vec<PathBuf>,
}

/// ccsession `read_desktop_index` with its cache: records whose signature is unchanged aren't
/// read again.
///
/// Unlike ccsession, a record that fails to parse (half written) keeps its last good entry, and
/// the records under a dir that can't be listed, or a record that can't be stat'ed, keep their
/// cached entries: a passing failure doesn't turn a desktop session into a CLI one for a scan.
/// A record whose read panics is in `faults` and keeps its cached entry until it changes.
pub(crate) fn read_desktop_index(
    dirs: &[PathBuf],
    cache: &mut Cache,
    faults: &mut Faults,
    failures: &mut DesktopFailures,
) -> DesktopIndex {
    let mut idx = DesktopIndex::default();
    let mut used: HashSet<PathBuf> = HashSet::new();
    let mut failed = Vec::new();
    for base in dirs {
        let base_s = normpath(&text(base));
        let base = PathBuf::from(&base_s);
        let instance = basename(&base_s).to_owned();
        for (kind, sub) in [
            (SessionKind::Code, "claude-code-sessions"),
            (SessionKind::Cowork, "local-agent-mode-sessions"),
        ] {
            for (account, f) in records(&base, sub, &mut failed) {
                let cached = |idx: &mut DesktopIndex, cache: &Cache| {
                    if let Some((_, Some((cli, meta)))) = cache.get(&f) {
                        idx.insert(cli.clone(), meta.clone());
                    }
                };
                let md = match fs::metadata(&f) {
                    Ok(md) => md,
                    Err(e) => {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            failures.unreadable.push(f.clone());
                            cached(&mut idx, cache);
                            used.insert(f);
                        }
                        continue;
                    }
                };
                // A FIFO, socket or device named like a record is not one (reading one could
                // block).
                if !md.is_file() {
                    continue;
                }
                used.insert(f.clone());
                let s = sig(&md);
                if cache.get(&f).is_some_and(|(hit, _)| *hit == s) {
                    cached(&mut idx, cache);
                    continue;
                }
                if faults.get(&f).is_some_and(|(at, _)| *at == s) {
                    // Its read panicked at this signature: as it was, until it changes.
                    cached(&mut idx, cache);
                    continue;
                }
                let read = catch_unwind(AssertUnwindSafe(|| {
                    let j = crate::providers::read_stated(&f)
                        .ok()
                        .and_then(|b| String::from_utf8(b).ok())
                        .and_then(|t| pyjson::loads(&t).ok())
                        .filter(Json::is_obj)?;
                    // A non-string id would key ccsession's index; it can't name a session here.
                    let entry = get_text(Some(&j), "cliSessionId").map(|cli| {
                        let meta = meta_of(&j, kind, &instance, &account, &base_s, &f, s.0);
                        (cli.to_owned(), meta)
                    });
                    Some(entry)
                }));
                let read = match read {
                    Ok(read) => {
                        faults.remove(&f);
                        read
                    }
                    Err(p) => {
                        faults.insert(f.clone(), (s, crate::providers::panic_message(&*p)));
                        cached(&mut idx, cache);
                        continue;
                    }
                };
                let Some(entry) = read else {
                    // The cache keeps its old signature, so the record is read again next scan.
                    failures.records.push(f.clone());
                    cached(&mut idx, cache);
                    continue;
                };
                failures.parsed += 1;
                if let Some((cli, meta)) = &entry {
                    idx.insert(cli.clone(), meta.clone());
                }
                cache.insert(f, (s, entry));
            }
        }
    }
    // Records under a dir that couldn't be listed: as they were.
    let mut kept: Vec<&PathBuf> = cache
        .keys()
        .filter(|p| !used.contains(*p) && failed.iter().any(|d| p.starts_with(d)))
        .collect();
    kept.sort();
    let kept: Vec<PathBuf> = kept.into_iter().cloned().collect();
    for p in kept {
        if let Some((_, Some((cli, meta)))) = cache.get(&p) {
            idx.insert(cli.clone(), meta.clone());
        }
        used.insert(p);
    }
    cache.retain(|p, _| used.contains(p));
    faults.retain(|p, _| used.contains(p));
    failures.unreadable.extend(failed);
    idx
}

fn meta_of(
    j: &Json,
    kind: SessionKind,
    instance: &str,
    account: &str,
    data_dir: &str,
    path: &Path,
    mtime: i128,
) -> Meta {
    let j = Some(j);
    let pts = get(j, "postTurnSummary").filter(|p| p.is_obj());
    let cwd = if kind == SessionKind::Cowork {
        match get(j, "userSelectedFolders") {
            Some(Json::Arr(f)) => f.first().and_then(Json::as_str).map(str::to_owned),
            _ => None,
        }
    } else {
        get_text(j, "originCwd")
            .or_else(|| get_str(j, "cwd"))
            .map(str::to_owned)
    };
    let prs = match get(j, "prs") {
        Some(Json::Arr(prs)) => prs
            .iter()
            .filter(|p| p.is_obj())
            .map(|p| {
                let p = Some(p);
                let s = |k| get_str(p, k).map(str::to_owned);
                Pr {
                    number: match get(p, "prNumber") {
                        Some(Json::Int(n)) => u32::try_from(*n).ok(),
                        _ => None,
                    },
                    url: s("url"),
                    repo: s("repo"),
                    state: s("state"),
                    branch: s("branch"),
                }
            })
            .collect(),
        _ => Vec::new(),
    };
    let last_branch = match get(j, "writtenBranches") {
        Some(Json::Arr(b)) => b.last().and_then(Json::as_str).map(str::to_owned),
        _ => None,
    };
    let (needs_user, needs_action_text) = needs(pts);
    Meta {
        instance: instance.to_owned(),
        account: account.to_owned(),
        kind,
        desktop_id: get_str(j, "sessionId").map(str::to_owned),
        parent: get_text(get(j, "spawnedFrom").filter(|f| f.is_obj()), "sessionId")
            .map(str::to_owned),
        cwd,
        title: get_str(j, "title").map(str::to_owned),
        summary: get_str(pts, "status_detail").map(str::to_owned),
        needs_user,
        needs_action_text,
        prs,
        last_branch,
        archived: get_truthy(j, "isArchived"),
        created: to_ms(get(j, "createdAt")),
        last: to_ms(get(j, "lastActivityAt")),
        turns: to_ms(get(j, "completedTurns")),
        initial: get_str(j, "initialMessage").map(str::to_owned),
        mtime,
        cowork_dir: (kind == SessionKind::Cowork).then(|| path.with_extension("")),
        data_dir: data_dir.to_owned(),
        path: path.to_path_buf(),
    }
}

/// Deliberate divergence from ccsession (fixture `divergences/needs-action`): current records
/// write `postTurnSummary.needs_action`, the action wording or `""` when nothing is needed;
/// ccsession reads only `needs_user`. `needs_user` is true for non-blank text (after `strip()`) or
/// `true`, false for blank text or `false`; otherwise (missing, null, any other type) a boolean
/// `needs_user`. The text, stripped, is `needs_action_text` (`None` when blank or not text).
fn needs(pts: Option<&Json>) -> (Option<bool>, Option<String>) {
    match get(pts, "needs_action") {
        Some(Json::Bool(b)) => (Some(*b), None),
        Some(Json::Str(s)) => {
            let s = strip(s);
            (Some(!s.is_empty()), (!s.is_empty()).then(|| s.to_owned()))
        }
        _ => match get(pts, "needs_user") {
            Some(Json::Bool(b)) => (Some(*b), None),
            _ => (None, None),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(text: &str) -> (Option<bool>, Option<String>) {
        needs(Some(&pyjson::loads(text).unwrap()))
    }

    fn flag(b: Option<bool>) -> (Option<bool>, Option<String>) {
        (b, None)
    }

    #[test]
    fn needs_action_wins_over_needs_user() {
        assert_eq!(pts(r#"{"needs_action": true}"#), flag(Some(true)));
        assert_eq!(
            pts(r#"{"needs_action": false, "needs_user": true}"#),
            flag(Some(false))
        );
        assert_eq!(pts(r#"{"needs_user": true}"#), flag(Some(true)));
        assert_eq!(
            pts(r#"{"needs_action": null, "needs_user": true}"#),
            flag(Some(true))
        );
        assert_eq!(
            pts(r#"{"needs_action": " Review the PR\n", "needs_user": false}"#),
            (Some(true), Some("Review the PR".into()))
        );
        assert_eq!(
            pts(r#"{"needs_action": "", "needs_user": true}"#),
            flag(Some(false))
        );
        // Python's str.strip(): Unicode whitespace and the \x1c-\x1f separators.
        assert_eq!(
            pts(r#"{"needs_action": " \u00a0\u2003\u001f\t"}"#),
            flag(Some(false))
        );
        assert_eq!(
            pts(r#"{"needs_action": 1, "needs_user": true}"#),
            flag(Some(true))
        );
        assert_eq!(pts(r#"{"needs_action": 1}"#), flag(None));
        assert_eq!(pts(r#"{"needs_action": ["x"]}"#), flag(None));
        assert_eq!(pts(r#"{}"#), flag(None));
        assert_eq!(needs(None), flag(None));
    }
}
