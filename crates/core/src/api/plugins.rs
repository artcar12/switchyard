//! `/api/plugins` (plugin design §10, the Plugins tab): every plugin found and its state, and
//! approving or revoking a third-party one. An approval names the permission hash the tab showed,
//! so a plugin that changed between showing and approving isn't approved by mistake.

use serde_json::Value;

use super::{ApiResponse, Ctx, coded, ok, parse, store_failed};
use crate::api::types::{PluginApproveRequest, PluginInfo, PluginState, PluginsResponse};
use crate::plugins::active;
use crate::plugins::trust::{Origin, State};

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

/// Look at the plugin folders again (a folder added or changed shows at once) and answer. When
/// the approvals can't be read, keep the plugins as they are rather than unload every approved one.
fn reloaded(ctx: &Ctx) -> Option<std::sync::Arc<active::Active>> {
    let approvals = match ctx.store.map(|s| (s, s.plugin_approvals())) {
        None => Vec::new(),
        Some((_, Ok(a))) => a,
        Some((s, Err(e))) => {
            s.log(&format!(
                "[plugins] approvals unreadable, plugins left as they are: {e}"
            ));
            return active::get();
        }
    };
    active::reload(&ctx.config(), &approvals)
}

fn info(
    a: &active::Active,
    i: &crate::plugins::trust::Installed,
    ctx: &Ctx,
    approved: &[String],
) -> PluginInfo {
    let (state, message) = match a.state(i) {
        State::Ready => (PluginState::Ready, None),
        State::NeedsApproval => (PluginState::NeedsApproval, None),
        State::Changed => (PluginState::Changed, None),
        State::Disabled => (PluginState::Disabled, None),
        State::Shadow => (PluginState::Shadow, None),
        State::Reader => (PluginState::Reader, None),
        State::Conflict(m) => (PluginState::Conflict, Some(m)),
        State::Invalid(m) => (PluginState::Invalid, Some(m)),
        State::Incompatible(m) => (PluginState::Incompatible, Some(m)),
    };
    let m = i.manifest.as_ref();
    let settings = m
        .and_then(|m| ctx.config().plugin(m.id).map(|p| p.settings.clone()))
        .unwrap_or_default();
    PluginInfo {
        id: i.id.clone(),
        name: m.map_or_else(|| i.id.clone(), |m| m.name.clone()),
        version: m.map(|m| m.version.clone()),
        tag: m.map(|m| m.tag.clone()),
        color: m.map(|m| m.color.clone()),
        first_party: i.origin == Origin::FirstParty,
        dir: i.dir.display().to_string(),
        state,
        message,
        hash: i.hash.clone(),
        grants: m.map(|m| active::grants(m, &settings)).unwrap_or_default(),
        schemes: m
            .and_then(|m| m.native_open.as_ref())
            .map(|n| n.schemes.clone())
            .unwrap_or_default(),
        restarts: a.host.restarts(&i.id),
        approved: approved.contains(&i.id),
        serves: m
            .filter(|m| crate::plugins::serve::serving(&ctx.config(), m.id).is_some())
            .map(|m| {
                crate::plugins::serve::serves(m)
                    .into_iter()
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    }
}

fn list(ctx: &Ctx, a: Option<std::sync::Arc<active::Active>>) -> ApiResponse {
    let Some(a) = a else {
        return ok(&PluginsResponse::default());
    };
    let approved: Vec<String> = ctx
        .store
        .and_then(|s| s.plugin_approvals().ok())
        .unwrap_or_default()
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    ok(&PluginsResponse {
        plugins: a
            .installed
            .iter()
            .map(|i| info(&a, i, ctx, &approved))
            .collect(),
        folder: a.dirs.third_party.as_ref().map(|d| d.display().to_string()),
        runtime_error: a.host.runtime().err().map(str::to_owned),
    })
}

/// GET /api/plugins[?reload=1]: the plugins in effect; `reload` looks at the folders first (the
/// tab does when it opens; its refreshes on engine changes don't, as a reload hashes every folder).
pub fn get(ctx: &Ctx, reload: bool) -> ApiResponse {
    list(ctx, if reload { reloaded(ctx) } else { active::get() })
}

/// POST /api/plugins/{id}/approve `{"hash": …}`
pub fn approve(ctx: &Ctx, id: &str, body: Option<&Value>) -> ApiResponse {
    let req: PluginApproveRequest = match parse(body) {
        Ok(r) => r,
        Err(e) => return e,
    };
    let Some(store) = ctx.store else {
        return coded(503, "no_store", "no store: approvals can't be kept");
    };
    let Some(a) = reloaded(ctx) else {
        return coded(
            503,
            "plugins_unavailable",
            "plugins aren't loaded in this process",
        );
    };
    let Some(i) = a
        .installed
        .iter()
        .find(|i| i.id == id && i.origin == Origin::ThirdParty)
    else {
        return coded(404, "not_found", format!("no third-party plugin {id:?}"));
    };
    match &i.state {
        State::NeedsApproval | State::Changed | State::Ready | State::Disabled => {}
        _ => {
            return coded(
                409,
                "not_approvable",
                format!("{id} can't be approved until its problem is fixed"),
            );
        }
    }
    if i.hash.as_deref() != Some(req.hash.as_str()) {
        return coded(
            409,
            "changed",
            format!("{id} changed since it was shown; look at it again"),
        );
    }
    if let Err(e) = store.approve_plugin(id, &i.dir.to_string_lossy(), &req.hash, now_ms()) {
        return store_failed(store, "plugin approval", &e);
    }
    store.log(&format!("[plugins] approved {id}"));
    list(ctx, reloaded(ctx))
}

/// POST /api/plugins/{id}/revoke
pub fn revoke(ctx: &Ctx, id: &str) -> ApiResponse {
    let Some(store) = ctx.store else {
        return coded(503, "no_store", "no store: no approvals to revoke");
    };
    match store.revoke_plugin(id) {
        Ok(false) => coded(404, "not_found", format!("no approval for {id:?}")),
        Ok(true) => {
            store.log(&format!("[plugins] revoked {id}"));
            list(ctx, reloaded(ctx))
        }
        Err(e) => store_failed(store, "plugin approval", &e),
    }
}
