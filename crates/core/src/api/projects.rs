//! GET /api/projects and /api/projects/{key}: projects folded from the snapshot's sessions, with
//! the user's meta from the store.
//!
//! A project's sessions are every session the snapshot knows with that project key: the index
//! rows (live ones as their live row) plus live sessions with no index row yet. Sessions with no
//! project have no key and belong to no project.
//!
//! - `override`: the per-project flip from the store (`class_overrides`), none while the shared
//!   project-classes file classifies; `class`: the newest session's, by `Classes`: the shared
//!   file's rules (as the host has them), else the stored flips over the engine's config, so a
//!   flip just set or cleared shows before the engine's next tick reclassifies the rows (the
//!   engine's class when the flips can't be read).
//! - A session's activity is its last use (`Session::last_used`: `last_message`, else `last`).
//!   A live session with a message: an idle one's is its `last_message` (opening a session
//!   restarts its process, and so its idle `status_since`), one in any other status the later of
//!   that and `status_since` (as the panel and `/api/live`, which count only idle by message). A live session with none yet: the latest of its `last`,
//!   `status_since` and `started`, else the snapshot's time (a session that just started has no
//!   `last` yet but is the newest there is).
//! - `sessions`, `first` (earliest `created`, else activity), `last` (latest activity),
//!   `accounts` and `providers` (session counts), `live` (live sessions per status; none while
//!   the live rows are stale, as `/api/live` marks them).
//! - `prs`: every PR the sessions mention, once each (by repo and number when both are known,
//!   else by url, else by number), newest session's first, a url another mention has filled in;
//!   `open_prs` counts the open ones; `pr_finished` is `classify::pr_finished` over them.
//! - `tooling`: the shared file's `tooling` list names the project (the engine's mark when the
//!   host doesn't say whether it has the file).
//! - `latest` and `class`: the newest session (by activity, nulls last).
//! - `topic`: the project's stored summary (phase 7, `summary`), with the project's class.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Ctx, Project, ProjectDetail, ProjectLatest, ProjectsResponse, SessionRow};
use super::{cmp_nulls_last, live_stale, now_ms, project_key, session_meta, summary};
use std::sync::Arc;

use crate::classify::{ClassFlips, Rules, pr_finished};
use crate::engine::Row;
use crate::model::{Class, LiveStatus, MetaKind, Pr, Session, Topic};
use crate::model::{Config, ProjectClasses};
use crate::store::{MetaMap, StoredSummary};

/// GET /api/projects: every project, most recent first (ties by key), only `class` and only
/// tooling (or only not) when given.
pub(super) fn projects(ctx: &Ctx, class: Option<Class>, tooling: Option<bool>) -> ProjectsResponse {
    let meta = ctx.all_meta();
    let classes = Classes::of(ctx);
    let stale = live_stale(ctx.snapshot, now_ms(), &ctx.settings());
    let stored = summary::stored(ctx);
    let mut projects: Vec<Project> = grouped(ctx)
        .into_iter()
        .map(|(key, rows)| fold(ctx, &meta, &classes, &stored, stale, key, &rows))
        .filter(|p| class.is_none_or(|c| p.class == c) && tooling.is_none_or(|t| p.tooling == t))
        .collect();
    projects.sort_by(|a, b| cmp_nulls_last(a.last, b.last, true).then_with(|| a.key.cmp(&b.key)));
    ProjectsResponse { projects }
}

/// GET /api/projects/{key}: the project and its sessions, newest first. None for an unknown key.
pub(super) fn project(ctx: &Ctx, key: &str) -> Option<ProjectDetail> {
    let rows = grouped(ctx).remove(key)?;
    let meta = ctx.all_meta();
    let classes = Classes::of(ctx);
    let stale = live_stale(ctx.snapshot, now_ms(), &ctx.settings());
    let stored = summary::stored(ctx);
    let enabled = stored.get(key).is_some_and(|s| s.enabled);
    let sessions = rows
        .iter()
        .map(|r| SessionRow {
            session: classes.applied(&r.session),
            status: r.status,
            project_key: Some(key.to_owned()),
            meta: session_meta(&meta, &r.session.id),
        })
        .collect();
    Some(ProjectDetail {
        project: fold(ctx, &meta, &classes, &stored, stale, key.to_owned(), &rows),
        sessions,
        summary: summary::status(ctx, key, enabled),
    })
}

