//! `POST|PUT /api/projects/{key}/summary` (spec §2 Summaries, phase 7) and the summary parts of
//! the other answers.
//!
//! - `PUT` with `{enabled}` turns summaries on or off for the project (stored; off until turned
//!   on). Turning them off keeps the stored summary and lets a run in progress finish.
//! - `POST` starts a run through the host's `Summaries` (`crate::summaries`) and answers at once
//!   with the project's `SummaryStatus` (`running`); the UI follows `changed` (source `summary`)
//!   and polls the project until the run ends. Refusals: 404 `not_found` (no such project), 503
//!   `no_store`, 409 `not_enabled`, 501 `summaries_unavailable` (no app), and `start`'s own
//!   (409 `already_running`, `config_invalid`, `no_template`, `template_invalid`).
//! - A project's stored summary is `Project::topic` (its class the project's current one), and
//!   its switch and run state `ProjectDetail::summary`.
//! - `/api/live`'s `open_items` are the open items of the projects with summaries on, except
//!   projects marked done.

use std::collections::HashMap;

use serde_json::Value;

use super::{Ctx, OpenItem, SummaryRequest, SummaryStatus};
use super::{coded, ok, parse, projects};
use crate::model::MetaKind;
use crate::store::StoredSummary;
use crate::summaries::Job;

/// The project `key`'s switch and run state.
pub(super) fn status(ctx: &Ctx, key: &str, enabled: bool) -> SummaryStatus {
    let (started, failure) = ctx
        .host
        .summaries()
        .map(|s| s.status(key))
        .unwrap_or_default();
    SummaryStatus {
        enabled,
        running: started.is_some(),
        started,
        failure,
    }
}

/// Every stored summary row; none without a store or when it can't be read (logged).
pub(super) fn stored(ctx: &Ctx) -> HashMap<String, StoredSummary> {
    let Some(store) = ctx.store else {
        return HashMap::new();
    };
    store.summaries().unwrap_or_else(|e| {
        store.log_once(&format!(
            "[store] summaries: {}; answering without them",
            e.kind()
        ));
        HashMap::new()
    })
}

/// POST /api/projects/{key}/summary.
pub(super) fn run(ctx: &Ctx, key: &str) -> super::ApiResponse {
    let Some((class, rows)) = projects::sessions_of(ctx, key) else {
        return coded(404, "not_found", format!("no such project: {key}"));
    };
    let Some(store) = ctx.store else {
        return coded(503, "no_store", "there is no database to keep summaries in");
    };
    match store.summary_enabled(key) {
        Ok(true) => {}
        Ok(false) => {
            return coded(
                409,
                "not_enabled",
                "summaries are off for this project; turn them on first",
            );
        }
        Err(e) => return super::store_failed(store, "summary switch", &e),
    }
    let Some(summaries) = ctx.host.summaries() else {
        return coded(
            501,
            "summaries_unavailable",
            "summaries need the Switchyard app",
        );
    };
    let job = Job {
        key: key.to_owned(),
        class,
        sources: rows
            .into_iter()
            .map(|r| crate::summaries::Source {
                session: r.session.clone(),
                prose: r.prose.clone(),
            })
            .collect(),
    };
    // Running as started, not as read back: a run that fails at once has already ended by a
    // read, and the page would never see it run (and end).
    match summaries.start(job) {
        Ok(started) => ok(&SummaryStatus {
            enabled: true,
            running: true,
            started: Some(started),
            failure: None,
        }),
        Err(e) => coded(e.status, e.code, e.detail),
    }
}

/// PUT /api/projects/{key}/summary.
pub(super) fn switch(ctx: &Ctx, key: &str, body: Option<&Value>) -> super::ApiResponse {
    let req: SummaryRequest = match parse(body) {
        Ok(r) => r,
        Err(e) => return super::with_code(e, "bad_request"),
    };
    if projects::sessions_of(ctx, key).is_none() {
        return coded(404, "not_found", format!("no such project: {key}"));
    }
    let Some(store) = ctx.store else {
        return coded(503, "no_store", "there is no database to keep summaries in");
    };
    if let Err(e) = store.set_summary_enabled(key, req.enabled) {
        return super::store_failed(store, "summary switch", &e);
    }
    ok(&status(ctx, key, req.enabled))
}

/// The open items for `/api/live` (see the module docs), by project key, then as the summary
/// lists them.
pub(super) fn open_items(ctx: &Ctx) -> Vec<OpenItem> {
    let stored = stored(ctx);
    let meta = ctx.all_meta();
    let mut keys: Vec<&String> = stored.keys().collect();
    keys.sort();
    keys.into_iter()
        .filter(|k| stored[*k].enabled)
        .filter(|k| {
            !meta
                .get(&(MetaKind::Project, (*k).clone()))
                .is_some_and(|m| m.done)
        })
        .flat_map(|k| {
            stored[k]
                .topic
                .iter()
                .flat_map(|t| &t.open_items)
                .map(|item| OpenItem {
                    item: item.clone(),
                    project_key: k.clone(),
                })
        })
        .collect()
}
