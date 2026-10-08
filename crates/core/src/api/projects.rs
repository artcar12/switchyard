//! GET /api/projects and /api/projects/{key}: projects folded from the snapshot's sessions, with
//! the user's meta from the store.
//!
//! A project's sessions are every session the snapshot knows with that project key: the index
//! rows (live ones as their live row) plus live sessions with no index row yet. Sessions with no
//! project have no key and belong to no project.
//!
//! - `class`: the newest session's (the engine classifies every session of a project alike, flip
//!   included); `override`: the per-project flip (`class_override`).
//! - `sessions`, `first` (earliest `created`, else `last`), `last` (latest `last`), `accounts` and
//!   `providers` (session counts), `live` (live sessions per status).
//! - `prs`: every PR the sessions mention, once each (by url, else repo and number), newest
//!   session's first; `open_prs` counts the open ones.
//! - `latest`: the newest session (by `last`, nulls last).
//! - `topic`: none until phase 7 writes summaries.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Ctx, Project, ProjectDetail, ProjectLatest, ProjectsResponse, SessionRow};
use super::{cmp_nulls_last, project_key, session_meta};
use crate::engine::Row;
use crate::model::{Class, MetaKind, Pr};
use crate::store::MetaMap;

/// GET /api/projects: every project, most recent first (ties by key), only `class` when given.
pub(super) fn projects(ctx: &Ctx, class: Option<Class>) -> ProjectsResponse {
    let meta = ctx.all_meta();
    let mut projects: Vec<Project> = grouped(ctx)
        .into_iter()
        .map(|(key, rows)| fold(ctx, &meta, key, &rows))
        .filter(|p| class.is_none_or(|c| p.class == c))
        .collect();
    projects.sort_by(|a, b| cmp_nulls_last(a.last, b.last, true).then_with(|| a.key.cmp(&b.key)));
    ProjectsResponse { projects }
}

/// GET /api/projects/{key}: the project and its sessions, newest first. None for an unknown key.
pub(super) fn project(ctx: &Ctx, key: &str) -> Option<ProjectDetail> {
    let rows = grouped(ctx).remove(key)?;
    let meta = ctx.all_meta();
    let sessions = rows
        .iter()
        .map(|r| SessionRow {
            session: r.session.clone(),
            status: r.status,
            project_key: Some(key.to_owned()),
            meta: session_meta(&meta, &r.session.id),
        })
        .collect();
    Some(ProjectDetail {
        project: fold(ctx, &meta, key.to_owned(), &rows),
        sessions,
    })
}

/// The per-project class flip for `key`, if one is set. The store keeps none yet (the config
/// reload and flip ticket adds it), so every project follows the rule.
pub(super) fn class_override(_ctx: &Ctx, _key: &str) -> Option<Class> {
    None
}

/// Every session the snapshot knows (index rows, then live rows with no index row), by project
/// key, each project's newest first (by `last`, nulls last; ties keep the snapshot's order).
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
        rows.sort_by(|a, b| cmp_nulls_last(a.session.last, b.session.last, true));
    }
    out
}

/// One project from its sessions, newest first.
fn fold(ctx: &Ctx, meta: &MetaMap, key: String, rows: &[&Row]) -> Project {
    let newest = rows.first().map(|r| &r.session);
    let mut accounts = BTreeMap::new();
    let mut providers = BTreeMap::new();
    let mut prs: Vec<Pr> = Vec::new();
    let mut seen_prs = HashSet::new();
    for r in rows {
        let s = &r.session;
        *accounts.entry(s.account.clone()).or_insert(0) += 1;
        *providers.entry(s.provider).or_insert(0) += 1;
        for pr in &s.prs {
            let id = match (&pr.url, &pr.repo, pr.number) {
                (Some(url), _, _) => format!("url {url}"),
                (None, repo, Some(n)) => format!("pr {} {n}", repo.as_deref().unwrap_or("")),
                // Nothing to tell it apart by: kept as it is.
                _ => format!("row {}", prs.len()),
            };
            if seen_prs.insert(id) {
                prs.push(pr.clone());
            }
        }
    }
    let mut live = BTreeMap::new();
    for r in &ctx.snapshot.live {
        if let Some(status) = r.status
            && r.session.project.as_deref() == Some(key.as_str())
        {
            *live.entry(status).or_insert(0) += 1;
        }
    }
    let open_prs = prs.iter().filter(|p| is_open(p)).count();
    Project {
        class: newest.map_or(Class::Personal, |s| s.class),
        class_override: class_override(ctx, &key),
        project: Some(key.clone()),
        sessions: count(rows.len()),
        first: rows
            .iter()
            .filter_map(|r| r.session.created.or(r.session.last))
            .min(),
        last: rows.iter().filter_map(|r| r.session.last).max(),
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
        topic: None,
        key,
    }
}

/// A PR whose state says it's open (`open`, or GitLab's `opened`), in any case.
fn is_open(pr: &Pr) -> bool {
    pr.state
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case("open") || s.eq_ignore_ascii_case("opened"))
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}