/// The project `key`'s class (as its page shows it) and its sessions, newest first, for a summary
/// run. None for an unknown key.
pub(super) fn sessions_of<'a>(ctx: &Ctx<'a>, key: &str) -> Option<(Class, Vec<&'a Row>)> {
    let rows = grouped(ctx).remove(key)?;
    let classes = Classes::of(ctx);
    let class = rows
        .first()
        .map_or(Class::Personal, |r| classes.class(&r.session));
    Some((class, rows))
}

/// What the answers classify with, read once per request: the engine's config
/// (`Host::class_config`), the shared file's rules (`Host::project_classes`) and the stored flips.
pub(super) struct Classes {
    cfg: Option<Config>,
    /// `Some(None)`: the host has no shared file; `None`: the host doesn't say.
    shared: Option<Option<Arc<ProjectClasses>>>,
    flips: Option<ClassFlips>,
}

impl Classes {
    pub(super) fn of(ctx: &Ctx) -> Classes {
        Classes {
            cfg: ctx.host.class_config(),
            shared: ctx.host.project_classes().map(|h| h.rules()),
            flips: class_overrides(ctx),
        }
    }

    /// The shared file's rules, when it classifies.
    fn shared(&self) -> Option<&ProjectClasses> {
        self.shared.as_ref()?.as_deref()
    }

    /// `session`'s class as the engine will set it at its next tick: a project's by the shared
    /// file's rules when there are any; else by the engine's config and the stored flips; without
    /// the config, its flip if any, else the class the engine gave it; without the flips
    /// (unreadable), the class the engine gave it.
    pub(super) fn class(&self, session: &Session) -> Class {
        let key = project_key(session.project.as_deref());
        if let (Some(k), Some(shared)) = (&key, self.shared()) {
            return shared.class_of(k);
        }
        match (&self.cfg, &self.flips) {
            (_, None) => session.class,
            (Some(cfg), Some(flips)) => Rules {
                config: cfg,
                shared: self.shared(),
                flips,
            }
            .class_of(session),
            (None, Some(flips)) => key
                .and_then(|k| flips.get(&k).copied())
                .unwrap_or(session.class),
        }
    }

    /// Project `key` is tooling: by the shared file's rules when there are any; else `engine`,
    /// the mark the engine gave its sessions, when the host doesn't say whether it has a file;
    /// else not.
    pub(super) fn tooling(&self, key: Option<&str>, engine: bool) -> bool {
        match (&self.shared, key) {
            (Some(Some(shared)), Some(k)) => shared.is_tooling(k),
            (Some(_), _) => false,
            (None, _) => engine,
        }
    }

    /// A copy of `session` with its class, tooling mark and PR verdict as the engine will set
    /// them at its next tick.
    pub(super) fn applied(&self, session: &Session) -> Session {
        let class = self.class(session);
        let key = project_key(session.project.as_deref());
        let tooling = self.tooling(key.as_deref(), session.tooling);
        Session {
            class,
            tooling,
            pr_finished: pr_finished(class, tooling, &session.prs),
            ..session.clone()
        }
    }

    /// Project `key`'s flip as it applies: none while the shared file classifies.
    pub(super) fn flip(&self, key: &str) -> Option<Class> {
        if self.shared().is_some() {
            return None;
        }
        self.flips.as_ref()?.get(key).copied()
    }
}

/// Every per-project class flip in the store, by project key: none without a store; `None` when
/// they can't be read (logged once).
pub(super) fn class_overrides(ctx: &Ctx) -> Option<ClassFlips> {
    let Some(store) = ctx.store else {
        return Some(ClassFlips::new());
    };
    match store.class_overrides() {
        Ok(flips) => Some(flips),
        Err(e) => {
            store.log_once(&format!("[store] overrides: {e}; answering without them"));
            None
        }
    }
}

/// Every session the snapshot knows (index rows, then live rows with no index row), by project
/// key, each project's newest first (by `activity`, nulls last; ties keep the snapshot's order).
fn grouped<'a>(ctx: &Ctx<'a>) -> HashMap<String, Vec<&'a Row>> {
    let snapshot = ctx.snapshot;
    let indexed: HashSet<(_, &str)> = snapshot
        .sessions
        .iter()
        .map(|r| (r.session.provider, r.session.id.as_str()))
        .collect();
    let live_only = snapshot
        .live
        .iter()
        .filter(|r| !indexed.contains(&(r.session.provider, r.session.id.as_str())));
    let mut out: HashMap<String, Vec<&Row>> = HashMap::new();
    for r in snapshot.sessions.iter().map(|r| &**r).chain(live_only) {
        if let Some(key) = project_key(r.session.project.as_deref()) {
            out.entry(key).or_default().push(r);
        }
    }
    for rows in out.values_mut() {
        rows.sort_by(|a, b| {
            cmp_nulls_last(activity(a, snapshot.at), activity(b, snapshot.at), true)
        });
    }
    out
}

/// A session's last activity (see the module docs); `at` is the snapshot's time.
fn activity(r: &Row, at: i64) -> Option<i64> {
    let s = &r.session;
    let Some(status) = r.status else {
        return s.last_used();
    };
    if let Some(msg) = s.last_message {
        return Some(match status {
            LiveStatus::Idle => msg,
            _ => s.status_since.map_or(msg, |t| t.max(msg)),
        });
    }
    [s.last, s.status_since, s.started]
        .into_iter()
        .flatten()
        .max()
        .or(Some(at))
}

/// One project from its sessions, newest first.
fn fold(
    ctx: &Ctx,
    meta: &MetaMap,
    classes: &Classes,
    stored: &HashMap<String, StoredSummary>,
    stale: bool,
    key: String,
    rows: &[&Row],
) -> Project {
    let at = ctx.snapshot.at;
    let newest = rows.first().map(|r| &r.session);
    let mut accounts = BTreeMap::new();
    let mut providers = BTreeMap::new();
    for r in rows {
        let s = &r.session;
        *accounts.entry(s.account.clone()).or_insert(0) += 1;
        *providers.entry(s.provider).or_insert(0) += 1;
    }
    let prs = distinct_prs(rows.iter().flat_map(|r| &r.session.prs));
    let mut live = BTreeMap::new();
    for r in ctx.snapshot.live.iter().filter(|_| !stale) {
        if let Some(status) = r.status
            && r.session.project.as_deref() == Some(key.as_str())
        {
            *live.entry(status).or_insert(0) += 1;
        }
    }
    let open_prs = prs.iter().filter(|p| p.is_open()).count();
    let class = newest.map_or(Class::Personal, |s| classes.class(s));
    let tooling = classes.tooling(Some(&key), newest.is_some_and(|s| s.tooling));
    Project {
        class,
        class_override: classes.flip(&key),
        tooling,
        pr_finished: pr_finished(class, tooling, &prs),
        project: Some(key.clone()),
        sessions: count(rows.len()),
        first: rows
            .iter()
            .filter_map(|r| r.session.created.or(activity(r, at)))
            .min(),
        last: rows.iter().filter_map(|r| activity(r, at)).max(),
        accounts,
        providers,
        open_prs: count(open_prs),
        prs,
        live,
        latest: newest.map(|s| ProjectLatest {
            id: s.id.clone(),
            title: s.title.clone(),
            summary: s.summary.clone(),
            last_prompt: s.last_prompt.clone(),
        }),
        meta: meta.get(&(MetaKind::Project, key.clone())).cloned(),
        topic: stored
            .get(&key)
            .and_then(|s| s.topic.clone())
            .map(|t| Topic { class, ..t }),
        key,
    }
}

/// Each PR once, in the order first mentioned. Two mentions are one PR when their urls match or
/// their repos and numbers do (a number alone, with neither, matches the same number alone); the
/// first mention is kept, with a url or repo a later one adds. A mention with none of these is
/// kept as it is.
fn distinct_prs<'a>(mentions: impl Iterator<Item = &'a Pr>) -> Vec<Pr> {
    fn keys(pr: &Pr) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(url) = &pr.url {
            out.push(format!("url {url}"));
        }
        match (&pr.repo, pr.number) {
            (Some(repo), Some(n)) => out.push(format!("pr {repo} {n}")),
            (None, Some(n)) if pr.url.is_none() => out.push(format!("number {n}")),
            _ => {}
        }
        out
    }
    // A mention that matches two PRs so far joins them: the later one folds into the earlier.
    let mut prs: Vec<Option<Pr>> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    let fill = |kept: &mut Pr, from: &Pr| {
        if kept.url.is_none() {
            kept.url.clone_from(&from.url);
        }
        if kept.repo.is_none() {
            kept.repo.clone_from(&from.repo);
        }
    };
    for pr in mentions {
        let ks = keys(pr);
        let mut hits: Vec<usize> = ks.iter().filter_map(|k| seen.get(k).copied()).collect();
        hits.sort_unstable();
        hits.dedup();
        let i = match hits.split_first() {
            None => {
                prs.push(Some(pr.clone()));
                prs.len() - 1
            }
            Some((&i, rest)) => {
                for &j in rest {
                    if let Some(other) = prs[j].take() {
                        fill(prs[i].as_mut().expect("a kept PR"), &other);
                    }
                    for v in seen.values_mut().filter(|v| **v == j) {
                        *v = i;
                    }
                }
                fill(prs[i].as_mut().expect("a kept PR"), pr);
                i
            }
        };
        let merged = keys(prs[i].as_ref().expect("a kept PR"));
        for k in merged.into_iter().chain(ks) {
            seen.insert(k, i);
        }
    }
    prs.into_iter().flatten().collect()
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pr(url: Option<&str>, repo: Option<&str>, number: Option<u32>) -> Pr {
        Pr {
            number,
            url: url.map(str::to_owned),
            repo: repo.map(str::to_owned),
            state: None,
            branch: None,
        }
    }

    /// A session's activity is its last use; a live one's ignores an idle status that opening it
    /// restarted, keeps a busy one's, and falls back to the old rule before its first message.
    #[test]
    fn activity_is_the_last_use() {
        use crate::model::tests::sample_session;
        let row = |status: Option<LiveStatus>, f: &dyn Fn(&mut Session)| {
            let mut session = sample_session();
            session.last = Some(50);
            session.last_message = Some(40);
            session.status_since = status.map(|_| 90);
            session.started = status.map(|_| 90);
            f(&mut session);
            Row {
                session,
                status,
                owner: None,
                record: None,
                resume: None,
                prose: None,
            }
        };
        let keep = |_: &mut Session| {};
        assert_eq!(activity(&row(None, &keep), 100), Some(40));
        let no_msg = |s: &mut Session| s.last_message = None;
        assert_eq!(activity(&row(None, &no_msg), 100), Some(50));
        assert_eq!(activity(&row(Some(LiveStatus::Idle), &keep), 100), Some(40));
        assert_eq!(
            activity(&row(Some(LiveStatus::Unknown), &keep), 100),
            Some(90)
        );
        assert_eq!(activity(&row(Some(LiveStatus::Busy), &keep), 100), Some(90));
        let busy_since_older = |s: &mut Session| s.status_since = Some(20);
        assert_eq!(
            activity(&row(Some(LiveStatus::Waiting), &busy_since_older), 100),
            Some(40)
        );
        assert_eq!(
            activity(&row(Some(LiveStatus::Idle), &no_msg), 100),
            Some(90)
        );
        let bare = |s: &mut Session| {
            s.last_message = None;
            s.last = None;
            s.status_since = None;
            s.started = None;
        };
        assert_eq!(
            activity(&row(Some(LiveStatus::Idle), &bare), 100),
            Some(100)
        );
    }

    #[test]
    fn a_pr_mentioned_twice_is_one_pr_whichever_details_each_mention_has() {
        let u = Some("https://example.invalid/r/pull/5");
        let a = pr(u, None, Some(5));
        let b = pr(u, Some("r"), Some(5));
        let c = pr(None, Some("r"), Some(5));
        for order in [
            vec![&a, &b, &c],
            vec![&b, &a, &c],
            vec![&c, &a, &b],
            vec![&c, &b, &a],
        ] {
            let got = distinct_prs(order.into_iter());
            assert_eq!(got.len(), 1, "{got:?}");
            assert_eq!(
                (got[0].url.as_deref(), got[0].repo.as_deref()),
                (u, Some("r"))
            );
        }
        // Another repo or number is another PR; a mention with nothing to match by stays.
        let other = [
            pr(None, Some("r"), Some(6)),
            pr(None, Some("q"), Some(5)),
            pr(None, None, None),
            pr(None, None, None),
        ];
        assert_eq!(distinct_prs([&b].into_iter().chain(&other)).len(), 5);
    }
}
