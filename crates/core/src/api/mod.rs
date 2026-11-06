//! The REST-shaped api behind the UI's transport seam (spec §3): `api(ctx, method, path, body)`.
//! The Tauri `api` command forwards to it over IPC; a v2 HTTP server could forward to it too.
//!
//! `ctx` (`Ctx`) is what a request is answered from and acts through: the engine's snapshot, the
//! store and the host.
//!
//! - `/api/live` and `/api/sessions` answer from the snapshot (`engine::Snapshot`), with each
//!   session's meta and the pinned list from the store.
//! - `/api/settings` and `/api/meta` read and write the store. Without one (the CLI, or a DB that
//!   couldn't be opened) settings are the defaults, writes are validated and echoed but not kept,
//!   and no session has meta.
//! - `POST /api/override` sets a project's class. While the shared project-classes file exists
//!   (`Host::project_classes`, spec §2; looked at on each request, not as of the engine's last
//!   poll) it is written there (`model::set_project_class`; `null`
//!   has nothing to clear in the file and is accepted), and the rules written are handed to the
//!   engine through the same handle; a flip that succeeds is mirrored in the store so
//!   `switchyard classes migrate` can't undo it (personal stores a personal flip, work deletes
//!   the key's stored flip; `null` leaves the store alone; a store that fails is logged once,
//!   and the answer is still 200); a key that can't be an exact entry (empty, a slash, a
//!   trailing `*`) is 400 `bad_request`; a flip the file can't express is refused (409
//!   `classes_file_cannot`, nothing written), as is any flip while the file has problems (409
//!   `classes_file_invalid`), and a write that fails is 500 `classes_file_write`. Without the
//!   file it stores the flip (`null` clears it) and hands the whole set to the host
//!   (`Host::class_flips_changed`), whose engine applies it at its next tick. `/api/live`
//!   carries the config file's problems (`Host::config_error`) while an edit isn't applied, and
//!   the shared file's (`classes_error`).
//! - `POST /api/sessions/{id}/archive` writes the session's Claude desktop record
//!   (`claude_code::set_archived`) and asks the host for an index re-read. Its errors carry
//!   ccsession's codes (`ApiErrorBody::code`).
//! - `POST /api/sessions/{id}/open` opens the session where it lives, and `POST /api/config/open`
//!   the config file, both through the host (`crate::open` decides and runs). Refusals carry an
//!   error status and a `code` (the table in `crate::open`). A terminal resume answers with a
//!   `pending` token; `GET /api/opens/{token}` says whether the terminal has run it yet, so the
//!   UI can show "opening" and, after about 2 minutes, that the terminal didn't start.
//! - `/api/projects` and `/api/projects/{key}` fold the snapshot's sessions into projects, with
//!   their meta from the store (`projects`).
//! - `GET /api/sessions/{id}?provider=` is one session for the drawer, with its turns read from
//!   its provider, clipped and bounded (`session`). `provider` (optional) picks between two
//!   agents' sessions with the same id; `prose=0` leaves the turns out (no read).
//! - `/api/search` and `/api/facets` answer from the store's search index (`search`), which the
//!   app keeps in step with the snapshot.
//! - `PUT /api/projects/{key}/summary` turns a project's summaries on or off; `POST` starts a run
//!   through the host's `Summaries` and answers at once (`summary`, `crate::summaries`).
//!
//! ## Actions that need the app
//!
//! Every UI action goes through this one seam; the app has no per-action commands. Actions the
//! core can't do on its own go through `Host`, which the app implements and passes in `Ctx`: the
//! index re-read after an archive, opening a session, opening the config file, summary runs.
//!
//! ## Project keys
//!
//! A project key is the project's name: the repo directory under `Config::projects_root`, with
//! `.claude/worktrees/<x>` folded into its repo (`Session::project`). It does not include the
//! class, so the per-project flip never changes a key. Sessions with no project have no key
//! (`project_key: null`). The api makes keys (`project_key`); the UI only passes back the
//! `project_key` it was given, URL-encoded in paths.

mod plugins;
mod projects;
mod search;
mod session;
mod summary;
mod types;

use std::collections::HashSet;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use session::{PROSE_MAX_CHARS, PROSE_MAX_TURNS, PROSE_TURN_CLIP};
pub use types::*;

use crate::classify::ClassFlips;
use crate::engine::{Reindex, Row, SharedClasses, Snapshot};
use crate::model::{
    Class, ClassesWriteError, Config, LiveStatus, MetaKind, ProviderId, Session, Settings,
    UserMeta, key_problem, parse_session_ref, session_ref, set_project_class,
};
use crate::open::{OpenError, Opener};
use crate::providers::registry::{self, Capability};
use crate::store::{MetaMap, Store};
use crate::summaries::Summaries;

/// Every route the api answers, as (method, path). `{key}` is a URL-encoded project key and
/// `{id}` a URL-encoded session id.
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/live"),
    ("GET", "/api/projects"),
    ("GET", "/api/projects/{key}"),
    ("POST", "/api/projects/{key}/summary"),
    ("PUT", "/api/projects/{key}/summary"),
    ("GET", "/api/sessions"),
    ("GET", "/api/sessions/{id}"),
    ("POST", "/api/sessions/{id}/open"),
    ("POST", "/api/sessions/{id}/archive"),
    ("GET", "/api/search"),
    ("GET", "/api/facets"),
    ("POST", "/api/meta"),
    ("POST", "/api/override"),
    ("GET", "/api/settings"),
    ("PUT", "/api/settings"),
    ("POST", "/api/config/open"),
    ("GET", "/api/opens/{token}"),
    ("GET", "/api/plugins"),
    ("POST", "/api/plugins/{id}/approve"),
    ("POST", "/api/plugins/{id}/revoke"),
];

/// The project key for a session's project (see the module docs): the project name, or `None`.
pub fn project_key(project: Option<&str>) -> Option<String> {
    project.filter(|p| !p.is_empty()).map(str::to_owned)
}

/// The app's side of the api (spec §3): what the core asks the app to do. Every method has a
/// default (do nothing, or refuse with 501 `open_unavailable`), so a caller without an app (the
/// CLI, tests) passes `NoHost`.
pub trait Host {
    /// Re-read the session index now, not at the next `INDEX_POLL` (after an archive write).
    fn reindex(&self) {}

    /// Open a session where it lives (`Opener::open`).
    fn open(&self, _row: &Row) -> Result<OpenResponse, OpenError> {
        Err(OpenError::unavailable())
    }

    /// Open a plugin's deep link for a session (`Opener::open_link`; P6 prep).
    fn open_link(&self, _row: &Row, _url: &str) -> Result<OpenResponse, OpenError> {
        Err(OpenError::unavailable())
    }

    /// Open the config file in the default editor (`Opener::open_config`).
    fn open_config(&self) -> Result<(), OpenError> {
        Err(OpenError::unavailable())
    }

    /// How the terminal resume `token` (`OpenResponse::pending`) is getting on
    /// (`Opener::open_state`).
    fn open_state(&self, _token: &str) -> Result<OpenState, OpenError> {
        Err(OpenError::unavailable())
    }

    /// The per-project flips changed (`POST /api/override` stored one): `flips` is the whole set,
    /// for the engine to apply (`engine::Flips`).
    fn class_flips_changed(&self, _flips: ClassFlips) {}

    /// One flip was stored (`None`: cleared) but the whole set couldn't be read back: the engine
    /// applies this change to the set it has (`engine::Flips::change`).
    fn class_flip_stored(&self, _key: &str, _class: Option<Class>) {}

    /// Why the config file wasn't applied, if it wasn't (`engine::ConfigStatus`).
    fn config_error(&self) -> Option<String> {
        None
    }

    /// The config the engine classifies with (`engine::ConfigStatus::current`), so the answers
    /// can apply a flip just stored or cleared before the engine's next tick. Without it they
    /// fall back on the rows' class (a cleared flip shows at that tick).
    fn class_config(&self) -> Option<Config> {
        None
    }

    /// The shared project-classes file's handle (`engine::SharedClasses`); `None` without an app,
    /// where the stored flips are the only override.
    fn project_classes(&self) -> Option<SharedClasses> {
        None
    }

    /// The summary runner (`crate::summaries`); `None` without an app (runs answer 501
    /// `summaries_unavailable`).
    fn summaries(&self) -> Option<&Summaries> {
        None
    }
}

/// The opener alone is a host that opens (and re-reads nothing).
impl Host for Opener {
    fn open(&self, row: &Row) -> Result<OpenResponse, OpenError> {
        Opener::open(self, row)
    }

    fn open_link(&self, row: &Row, url: &str) -> Result<OpenResponse, OpenError> {
        Opener::open_link(self, row, url)
    }

    fn open_config(&self) -> Result<(), OpenError> {
        Opener::open_config(self)
    }

    fn open_state(&self, token: &str) -> Result<OpenState, OpenError> {
        Opener::open_state(self, token)
    }
}

/// A host that does nothing.
pub struct NoHost;

impl Host for NoHost {}

/// The engine's own handle is a host that can only re-read the index.
impl Host for Reindex {
    fn reindex(&self) {
        self.request();
    }
}

/// What a request is answered from and acts through.
#[derive(Clone, Copy)]
pub struct Ctx<'a> {
    /// The engine's current snapshot.
    pub snapshot: &'a Snapshot,
    /// Settings and user meta; `None` without a DB.
    pub store: Option<&'a Store>,
    pub host: &'a dyn Host,
}

impl<'a> Ctx<'a> {
    /// `snapshot` with no store and no host.
    pub fn new(snapshot: &'a Snapshot) -> Ctx<'a> {
        Ctx {
            snapshot,
            store: None,
            host: &NoHost,
        }
    }

    pub fn with_store(self, store: Option<&'a Store>) -> Ctx<'a> {
        Ctx { store, ..self }
    }

    pub fn with_host(self, host: &'a dyn Host) -> Ctx<'a> {
        Ctx { host, ..self }
    }

    /// The engine's config, else the defaults (no home: only which providers are on and the
    /// worktree folders are read from it).
    fn config(&self) -> Config {
        self.host.class_config().unwrap_or_else(|| {
            Config::defaults(&crate::model::Paths {
                home: std::path::PathBuf::new(),
                claude_config_dir: None,
                xdg_config_home: None,
                xdg_data_home: None,
            })
        })
    }

    /// The stored settings, else the defaults (a read error is logged by the store).
    fn settings(&self) -> Settings {
        self.store
            .map(Store::settings_or_default)
            .unwrap_or_default()
    }

    /// Every meta entry; none without a store or when it can't be read (logged).
    fn all_meta(&self) -> MetaMap {
        let Some(store) = self.store else {
            return MetaMap::new();
        };
        store.all_meta().unwrap_or_else(|e| {
            store.log_once(&format!("[store] meta: {e}; answering without it"));
            MetaMap::new()
        })
    }
}

/// Answer one request. `path` may carry a query string; `body` is the parsed JSON body, if any.
pub fn api(ctx: &Ctx, method: &str, path: &str, body: Option<&Value>) -> ApiResponse {
    let snapshot = ctx.snapshot;
    let method = method.to_ascii_uppercase();
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let route = if route.len() > 1 {
        route.trim_end_matches('/')
    } else {
        route
    };

    match route {
        "/api/live" => only(&method, &["GET"], || {
            let mut r = live(snapshot, now_ms(), &ctx.settings());
            let meta = ctx.all_meta();
            for row in &mut r.sessions {
                row.meta = session_meta(&meta, &row.session);
            }
            r.pinned = pinned(ctx);
            r.open_items = summary::open_items(ctx);
            r.config_error = ctx.host.config_error();
            r.classes_error = ctx.host.project_classes().and_then(|h| h.error());
            let cfg = ctx.config();
            r.providers = registry::enabled_manifests(&cfg)
                .map(ProviderInfo::of)
                .collect();
            r.worktree_dirs = cfg.worktree_dirs();
            ok(&r)
        }),
        "/api/projects" => only(&method, &["GET"], || {
            let class = match query_param(query, "class").filter(|c| !c.is_empty()) {
                None => None,
                Some(c) => match parse_class(&c) {
                    Some(c) => Some(c),
                    None => {
                        return error(400, format!("class must be work or personal, not {c:?}"));
                    }
                },
            };
            let tooling = match flag_param(query, "tooling") {
                Ok(t) => t,
                Err(e) => return e,
            };
            ok(&projects::projects(ctx, class, tooling))
        }),
        "/api/sessions" => only(&method, &["GET"], || match sessions(ctx, query) {
            Ok(r) => ok(&r),
            Err(e) => e,
        }),
        "/api/search" => only(&method, &["GET"], || search::search(ctx, query)),
        "/api/facets" => only(&method, &["GET"], || search::facets(ctx)),
        "/api/meta" => only(&method, &["POST"], || {
            let req: MetaRequest = match parse(body) {
                Ok(r) => r,
                Err(e) => return e,
            };
            if req.reference.is_empty() {
                return error(400, "ref must not be empty");
            }
            if req.kind == MetaKind::Project && (req.held.is_some() || req.hold_note.is_some()) {
                return error(400, "only a session can be held");
            }
            let now = now_ms();
            // An unhold alone of a session that isn't held writes nothing.
            let unhold_only = req.held == Some(false)
                && req.pinned.is_none()
                && req.done.is_none()
                && req.tags.is_none()
                && req.note.is_none();
            let change = |m: &mut UserMeta| {
                let was_held = m.held_at.is_some();
                if let Some(v) = req.pinned {
                    m.pinned = v;
                }
                if let Some(v) = req.done {
                    m.done = v;
                }
                if let Some(v) = req.tags.clone() {
                    m.tags = v;
                }
                if let Some(v) = req.note.clone() {
                    m.note = v;
                }
                // Holding is a fresh hold; a note alone edits a held session's note and keeps
                // its time. Notes are cut to `HOLD_NOTE_MAX` characters.
                match req.held {
                    Some(true) => m.hold(now, req.hold_note.as_deref()),
                    Some(false) => m.unhold(),
                    None => {
                        if let Some(n) = &req.hold_note {
                            m.set_hold_note(n);
                        }
                    }
                }
                was_held || !unhold_only
            };
            let meta = match ctx.store {
                Some(store) => {
                    let written = store
                        .update_meta_if(req.kind, &req.reference, now, change)
                        .and_then(|m| match m {
                            Some(m) => Ok(m),
                            None => Ok(store.meta(req.kind, &req.reference)?.unwrap_or_default()),
                        });
                    match written {
                        Ok(m) => m,
                        Err(e) => return store_failed(store, "meta", &e),
                    }
                }
                // No store: the request over empty meta, not kept.
                None => {
                    let mut m = UserMeta::default();
                    change(&mut m);
                    m.updated = Some(now);
                    m
                }
            };
            ok(&MetaResponse { ok: true, meta })
        }),
        "/api/override" => only(&method, &["POST"], || {
            // `class` must be given; serde alone would read a missing Option as null (= clear).
            if body.and_then(|b| b.get("class")).is_none() {
                return error(400, "class is required (work, personal, or null to clear)");
            }
            let req: OverrideRequest = match parse(body) {
                Ok(r) => r,
                Err(e) => return e,
            };
            if req.key.is_empty() {
                return error(400, "key must not be empty");
            }
            if let Some(classes) = ctx.host.project_classes().filter(SharedClasses::in_use) {
                return shared_override(ctx, &classes, &req.key, req.class);
            }
            // No store: accepted, not kept (as settings and meta).
            if let Some(store) = ctx.store
                && let Err(e) = store_flip(ctx, store, &req.key, req.class)
            {
                return store_failed(store, "override", &e);
            }
            ok(&OkResponse { ok: true })
        }),
        "/api/settings" => match method.as_str() {
            "GET" => ok(&ctx.settings()),
            "PUT" => match parse::<Settings>(body) {
                Ok(s) => match s.validate() {
                    Ok(()) => match ctx.store.map(|st| (st, st.put_settings(&s))) {
                        Some((st, Err(e))) => store_failed(st, "settings", &e),
                        // Stored, or (no store) echoed.
                        _ => ok(&s),
                    },
                    Err(m) => error(400, m),
                },
                Err(e) => e,
            },
            _ => not_allowed(&["GET", "PUT"]),
        },
        "/api/config/open" => only(&method, &["POST"], || match ctx.host.open_config() {
            Ok(()) => ok(&OkResponse { ok: true }),
            Err(e) => refused(&e),
        }),
        "/api/plugins" => only(&method, &["GET"], || match flag_param(query, "reload") {
            Ok(reload) => plugins::get(ctx, reload == Some(true)),
            Err(e) => e,
        }),
        _ => dynamic(ctx, &method, route, query, body),
    }
}

/// Routes with a key or id in the path. Keys and ids are single URL-encoded segments.
fn dynamic(ctx: &Ctx, method: &str, route: &str, query: &str, body: Option<&Value>) -> ApiResponse {
    let segment = |s: &str| (!s.is_empty() && !s.contains('/')).then(|| percent_decode(s, false));
    if let Some(rest) = route.strip_prefix("/api/projects/") {
        if let Some(key) = rest.strip_suffix("/summary").and_then(segment) {
            return match method {
                "POST" => summary::run(ctx, &key),
                "PUT" => summary::switch(ctx, &key, body),
                _ => not_allowed(&["POST", "PUT"]),
            };
        }
        if let Some(key) = segment(rest) {
            return only(method, &["GET"], || match projects::project(ctx, &key) {
                Some(p) => ok(&p),
                None => error(404, format!("no such project: {key}")),
            });
        }
    }
    let open_id = route
        .strip_prefix("/api/sessions/")
        .and_then(|r| r.strip_suffix("/open"))
        .and_then(segment);
    if let Some(id) = open_id {
        return only(method, &["POST"], || open(ctx, &id));
    }
    if let Some(rest) = route.strip_prefix("/api/plugins/") {
        if let Some(id) = rest.strip_suffix("/approve").and_then(segment) {
            return only(method, &["POST"], || plugins::approve(ctx, &id, body));
        }
        if let Some(id) = rest.strip_suffix("/revoke").and_then(segment) {
            return only(method, &["POST"], || plugins::revoke(ctx, &id));
        }
    }
    if let Some(token) = route.strip_prefix("/api/opens/").and_then(segment) {
        return only(method, &["GET"], || match ctx.host.open_state(&token) {
            Ok(state) => ok(&OpenStatus { state }),
            Err(e) => refused(&e),
        });
    }
    let archive_id = route
        .strip_prefix("/api/sessions/")
        .and_then(|r| r.strip_suffix("/archive"))
        .and_then(segment);
    if let Some(id) = archive_id {
        return only(method, &["POST"], || archive(ctx, &id, body));
    }
    if let Some(id) = route.strip_prefix("/api/sessions/").and_then(segment) {
        return only(method, &["GET"], || {
            let provider = match query_param(query, "provider").filter(|p| !p.is_empty()) {
                None => None,
                Some(p) => match ProviderId::new(&p) {
                    Some(p) => Some(p),
                    None => return error(400, format!("invalid provider id: {p:?}")),
                },
            };
            let with_prose = query_param(query, "prose").as_deref() != Some("0");
            match find_session(ctx, &id, provider) {
                Ok(Some(row)) => ok(&session::session_detail(ctx, row, with_prose)),
                Ok(None) => coded(404, "not_found", format!("no such session: {id}")),
                Err(e) => e,
            }
        });
    }
    error(404, format!("no such route: {route}"))
}

/// POST /api/sessions/{id}/archive, as ccsessiond's `_archive`: the session's index row by id,
/// its desktop record, `set_archived`, then an index re-read (also when the flag was already
/// set). Refusals answer with ccsession's status and code:
///
/// | status | code | when |
/// |---|---|---|
/// | 400 | `bad_request` | the body isn't `{archived: true\|false}` |
/// | 404 | `not_found` | no session row with that id (a live session with no index row too) |
/// | 409 | `not_desktop` | the session has no Claude desktop record |
/// | 409 | `not_single_flag` | the record doesn't hold exactly one `isArchived` flag |
/// | 409 | `unreadable_record` | the record, flag swapped, isn't valid JSON |
/// | 404 | `record_gone` | the record no longer exists |
/// | 500 | `archive_failed` | reading or writing the record failed otherwise (ccsessiond had no answer) |
fn archive(ctx: &Ctx, reference: &str, body: Option<&Value>) -> ApiResponse {
    let req: ArchiveRequest = match parse(body) {
        Ok(r) => r,
        Err(e) => return with_code(e, "bad_request"),
    };
    let found = match find_session(ctx, reference, None) {
        Ok(Some(row)) => row,
        Ok(None) => return coded(404, "not_found", format!("no such session: {reference}")),
        Err(e) => return e,
    };
    let (provider, id) = (found.session.provider, found.session.id.as_str());
    // As ccsession: only an indexed session can be archived; a live-only row is not found.
    let indexed = |r: &Row| r.session.provider == provider && r.session.id == id;
    if !ctx.snapshot.sessions.iter().any(|r| indexed(r)) {
        return coded(404, "not_found", format!("no such session: {reference}"));
    }
    // The session's rows (live, index): the first with a record names it.
    let rows = ctx
        .snapshot
        .live
        .iter()
        .chain(ctx.snapshot.sessions.iter().map(|r| &**r))
        .filter(|r| r.session.provider == provider && r.session.id == id);
    // With the agent's plugin serving its capabilities (P6 prep), the plugin names the record,
    // for the first row the Rust provider marked archivable; the Rust route otherwise.
    let cfg = ctx.config();
    let rows: Vec<&Row> = rows.collect();
    if let Some(r) = rows.iter().find(|r| r.session.archivable)
        && let Some(done) = crate::plugins::serve::archive(&cfg, r, req.archived)
    {
        return match done {
            Ok(()) => {
                ctx.host.reindex();
                ok(&OkResponse { ok: true })
            }
            Err(f) => coded(f.status, f.code, f.detail),
        };
    }
    let archive = registry::manifest(provider)
        .filter(|m| m.has(Capability::Archive))
        .and_then(|m| m.archive);
    let record = rows
        .iter()
        .find_map(|r| r.record.as_deref().filter(|_| r.session.archivable));
    let (Some(archive), Some(record)) = (archive, record) else {
        return coded(409, "not_desktop", "only desktop sessions can be archived");
    };
    match archive(record, req.archived) {
        Ok(()) => {
            ctx.host.reindex();
            ok(&OkResponse { ok: true })
        }
        Err(f) => coded(f.status, f.code, f.detail),
    }
}

/// The row a session path segment names (live first, then index): `provider:id`, or a bare id
/// when one provider has a session of that id (`provider`, when given, picks among them).
/// `Err`: a 409 `ambiguous` for a bare id several providers have.
fn find_session<'a>(
    ctx: &Ctx<'a>,
    reference: &str,
    provider: Option<ProviderId>,
) -> Result<Option<&'a Row>, ApiResponse> {
    let rows = || {
        ctx.snapshot
            .live
            .iter()
            .chain(ctx.snapshot.sessions.iter().map(|r| &**r))
    };
    if let Some((p, id)) = parse_session_ref(reference)
        && provider.is_none_or(|q| q == p)
        && let Some(row) = rows().find(|r| r.session.provider == p && r.session.id == id)
    {
        return Ok(Some(row));
    }
    let mut found: Vec<&Row> = Vec::new();
    for r in rows()
        .filter(|r| r.session.id == reference && provider.is_none_or(|p| r.session.provider == p))
    {
        if !found
            .iter()
            .any(|f| f.session.provider == r.session.provider)
        {
            found.push(r);
        }
    }
    match found.as_slice() {
        [] => Ok(None),
        [one] => Ok(Some(one)),
        several => {
            let mut refs: Vec<ProviderId> = several.iter().map(|r| r.session.provider).collect();
            refs.sort();
            let refs: Vec<String> = refs.iter().map(|p| session_ref(*p, reference)).collect();
            Err(coded(
                409,
                "ambiguous",
                format!(
                    "several providers have a session {reference}; name one: {}",
                    refs.join(", ")
                ),
            ))
        }
    }
}

/// POST /api/sessions/{id}/open: the session's row (its live row when it has one, else its index
/// row), opened by the host (`crate::open`: routing, claude-open, the terminal resume). 404
/// `not_found` without a row; the host's refusals with their status and code.
fn open(ctx: &Ctx, reference: &str) -> ApiResponse {
    let row = match find_session(ctx, reference, None) {
        Ok(Some(row)) => row,
        Ok(None) => return coded(404, "not_found", format!("no such session: {reference}")),
        Err(e) => return e,
    };
    // P6 prep: with a plugin serving the row's provider, its deep link and resume command
    // replace the Rust provider's (which stay the fallback; `plugins::serve`).
    let cfg = ctx.config();
    let opened = match crate::plugins::serve::native_link(&cfg, row) {
        Some(Ok(link)) => ctx.host.open_link(row, &link),
        Some(Err(())) => Err(OpenError::new(
            409,
            "not_openable",
            "the agent's plugin has no link for this session",
        )),
        None => {
            let resume = crate::plugins::serve::resume(&cfg, row);
            if resume == row.resume {
                ctx.host.open(row)
            } else {
                ctx.host.open(&Row {
                    resume,
                    ..row.clone()
                })
            }
        }
    };
    match opened {
        Ok(r) => ok(&r),
        Err(e) => refused(&e),
    }
}

/// Store project `key`'s flip (`None`: clear it) and hand the whole set to the host. The write,
/// the read back and the hand-over are one step, so two overrides at once can't hand over an old
/// set.
fn store_flip(
    ctx: &Ctx,
    store: &Store,
    key: &str,
    class: Option<Class>,
) -> Result<(), crate::store::StoreError> {
    static OVERRIDES: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = OVERRIDES.lock().unwrap_or_else(|p| p.into_inner());
    store.set_class_override(key, class, now_ms())?;
    match store.class_overrides() {
        Ok(flips) => ctx.host.class_flips_changed(flips),
        // Stored: the engine gets this change on the set it has.
        Err(e) => {
            store.log(&format!("[store] overrides: read failed: {e}"));
            ctx.host.class_flip_stored(key, class);
        }
    }
    Ok(())
}

/// `POST /api/override` while the shared project-classes file exists (see the module docs).
fn shared_override(
    ctx: &Ctx,
    classes: &SharedClasses,
    key: &str,
    class: Option<Class>,
) -> ApiResponse {
    if let Some(problem) = key_problem(key) {
        return coded(400, "bad_request", problem);
    }
    // The file's problems come from its own read below (`Invalid`), not the engine's last poll.
    let (Some(file), Some(class)) = (classes.file(), class) else {
        // Nothing to clear in the file: the file decides; the store is left as it is.
        return ok(&OkResponse { ok: true });
    };
    match set_project_class(&file, key, class) {
        Ok(rules) => {
            classes.wrote(rules);
            // The store follows, so `classes migrate` can't undo this flip: personal is kept as
            // a stored personal flip (which keeps a `work_repos` entry from being moved), work
            // drops the stored flip (the file has it). A store that fails is logged once; the
            // answer is the file's.
            let stored = (class == Class::Personal).then_some(Class::Personal);
            if let Some(store) = ctx.store
                && let Err(e) = store_flip(ctx, store, key, stored)
            {
                store.log_once(&format!("[store] override: stored flip not updated: {e}"));
            }
            ok(&OkResponse { ok: true })
        }
        Err(e @ ClassesWriteError::Cannot(_)) => coded(409, "classes_file_cannot", e.to_string()),
        Err(e @ ClassesWriteError::Invalid(_)) => coded(409, "classes_file_invalid", e.to_string()),
        Err(e @ ClassesWriteError::BadKey(_)) => coded(400, "bad_request", e.to_string()),
        Err(e @ ClassesWriteError::Io(_)) => coded(500, "classes_file_write", e.to_string()),
    }
}

fn refused(e: &OpenError) -> ApiResponse {
    coded(e.status, e.code, e.detail.clone())
}

/// A session's meta, if any was set: by its ref (`provider:id`), else by a bare ref of its id that
/// the store hasn't placed yet (`store::search::upsert`).
fn session_meta(meta: &MetaMap, s: &Session) -> Option<UserMeta> {
    meta.get(&(MetaKind::Session, session_ref(s.provider, &s.id)))
        .or_else(|| meta.get(&(MetaKind::Session, s.id.clone())))
        .cloned()
}

/// The pinned projects and sessions; none without a store or when it can't be read (logged).
/// A session of a provider that is off (or unknown) is left out, as its rows are: hidden, kept.
fn pinned(ctx: &Ctx) -> Vec<Pinned> {
    let Some(store) = ctx.store else {
        return Vec::new();
    };
    let cfg = ctx.config();
    let shown = |kind: MetaKind, reference: &str| {
        kind != MetaKind::Session
            || parse_session_ref(reference).is_none_or(|(p, _)| registry::enabled(&cfg, p))
    };
    match store.pinned() {
        Ok(p) => p
            .into_iter()
            .filter(|(kind, reference, _)| shown(*kind, reference))
            .map(|(kind, reference, meta)| Pinned {
                kind,
                reference,
                meta,
            })
            .collect(),
        Err(e) => {
            store.log_once(&format!("[store] pinned: {e}; answering without them"));
            Vec::new()
        }
    }
}

/// Whether the snapshot's live rows are stale: its last live read is older than `stale_after_s`.
fn live_stale(snapshot: &Snapshot, now: i64, settings: &Settings) -> bool {
    now.saturating_sub(snapshot.at) > i64::from(settings.stale_after_s) * 1000
}

/// A store write that failed: logged, and answered 500.
fn store_failed(store: &Store, what: &str, e: &crate::store::StoreError) -> ApiResponse {
    store.log(&format!("[store] {what}: write failed: {e}"));
    error(500, format!("could not save the {what}: {e}"))
}

/// Every row of `snapshot`, each session once: its live row when it has one, else its index row.
fn each_session(snapshot: &Snapshot) -> impl Iterator<Item = &Row> {
    let live: HashSet<(ProviderId, &str)> = snapshot
        .live
        .iter()
        .map(|r| (r.session.provider, r.session.id.as_str()))
        .collect();
    snapshot.live.iter().chain(
        snapshot
            .sessions
            .iter()
            .map(|r| &**r)
            .filter(move |r| !live.contains(&(r.session.provider, r.session.id.as_str()))),
    )
}

fn link(r: &Row) -> SessionLink {
    SessionLink {
        id: r.session.id.clone(),
        provider: r.session.provider,
        title: r.session.title.clone(),
        cwd: r.session.cwd.clone(),
        status: r.status,
        archived: r.session.archived,
    }
}

/// The session that started `s` (`Session::parent_id`, under the same provider), as the snapshot
/// has it; `None` without a parent or when the snapshot doesn't have it (SY-45).
pub(super) fn parent_of(snapshot: &Snapshot, s: &Session) -> Option<SessionLink> {
    let id = s.parent_id.as_deref()?;
    snapshot
        .live
        .iter()
        .chain(snapshot.sessions.iter().map(|r| &**r))
        .find(|r| r.session.provider == s.provider && r.session.id == id)
        .map(link)
}

/// The sessions `s` started, most recently used first (SY-45).
pub(super) fn children_of(snapshot: &Snapshot, s: &Session) -> Vec<SessionLink> {
    let mut kids: Vec<&Row> = each_session(snapshot)
        .filter(|r| {
            r.session.provider == s.provider && r.session.parent_id.as_deref() == Some(&s.id)
        })
        .collect();
    kids.sort_by(|a, b| cmp_nulls_last(a.session.last_used(), b.session.last_used(), true));
    kids.into_iter().map(link).collect()
}

/// GET /api/live: the snapshot's live rows in claude-dash's order: waiting first, longest-waiting
/// first, then busy, idle and unknown, most recent status change first (error last, as
/// claude-dash ranks statuses it doesn't list). An idle row ranks by its last message instead
/// (its status change when it has none): opening a session restarts its process and so its idle
/// status, which isn't use. Every row is stale when the snapshot's last live
/// read is older than `stale_after_s` (the engine stalled), as claude-dash marked a machine that
/// stopped reporting.
fn live(snapshot: &Snapshot, now: i64, settings: &Settings) -> LiveResponse {
    let stale = live_stale(snapshot, now, settings);
    let mut sessions: Vec<LiveRow> = snapshot
        .live
        .iter()
        .filter_map(|r| {
            Some(LiveRow {
                status: r.status?,
                stale,
                project_key: project_key(r.session.project.as_deref()),
                meta: None,
                parent: parent_of(snapshot, &r.session),
                session: r.session.clone(),
            })
        })
        .collect();
    let rank = |s: LiveStatus| match s {
        LiveStatus::Waiting => 0,
        LiveStatus::Busy => 1,
        LiveStatus::Idle => 2,
        LiveStatus::Unknown => 3,
        LiveStatus::Error => 9,
    };
    sessions.sort_by_key(|r| {
        let since = match r.status {
            LiveStatus::Idle => r.session.last_message.or(r.session.status_since),
            _ => r.session.status_since,
        };
        let since = since.unwrap_or(0);
        let since = if r.status == LiveStatus::Waiting {
            since
        } else {
            -since
        };
        (rank(r.status), since)
    });
    LiveResponse {
        now,
        sessions,
        open_items: Vec::new(),
        pinned: Vec::new(),
        config_error: None,
        classes_error: None,
        providers: Vec::new(),
        worktree_dirs: Vec::new(),
    }
}

/// GET /api/sessions, as claude-dash's `sessions` query over the snapshot's session rows:
///
/// - `account`, `project`, `kind`: equal (`-` matches null); `class`; `tooling` `0`/`1`; `status` (a live status, or
///   `ended` for no live process); `outcome`; `archived` `0`/`1`; `from`/`to` bound the last use
///   (`Session::last_used`: `last_message`, else `last`; epoch ms); `tag` (one of the session's tags), `pinned=1` and `held=1` from the session's meta;
///   `dormant_eligible=1`: rows that can be dormant tiles (the panel's dormant query).
/// - `q`: every word must appear in the title, prompts, reply or summary, case-insensitively (the
///   store's full-text search replaces this in phase 6).
/// - `sort`: `last` (the last use, default `-last`), `created`, `turns`, `project`, `title` or
///   `account`, `-` for descending; nulls last either way; ties keep the snapshot's order (newest
///   use first).
/// - `limit` (default 100, at most 1000) and `offset` page the result; `total` counts before
///   paging.
fn sessions(ctx: &Ctx, query: &str) -> Result<SessionsResponse, ApiResponse> {
    let param = |k: &str| query_param(query, k).filter(|v| !v.is_empty());
    let int = |k: &str| -> Result<Option<i64>, ApiResponse> {
        param(k)
            .map(|v| {
                v.parse::<i64>()
                    .map_err(|_| error(400, format!("{k} must be an integer, not {v:?}")))
            })
            .transpose()
    };
    let class = match param("class") {
        Some(c) => match parse_class(&c) {
            Some(c) => Some(c),
            None => {
                return Err(error(
                    400,
                    format!("class must be work or personal, not {c:?}"),
                ));
            }
        },
        None => None,
    };
    let tooling = flag_param(query, "tooling")?;
    let (from, to) = (int("from")?, int("to")?);
    let limit = int("limit")?.unwrap_or(100).clamp(0, 1000) as usize;
    let offset = int("offset")?.unwrap_or(0).max(0) as usize;
    let account = param("account");
    let project = param("project");
    let kind = param("kind");
    let status = param("status");
    let outcome = param("outcome");
    let archived = param("archived").filter(|a| a == "0" || a == "1");
    let words: Vec<String> = param("q")
        .map(|q| {
            q.to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let tag = param("tag");
    let pinned_only = param("pinned").as_deref() == Some("1");
    let held_only = param("held").as_deref() == Some("1");
    let dormant_only = param("dormant_eligible").as_deref() == Some("1");
    let meta = ctx.all_meta();

    let matches = |r: &Row| {
        let s = &r.session;
        let eq = |want: &Option<String>, have: Option<&str>| match want.as_deref() {
            None => true,
            Some("-") => have.is_none(),
            Some(w) => have == Some(w),
        };
        let found = || {
            let hay = [
                &s.title,
                &s.first_prompt,
                &s.last_prompt,
                &s.last_reply,
                &s.summary,
            ]
            .iter()
            .filter_map(|f| f.as_deref())
            .collect::<Vec<_>>()
            .join("\n")
            .to_lowercase();
            words.iter().all(|w| hay.contains(w.as_str()))
        };
        let m = session_meta(&meta, s);
        let m = m.as_ref();
        (!pinned_only || m.is_some_and(|m| m.pinned))
            && (!dormant_only || s.dormant_eligible)
            && (!held_only || m.is_some_and(|m| m.held_at.is_some()))
            && tag
                .as_deref()
                .is_none_or(|t| m.is_some_and(|m| m.tags.iter().any(|x| x == t)))
            && eq(&account, Some(&s.account))
            && eq(&project, s.project.as_deref())
            && eq(&kind, Some(&wire_name(&s.kind)))
            && class.is_none_or(|c| s.class == c)
            && tooling.is_none_or(|t| s.tooling == t)
            && status.as_deref().is_none_or(|want| {
                r.status
                    .map_or_else(|| "ended".to_owned(), |st| wire_name(&st))
                    == want
            })
            && outcome
                .as_deref()
                .is_none_or(|want| wire_name(&s.outcome) == want)
            && archived.as_deref().is_none_or(|a| s.archived == (a == "1"))
            && from.is_none_or(|f| s.last_used().is_some_and(|l| l >= f))
            && to.is_none_or(|t| s.last_used().is_some_and(|l| l <= t))
            && (words.is_empty() || found())
    };
    let mut rows: Vec<&Row> = ctx
        .snapshot
        .sessions
        .iter()
        .map(|r| &**r)
        .filter(|r| matches(r))
        .collect();

    let sort = param("sort").unwrap_or_else(|| "-last".to_owned());
    let desc = sort.starts_with('-');
    let field = sort.trim_start_matches('-');
    let num = |r: &Row| -> Option<i64> {
        let s = &r.session;
        match field {
            "created" => s.created,
            "turns" => Some(i64::from(s.turns)),
            "project" | "title" | "account" => None,
            _ => s.last_used(),
        }
    };
    let txt = |r: &Row| -> Option<String> {
        let s = &r.session;
        match field {
            "project" => s.project.as_deref().map(str::to_lowercase),
            "title" => s.title.as_deref().map(str::to_lowercase),
            "account" => Some(s.account.to_lowercase()),
            _ => None,
        }
    };
    let textual = matches!(field, "project" | "title" | "account");
    // Stable sorts: nulls last either way, ties keep the snapshot's order.
    rows.sort_by(|a, b| {
        if textual {
            cmp_nulls_last(txt(a), txt(b), desc)
        } else {
            cmp_nulls_last(num(a), num(b), desc)
        }
    });

    let total = u32::try_from(rows.len()).unwrap_or(u32::MAX);
    let sessions = rows
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|r| SessionRow {
            session: r.session.clone(),
            status: r.status,
            project_key: project_key(r.session.project.as_deref()),
            meta: session_meta(&meta, &r.session),
        })
        .collect();
    Ok(SessionsResponse { total, sessions })
}

/// A unit enum's serialised name (`code`, `ended`, `rate_limit`...).
fn wire_name<T: Serialize>(v: &T) -> String {
    match serde_json::to_value(v) {
        Ok(Value::String(s)) => s,
        _ => String::new(),
    }
}

/// Present values in order (reversed when `desc`), then the nulls.
fn cmp_nulls_last<T: Ord>(a: Option<T>, b: Option<T>, desc: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering::{Greater, Less};
    match (a, b) {
        (Some(a), Some(b)) if desc => b.cmp(&a),
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Less,
        (None, Some(_)) => Greater,
        (None, None) => std::cmp::Ordering::Equal,
    }
}

fn only(method: &str, allowed: &[&str], answer: impl FnOnce() -> ApiResponse) -> ApiResponse {
    if allowed.contains(&method) {
        answer()
    } else {
        not_allowed(allowed)
    }
}

fn not_allowed(allowed: &[&str]) -> ApiResponse {
    error(
        405,
        format!("method not allowed; use {}", allowed.join(" or ")),
    )
}

fn ok<T: Serialize>(body: &T) -> ApiResponse {
    match serde_json::to_value(body) {
        Ok(body) => ApiResponse { status: 200, body },
        Err(e) => error(500, format!("could not serialise the answer: {e}")),
    }
}

fn error(status: u16, message: impl Into<String>) -> ApiResponse {
    let body = ApiErrorBody {
        error: message.into(),
        code: None,
    };
    ApiResponse {
        status,
        body: serde_json::to_value(body).unwrap_or(Value::Null),
    }
}

/// An error with a machine-readable code (ccsession's `error`) next to the message.
fn coded(status: u16, code: &str, message: impl Into<String>) -> ApiResponse {
    with_code(error(status, message), code)
}

fn with_code(mut res: ApiResponse, code: &str) -> ApiResponse {
    if let Some(body) = res.body.as_object_mut() {
        body.insert("code".into(), Value::String(code.to_owned()));
    }
    res
}

fn parse<T: DeserializeOwned>(body: Option<&Value>) -> Result<T, ApiResponse> {
    let body = body.ok_or_else(|| error(400, "missing JSON body"))?;
    serde_json::from_value(body.clone()).map_err(|e| error(400, format!("bad body: {e}")))
}

/// A `0`/`1` query parameter: `None` when absent or empty, 400 for anything else.
fn flag_param(query: &str, name: &str) -> Result<Option<bool>, ApiResponse> {
    match query_param(query, name)
        .filter(|v| !v.is_empty())
        .as_deref()
    {
        None => Ok(None),
        Some("1") => Ok(Some(true)),
        Some("0") => Ok(Some(false)),
        Some(v) => Err(error(400, format!("{name} must be 0 or 1, not {v:?}"))),
    }
}

fn parse_class(s: &str) -> Option<Class> {
    serde_json::from_value(Value::String(s.to_owned())).ok()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// The first value of `name` in a query string, URL-decoded.
fn query_param(query: &str, name: &str) -> Option<String> {
    query.split('&').find_map(|pair| {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        (percent_decode(k, true) == name).then(|| percent_decode(v, true))
    })
}

/// Decode `%XX` escapes (and `+` as a space in query strings). Malformed escapes stay as written.
fn percent_decode(s: &str, plus_as_space: bool) -> String {
    fn hex(b: u8) -> Option<u8> {
        (b as char).to_digit(16).map(|d| d as u8)
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && let (Some(hi), Some(lo)) = (
                bytes.get(i + 1).copied().and_then(hex),
                bytes.get(i + 2).copied().and_then(hex),
            )
        {
            out.push(hi << 4 | lo);
            i += 3;
            continue;
        }
        out.push(if plus_as_space && b == b'+' { b' ' } else { b });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use std::sync::Arc;

    use super::*;
    use crate::constants::HOLD_NOTE_MAX;
    use crate::engine::Row;
    use crate::model::tests::sample_session;
    use crate::model::{Outcome, Pr, Session, SessionKind};

    /// A request against the empty snapshot.
    fn call(method: &str, path: &str, body: Option<&Value>) -> ApiResponse {
        api(&Ctx::new(&Snapshot::empty()), method, path, body)
    }

    fn get(path: &str) -> ApiResponse {
        call("GET", path, None)
    }

    fn row(id: &str, f: impl FnOnce(&mut Session), status: Option<LiveStatus>) -> Row {
        let mut s = Session {
            id: id.into(),
            ..sample_session()
        };
        f(&mut s);
        Row {
            session: s,
            status,
            owner: None,
            record: None,
            resume: None,
            prose: None,
        }
    }

    fn ids<T>(rows: &[T], id: impl Fn(&T) -> &str) -> Vec<String> {
        rows.iter().map(|r| id(r).to_owned()).collect()
    }

    #[test]
    fn live_rows_come_from_the_snapshot_in_claude_dash_order() {
        let st = |since| move |s: &mut Session| s.status_since = Some(since);
        let snap = Snapshot {
            at: 10_000,
            live: vec![
                row("idle-old", st(1), Some(LiveStatus::Idle)),
                row("err", st(9), Some(LiveStatus::Error)),
                row("wait-new", st(8), Some(LiveStatus::Waiting)),
                row("busy", st(5), Some(LiveStatus::Busy)),
                row("idle-new", st(6), Some(LiveStatus::Idle)),
                row("wait-old", st(2), Some(LiveStatus::Waiting)),
                row("unknown", st(3), Some(LiveStatus::Unknown)),
                // Just opened: its idle status is the newest, its last message the oldest.
                row(
                    "idle-opened",
                    |s| {
                        s.status_since = Some(7);
                        s.last_message = Some(0);
                    },
                    Some(LiveStatus::Idle),
                ),
            ],
            sessions: Arc::new(vec![]),
        };
        let r = live(&snap, 10_000 + 90_000, &Settings::default());
        assert_eq!(
            ids(&r.sessions, |r| &r.session.id),
            [
                "wait-old",
                "wait-new",
                "busy",
                "idle-new",
                "idle-old",
                "idle-opened",
                "unknown",
                "err"
            ]
        );
        assert!(r.sessions.iter().all(|r| !r.stale));
        assert_eq!(r.sessions[0].project_key.as_deref(), Some("switchyard"));
        assert!(live(&snap, 10_000 + 90_001, &Settings::default()).sessions[0].stale);
        // Through the router.
        let body = api(&Ctx::new(&snap), "GET", "/api/live", None).body;
        assert_eq!(body["sessions"].as_array().unwrap().len(), 8);
        assert_eq!(body["sessions"][0]["status"], "waiting");
        assert_eq!(body["sessions"][0]["machine"], "host");
    }

    #[test]
    fn rows_link_their_parent_and_the_drawer_lists_children() {
        let opencode = crate::providers::opencode::ID;
        let kid = |parent: &'static str, last: i64| {
            move |s: &mut Session| {
                s.parent_id = Some(parent.into());
                s.last = Some(last);
            }
        };
        let busy = row("kid-live", kid("parent", 9), Some(LiveStatus::Busy));
        let snap = Snapshot {
            at: 1,
            live: vec![busy.clone()],
            sessions: Arc::new(
                [
                    row("parent", |s| s.title = Some("Parent".into()), None),
                    busy,
                    row("kid-old", kid("parent", 5), None),
                    row("kid-gone", kid("nobody", 6), None),
                    // Another provider's session with the same parent id isn't a child.
                    row(
                        "other",
                        |s| {
                            s.provider = opencode;
                            s.parent_id = Some("parent".into());
                        },
                        None,
                    ),
                ]
                .into_iter()
                .map(Arc::new)
                .collect(),
            ),
        };
        let l = live(&snap, 1, &Settings::default());
        let p = l.sessions[0].parent.as_ref().expect("parent");
        assert_eq!(
            (p.id.as_str(), p.title.as_deref(), p.status),
            ("parent", Some("Parent"), None)
        );
        let detail = |id: &str| -> SessionDetail {
            typed(api(
                &Ctx::new(&snap),
                "GET",
                &format!("/api/sessions/{id}?prose=0&provider=claude_code"),
                None,
            ))
        };
        let d = detail("parent");
        assert_eq!(d.parent, None);
        assert_eq!(ids(&d.children, |c| &c.id), ["kid-live", "kid-old"]);
        assert_eq!(d.children[0].status, Some(LiveStatus::Busy));
        assert!(
            detail("kid-gone").parent.is_none(),
            "a parent the snapshot lacks"
        );
        assert_eq!(
            detail("kid-old").parent.map(|p| p.id).as_deref(),
            Some("parent")
        );
    }

    fn sessions_snapshot() -> Snapshot {
        let rows = vec![
            row(
                "a",
                |s| {
                    s.last = Some(50);
                    s.title = Some("Fix the Parser".into());
                    s.account = "work".into();
                },
                Some(LiveStatus::Busy),
            ),
            row(
                "b",
                |s| {
                    s.last = Some(40);
                    s.project = None;
                    s.class = Class::Work;
                    s.kind = SessionKind::Code;
                    s.dormant_eligible = true;
                    s.archived = true;
                },
                None,
            ),
            row(
                "c",
                |s| {
                    s.last = None;
                    s.created = None;
                    s.outcome = Outcome::Error;
                    s.title = Some("alpha".into());
                    s.turns = 9;
                },
                None,
            ),
            row(
                "d",
                |s| {
                    s.last = Some(30);
                    s.last_prompt = Some("please refactor the parser".into());
                },
                None,
            ),
        ];
        Snapshot {
            at: 1,
            live: vec![],
            sessions: Arc::new(rows.into_iter().map(Arc::new).collect()),
        }
    }

    fn list(snap: &Snapshot, query: &str) -> Vec<String> {
        let r: SessionsResponse = typed(api(
            &Ctx::new(snap),
            "GET",
            &format!("/api/sessions?{query}"),
            None,
        ));
        ids(&r.sessions, |r| &r.session.id)
    }

    #[test]
    fn sessions_filter_sort_and_page_the_snapshot() {
        let snap = sessions_snapshot();
        assert_eq!(list(&snap, ""), ["a", "b", "d", "c"], "-last, nulls last");
        assert_eq!(list(&snap, "sort=-last"), ["a", "b", "d", "c"]);
        assert_eq!(list(&snap, "sort=last"), ["d", "b", "a", "c"]);
        assert_eq!(list(&snap, "sort=-turns")[0], "c");
        assert_eq!(list(&snap, "sort=title"), ["c", "a", "b", "d"]);
        assert_eq!(
            list(&snap, "sort=bogus"),
            ["d", "b", "a", "c"],
            "unknown: last"
        );
        assert_eq!(list(&snap, "status=busy"), ["a"]);
        assert_eq!(list(&snap, "status=ended"), ["b", "d", "c"]);
        assert_eq!(list(&snap, "class=work"), ["b"]);
        assert_eq!(list(&snap, "project=-"), ["b"]);
        assert_eq!(list(&snap, "project=switchyard").len(), 3);
        assert_eq!(list(&snap, "account=work"), ["a"]);
        assert_eq!(list(&snap, "kind=code"), ["b"]);
        assert_eq!(list(&snap, "dormant_eligible=1"), ["b"]);
        assert_eq!(list(&snap, "outcome=error"), ["c"]);
        assert_eq!(list(&snap, "archived=1"), ["b"]);
        assert_eq!(list(&snap, "archived=0").len(), 3);
        assert_eq!(list(&snap, "from=40"), ["a", "b"]);
        assert_eq!(list(&snap, "to=40"), ["b", "d"]);
        assert_eq!(list(&snap, "q=PARSER"), ["a", "d"]);
        assert_eq!(list(&snap, "q=parser+refactor"), ["d"]);
        assert!(list(&snap, "pinned=1").is_empty());
        assert!(list(&snap, "tag=x").is_empty());
        let r: SessionsResponse = typed(api(
            &Ctx::new(&snap),
            "GET",
            "/api/sessions?limit=2&offset=1",
            None,
        ));
        assert_eq!(r.total, 4);
        assert_eq!(ids(&r.sessions, |r| &r.session.id), ["b", "d"]);
        assert_eq!(r.sessions[0].status, None);
        let a: SessionsResponse = typed(api(
            &Ctx::new(&snap),
            "GET",
            "/api/sessions?status=busy",
            None,
        ));
        assert_eq!(a.sessions[0].status, Some(LiveStatus::Busy));
        for bad in ["limit=x", "offset=1.5", "from=yesterday", "class=other"] {
            let r = api(
                &Ctx::new(&snap),
                "GET",
                &format!("/api/sessions?{bad}"),
                None,
            );
            assert_eq!(r.status, 400, "{bad}");
        }
    }

    /// `sort=last` and `from`/`to` go by the last use: the last message, else `last`.
    #[test]
    fn sessions_sort_and_bound_by_last_use() {
        let at = |last: i64, msg: Option<i64>| {
            move |s: &mut Session| {
                s.last = Some(last);
                s.last_message = msg;
            }
        };
        let rows = vec![
            row("opened", at(90, Some(10)), None),
            row("used", at(50, Some(40)), None),
            row("new", at(30, None), None),
        ];
        let snap = Snapshot {
            at: 1,
            live: vec![],
            sessions: Arc::new(rows.into_iter().map(Arc::new).collect()),
        };
        assert_eq!(list(&snap, ""), ["used", "new", "opened"]);
        assert_eq!(list(&snap, "sort=last"), ["opened", "new", "used"]);
        assert_eq!(list(&snap, "from=30"), ["used", "new"]);
        assert_eq!(list(&snap, "to=20"), ["opened"]);
    }

    fn typed<T: DeserializeOwned>(r: ApiResponse) -> T {
        assert_eq!(r.status, 200, "{}", r.body);
        serde_json::from_value(r.body).expect("body matches its type")
    }

    #[test]
    fn live_is_empty_and_well_typed() {
        let r = get("/api/live");
        assert_eq!(r.body["sessions"], json!([]));
        assert_eq!(r.body["open_items"], json!([]));
        assert_eq!(r.body["pinned"], json!([]));
        let live: LiveResponse = typed(r);
        assert!(live.now > 0);
    }

    #[test]
    fn list_routes_answer_empty_bodies() {
        let p: ProjectsResponse = typed(get("/api/projects?class=work"));
        assert!(p.projects.is_empty());
        let s: SessionsResponse = typed(get("/api/sessions?limit=50&class=personal"));
        assert_eq!((s.total, s.sessions.len()), (0, 0));
        let q: SearchResponse = typed(get("/api/search?q=hello+world"));
        assert!(q.projects.is_empty() && q.sessions.is_empty());
        let f: Facets = typed(get("/api/facets"));
        assert_eq!(
            f.projects.len() + f.accounts.len() + f.tags.len() + f.providers.len(),
            0
        );
        let st: Settings = typed(get("/api/settings"));
        assert_eq!(st, Settings::default());
    }

    #[test]
    fn every_listed_route_answers() {
        for (method, path) in ROUTES {
            let path = path
                .replace("{key}", "some%2Fkey")
                .replace("{id}", "abc%20def")
                .replace("{token}", "1");
            let body = match path.as_str() {
                "/api/meta" => Some(json!({ "kind": "session", "ref": "x" })),
                p if p.ends_with("/archive") => Some(json!({ "archived": true })),
                "/api/override" => Some(json!({ "key": "k", "class": null })),
                "/api/settings" => Some(serde_json::to_value(Settings::default()).unwrap()),
                p if p.ends_with("/summary") => Some(json!({ "enabled": true })),
                p if p.ends_with("/approve") => Some(json!({ "hash": "0" })),
                _ => None,
            };
            let r = call(method, &path, body.as_ref());
            assert!(
                matches!(r.status, 200 | 404 | 501 | 503),
                "{method} {path}: {} {}",
                r.status,
                r.body
            );
            if r.status == 503 {
                // Approvals are kept in the store, which this context hasn't got.
                assert!(
                    path.starts_with("/api/plugins/") && r.body["code"] == "no_store",
                    "{method} {path}: {}",
                    r.body
                );
            }
            if r.status == 501 {
                // Opening the config file, and an open's state, need the app.
                assert!(
                    [("POST", "/api/config/open"), ("GET", "/api/opens/1")]
                        .contains(&(*method, path.as_str())),
                    "{method} {path}"
                );
            }
            if r.status == 404 {
                // An unknown project; reading, archiving or opening a session the (empty)
                // snapshot doesn't hold.
                assert!(
                    [
                        ("GET", "/api/projects/some%2Fkey"),
                        ("POST", "/api/projects/some%2Fkey/summary"),
                        ("PUT", "/api/projects/some%2Fkey/summary"),
                        ("GET", "/api/sessions/abc%20def"),
                        ("POST", "/api/sessions/abc%20def/archive"),
                        ("POST", "/api/sessions/abc%20def/open")
                    ]
                    .contains(&(*method, path.as_str())),
                    "{method} {path}"
                );
            }
        }
    }

    #[test]
    fn unknown_project_is_404_with_decoded_key() {
        let r = get("/api/projects/switch%20yard");
        assert_eq!(r.status, 404);
        let e: ApiErrorBody = serde_json::from_value(r.body).unwrap();
        assert_eq!(e.error, "no such project: switch yard");
        assert_eq!(get("/api/projects/a/b").status, 404);
        assert_eq!(call("POST", "/api/projects//summary", None).status, 404);
    }

    #[test]
    fn project_key_is_the_project_name() {
        assert_eq!(
            project_key(Some("switchyard")).as_deref(),
            Some("switchyard")
        );
        assert_eq!(project_key(Some("")), None);
        assert_eq!(project_key(None), None);
    }

    #[test]
    fn action_stubs_and_hostless_opens() {
        assert_eq!(call("GET", "/api/sessions/abc/open", None).status, 405);
        assert_eq!(
            call("GET", "/api/projects/switchyard/summary", None).status,
            405
        );
        // Without an app: open and open config are refused, a missing session is still 404.
        let r = call("POST", "/api/config/open", None);
        assert_eq!(code_of(&r), (501, "open_unavailable"));
        let snap = Snapshot {
            at: 1,
            live: vec![],
            sessions: Arc::new(vec![Arc::new(row("c", |_| {}, None))]),
        };
        let r = api(&Ctx::new(&snap), "POST", "/api/sessions/c/open", None);
        assert_eq!(code_of(&r), (501, "open_unavailable"));
        let r = api(&Ctx::new(&snap), "POST", "/api/sessions/x/open", None);
        assert_eq!(code_of(&r), (404, "not_found"));
        assert_eq!(r.body["error"], "no such session: x");
    }

    /// Records the rows it was asked to open; answers with `answer`.
    struct OpenHost {
        opened: std::sync::Mutex<Vec<(String, Option<LiveStatus>)>>,
        answer: Result<OpenResponse, OpenError>,
        config: Result<(), OpenError>,
    }

    impl Host for OpenHost {
        fn open(&self, row: &Row) -> Result<OpenResponse, OpenError> {
            self.opened
                .lock()
                .unwrap()
                .push((row.session.id.clone(), row.status));
            self.answer.clone()
        }

        fn open_config(&self) -> Result<(), OpenError> {
            self.config.clone()
        }

        fn open_state(&self, token: &str) -> Result<OpenState, OpenError> {
            match token {
                "w" => Ok(OpenState::Waiting),
                "s t" => Ok(OpenState::Stalled),
                _ => Err(OpenError::new(404, "not_found", "no such open")),
            }
        }
    }

    #[test]
    fn an_opens_state_comes_from_the_host() {
        let snap = Snapshot::default();
        let host = OpenHost {
            opened: Default::default(),
            answer: Err(OpenError::unavailable()),
            config: Ok(()),
        };
        let ctx = Ctx::new(&snap).with_host(&host);
        let r = api(&ctx, "GET", "/api/opens/w", None);
        assert_eq!((r.status, r.body), (200, json!({ "state": "waiting" })));
        let s: OpenStatus = typed(api(&ctx, "GET", "/api/opens/s%20t", None));
        assert_eq!(s.state, OpenState::Stalled);
        let r = api(&ctx, "GET", "/api/opens/x", None);
        assert_eq!(code_of(&r), (404, "not_found"));
        assert_eq!(api(&ctx, "POST", "/api/opens/w", None).status, 405);
        assert_eq!(api(&ctx, "GET", "/api/opens/a/b", None).status, 404);
        let r = api(&Ctx::new(&snap), "GET", "/api/opens/w", None);
        assert_eq!(code_of(&r), (501, "open_unavailable"));
    }

    #[test]
    fn open_goes_to_the_host_with_the_live_row_and_answers_its_refusals() {
        let snap = Snapshot {
            at: 1,
            live: vec![
                row("a", |_| {}, Some(LiveStatus::Busy)),
                row("z", |_| {}, Some(LiveStatus::Idle)),
            ],
            sessions: Arc::new(vec![Arc::new(row("a", |_| {}, None))]),
        };
        let opened = OpenResponse {
            ok: true,
            via: crate::api::OpenVia::Desktop,
            instance: Some("Claude".into()),
            launched: Some(false),
            pending: None,
        };
        let host = OpenHost {
            opened: Default::default(),
            answer: Ok(opened.clone()),
            config: Ok(()),
        };
        let ctx = Ctx::new(&snap).with_host(&host);
        let r: OpenResponse = typed(api(&ctx, "POST", "/api/sessions/a/open", None));
        assert_eq!(r, opened);
        // A live-only row opens too.
        assert_eq!(api(&ctx, "POST", "/api/sessions/z/open", None).status, 200);
        assert_eq!(
            *host.opened.lock().unwrap(),
            [
                ("a".to_owned(), Some(LiveStatus::Busy)),
                ("z".to_owned(), Some(LiveStatus::Idle))
            ]
        );
        let body = api(&ctx, "POST", "/api/sessions/a/open", None).body;
        assert_eq!(
            body,
            json!({ "ok": true, "via": "desktop", "instance": "Claude", "launched": false, "pending": null })
        );
        let c: OkResponse = typed(api(&ctx, "POST", "/api/config/open", None));
        assert!(c.ok);
        let refusing = OpenHost {
            opened: Default::default(),
            answer: Err(OpenError::new(403, "consent_denied", "denied")),
            config: Err(OpenError::new(503, "opener_missing", "no xdg-open")),
        };
        let ctx = Ctx::new(&snap).with_host(&refusing);
        let r = api(&ctx, "POST", "/api/sessions/a/open", None);
        assert_eq!(code_of(&r), (403, "consent_denied"));
        let e: ApiErrorBody = serde_json::from_value(r.body).unwrap();
        assert_eq!(e.error, "denied");
        let r = api(&ctx, "POST", "/api/config/open", None);
        assert_eq!(code_of(&r), (503, "opener_missing"));
    }

    #[test]
    fn override_requires_class_and_takes_null_to_clear() {
        let missing = json!({ "key": "k" });
        assert_eq!(call("POST", "/api/override", Some(&missing)).status, 400);
        let clear = json!({ "key": "k", "class": null });
        assert_eq!(call("POST", "/api/override", Some(&clear)).status, 200);
        let extra = json!({ "key": "k", "class": "work", "id": "x" });
        assert_eq!(call("POST", "/api/override", Some(&extra)).status, 400);
    }

    #[test]
    fn settings_put_is_a_validated_full_replace() {
        let full = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(call("PUT", "/api/settings", Some(&full)).status, 200);
        let partial = json!({ "skin": "starship" });
        assert_eq!(call("PUT", "/api/settings", Some(&partial)).status, 400);
        let mut unknown = full.clone();
        unknown["refresh_s"] = 5.into();
        assert_eq!(call("PUT", "/api/settings", Some(&unknown)).status, 400);
        let mut low = full.clone();
        low["stale_after_s"] = 14.into();
        let r = call("PUT", "/api/settings", Some(&low));
        assert_eq!(r.status, 400);
        assert!(r.body["error"].as_str().unwrap().contains("stale_after_s"));
        let mut high = full.clone();
        high["hide_idle_after_s"] = 604_801.into();
        assert_eq!(call("PUT", "/api/settings", Some(&high)).status, 400);
        let mut big = full;
        big["text_size"] = 200.into();
        let r = call("PUT", "/api/settings", Some(&big));
        assert_eq!(r.status, 400);
        assert!(r.body["error"].as_str().unwrap().contains("text_size"));
    }

    #[test]
    fn errors_for_bad_requests() {
        assert_eq!(get("/api/nope").status, 404);
        assert_eq!(get("/api/projects/").status, 200); // trailing slash = the list
        assert_eq!(call("POST", "/api/live", None).status, 405);
        assert_eq!(call("DELETE", "/api/settings", None).status, 405);
        assert_eq!(get("/api/projects?class=other").status, 400);
        assert_eq!(call("POST", "/api/meta", None).status, 400);
        let bad_kind = json!({ "kind": "x", "ref": "r" });
        assert_eq!(call("POST", "/api/meta", Some(&bad_kind)).status, 400);
        let empty_ref = json!({ "kind": "project", "ref": "" });
        assert_eq!(call("POST", "/api/meta", Some(&empty_ref)).status, 400);
        let empty_key = json!({ "key": "", "class": "work" });
        assert_eq!(call("POST", "/api/override", Some(&empty_key)).status, 400);
    }

    #[test]
    fn meta_echoes_the_fields_it_was_given() {
        let body = json!({ "kind": "project", "ref": "switchyard", "pinned": true, "tags": ["a"] });
        let r: MetaResponse = typed(call("post", "/api/meta", Some(&body)));
        assert!(r.ok && r.meta.pinned && !r.meta.done);
        assert_eq!(r.meta.tags, vec!["a".to_owned()]);
        assert!(r.meta.updated.is_some());
    }

    /// A temp dir, removed on drop.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "switchyard-api-{}-{}-{tag}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn with_store<'a>(snap: &'a Snapshot, store: &'a Store) -> Ctx<'a> {
        Ctx::new(snap).with_store(Some(store))
    }

    /// A host that records the flips it is handed and reports a config error.
    #[derive(Default)]
    struct FlipHost(
        std::sync::Mutex<Vec<ClassFlips>>,
        std::sync::Mutex<Vec<(String, Option<Class>)>>,
    );

    impl Host for FlipHost {
        fn class_flips_changed(&self, flips: ClassFlips) {
            self.0.lock().unwrap().push(flips);
        }

        fn class_flip_stored(&self, key: &str, class: Option<Class>) {
            self.1.lock().unwrap().push((key.to_owned(), class));
        }

        fn config_error(&self) -> Option<String> {
            Some("unknown key `work_repo`".into())
        }
    }

    #[test]
    fn an_override_is_stored_and_handed_to_the_host() {
        let dir = Dir::new("override");
        let path = dir.0.join(crate::store::DB_FILE);
        let snap = Snapshot::empty();
        let host = FlipHost::default();
        {
            let store = Store::open(&path).unwrap();
            let ctx = with_store(&snap, &store).with_host(&host);
            for body in [
                json!({ "key": "garden", "class": "work" }),
                json!({ "key": "toys", "class": "personal" }),
                json!({ "key": "toys", "class": null }),
            ] {
                assert_eq!(api(&ctx, "POST", "/api/override", Some(&body)).status, 200);
            }
        }
        let handed = host.0.lock().unwrap().clone();
        assert_eq!(handed.len(), 3);
        assert_eq!(
            handed[1],
            ClassFlips::from([
                ("garden".to_owned(), Class::Work),
                ("toys".to_owned(), Class::Personal)
            ])
        );
        assert_eq!(
            handed[2],
            ClassFlips::from([("garden".to_owned(), Class::Work)])
        );
        // After a restart: still there.
        let store = Store::open(&path).unwrap();
        assert_eq!(store.class_override("garden").unwrap(), Some(Class::Work));
        assert_eq!(store.class_override("toys").unwrap(), None);
        // The config error rides on /api/live; absent without one.
        let ctx = with_store(&snap, &store).with_host(&host);
        let live = api(&ctx, "GET", "/api/live", None);
        assert_eq!(live.body["config_error"], "unknown key `work_repo`");
        let live = api(&with_store(&snap, &store), "GET", "/api/live", None);
        assert!(live.body.get("config_error").is_none(), "{}", live.body);
        // Stored but not read back (a row the read can't take): the change alone is handed over.
        unreadable_flip(&path);
        let body = json!({ "key": "toys", "class": "work" });
        let ctx = with_store(&snap, &store).with_host(&host);
        assert_eq!(api(&ctx, "POST", "/api/override", Some(&body)).status, 200);
        assert_eq!(host.0.lock().unwrap().len(), 3, "no set read back");
        assert_eq!(
            *host.1.lock().unwrap(),
            [("toys".to_owned(), Some(Class::Work))]
        );
    }

    /// A host with the shared project-classes file's handle.
    struct ClassesHost(SharedClasses);

    impl Host for ClassesHost {
        fn project_classes(&self) -> Option<SharedClasses> {
            Some(self.0.clone())
        }
    }

    #[test]
    fn with_the_shared_file_an_override_is_written_to_it_not_the_store() {
        let dir = Dir::new("shared");
        let file = dir.0.join("project-classes.json");
        let db = dir.0.join(crate::store::DB_FILE);
        let mut store = Store::open(&db).unwrap();
        let logged = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink = Arc::clone(&logged);
        store.set_log(move |l| sink.lock().unwrap().push(l.to_owned()));
        store
            .set_class_override("garden", Some(Class::Personal), 1)
            .unwrap();
        store
            .set_class_override("kite", Some(Class::Work), 1)
            .unwrap();
        let text = "{\n  \"_doc\": \"kept\",\n  \"work\": [\"harbour-*\"],\n  \"tooling\": []\n}\n";
        std::fs::write(&file, text).unwrap();
        let classes = SharedClasses::open(file.clone(), None);
        let host = ClassesHost(classes.clone());
        let garden = |s: &mut Session| {
            s.project = Some("garden".into());
            s.class = Class::Personal;
        };
        let snap = Snapshot {
            at: now_ms(),
            live: Vec::new(),
            sessions: Arc::new(vec![Arc::new(row("g1", garden, None))]),
        };
        let ctx = with_store(&snap, &store).with_host(&host);
        let post = |key: &str, class: Value| {
            api(
                &ctx,
                "POST",
                "/api/override",
                Some(&json!({ "key": key, "class": class })),
            )
        };
        // The file classifies: the stored flip shows nowhere.
        let one = api(&ctx, "GET", "/api/projects/garden", None).body;
        assert_eq!(one["project"]["override"], Value::Null);
        assert_eq!(post("garden", json!("work")).status, 200);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            text.replace("[\"harbour-*\"]", "[\"harbour-*\", \"garden\"]")
        );
        assert_eq!(
            store.class_override("garden").unwrap(),
            None,
            "a work flip drops the stored one: the file has it"
        );
        assert_eq!(store.class_override("kite").unwrap(), Some(Class::Work));
        // The new rules are in the handle at once, so the answers show them before the tick.
        assert!(classes.rules().unwrap().is_work("garden"));
        let one = api(&ctx, "GET", "/api/projects/garden", None).body;
        assert_eq!(one["project"]["class"], "work");
        // Back: the exact entry goes, and the store keeps a personal flip. Clearing has nothing
        // to clear in the file and leaves the store alone.
        assert_eq!(post("garden", json!("personal")).status, 200);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert_eq!(
            store.class_override("garden").unwrap(),
            Some(Class::Personal)
        );
        assert_eq!(post("kite", Value::Null).status, 200);
        assert_eq!(post("garden", Value::Null).status, 200);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert_eq!(store.class_override("kite").unwrap(), Some(Class::Work));
        assert_eq!(
            store.class_override("garden").unwrap(),
            Some(Class::Personal)
        );
        // So with `work_repos: ["garden"]` (personal by its stored flip before the file), the
        // toggles leave garden personal for `classes migrate` too: it is not added.
        let rules = crate::model::ProjectClasses::parse(text).unwrap();
        let plan = crate::classify::migration_plan(
            &rules,
            &["garden".to_owned()],
            &store.class_overrides().unwrap(),
        );
        assert!(!plan.add.contains(&"garden".to_owned()), "{plan:?}");
        assert_eq!(plan.overridden, 1);
        // A refused flip leaves the stored one.
        store
            .set_class_override("harbour-crane", Some(Class::Work), 2)
            .unwrap();
        assert_eq!(post("harbour-crane", json!("personal")).status, 409);
        assert_eq!(
            store.class_override("harbour-crane").unwrap(),
            Some(Class::Work)
        );
        store.set_class_override("harbour-crane", None, 3).unwrap();
        // A store that can't be written: logged once, and the file's answer stands.
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch("ALTER TABLE class_override RENAME TO class_override_gone")
            .unwrap();
        for _ in 0..2 {
            assert_eq!(post("garden", json!("work")).status, 200);
            assert_eq!(post("garden", json!("personal")).status, 200);
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        let lines = logged.lock().unwrap().clone();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].contains("stored flip not updated"), "{lines:?}");
        rusqlite::Connection::open(&db)
            .unwrap()
            .execute_batch("ALTER TABLE class_override_gone RENAME TO class_override")
            .unwrap();
        // A key that can't be an exact entry: 400, nothing written (the file would no longer
        // check out, or the key would become a prefix rule).
        for key in ["a/b", "*", "harbour-*"] {
            let r = post(key, json!("work"));
            assert_eq!(
                (r.status, r.body["code"].as_str()),
                (400, Some("bad_request")),
                "{key}"
            );
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // A prefix entry can't be undone here: refused, nothing written.
        let r = post("harbour-crane", json!("personal"));
        assert_eq!(
            (r.status, r.body["code"].as_str()),
            (409, Some("classes_file_cannot"))
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        // The file has problems: every flip is refused, and /api/live says so.
        let broken = SharedClasses::default();
        std::fs::write(&file, "{\"work\": 1}").unwrap();
        let broken_host = ClassesHost(SharedClasses::open(file.clone(), None));
        let ctx = with_store(&snap, &store).with_host(&broken_host);
        let r = api(
            &ctx,
            "POST",
            "/api/override",
            Some(&json!({ "key": "garden", "class": "work" })),
        );
        assert_eq!(
            (r.status, r.body["code"].as_str()),
            (409, Some("classes_file_invalid"))
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"work\": 1}");
        let live = api(&ctx, "GET", "/api/live", None).body;
        assert!(
            live["classes_error"]
                .as_str()
                .unwrap()
                .starts_with("`work` must be a list"),
            "{live}"
        );
        // Fixed on disk before the engine's poll: a flip reads the file itself, and its write
        // clears the stale problem.
        std::fs::write(&file, r#"{"work": []}"#).unwrap();
        let r = api(
            &ctx,
            "POST",
            "/api/override",
            Some(&json!({ "key": "garden", "class": "work" })),
        );
        assert_eq!(r.status, 200, "{:?}", r.body);
        assert_eq!(broken_host.0.error(), None);
        assert!(broken_host.0.rules().unwrap().is_work("garden"));
        std::fs::write(&file, text).unwrap();
        // No file (or a handle naming none): the store, as before; also right after the file
        // is removed, before the engine's poll drops the rules it had (the first handle).
        std::fs::remove_file(&file).unwrap();
        assert!(classes.rules().is_some(), "not polled yet");
        for host in [
            ClassesHost(classes.clone()),
            ClassesHost(SharedClasses::open(file.clone(), None)),
            ClassesHost(broken),
        ] {
            let ctx = with_store(&snap, &store).with_host(&host);
            let r = api(
                &ctx,
                "POST",
                "/api/override",
                Some(&json!({ "key": "pond", "class": "work" })),
            );
            assert_eq!(r.status, 200);
            assert!(!file.exists());
            assert_eq!(store.class_override("pond").unwrap(), Some(Class::Work));
            store.set_class_override("pond", None, 3).unwrap();
            assert!(
                api(&ctx, "GET", "/api/live", None)
                    .body
                    .get("classes_error")
                    .is_none()
            );
        }
        // A file made a moment ago, before any poll has read it: the flip goes to it.
        let fresh = ClassesHost(SharedClasses::open(file.clone(), None));
        assert!(fresh.0.rules().is_none());
        std::fs::write(&file, r#"{"work": []}"#).unwrap();
        let ctx = with_store(&snap, &store).with_host(&fresh);
        let r = api(
            &ctx,
            "POST",
            "/api/override",
            Some(&json!({ "key": "pond", "class": "work" })),
        );
        assert_eq!(r.status, 200);
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"work": ["pond"]}"#
        );
        assert_eq!(store.class_override("pond").unwrap(), None);
        assert!(fresh.0.rules().unwrap().is_work("pond"), "applied at once");
    }

    #[test]
    fn tooling_is_marked_filtered_and_finished_only_once_merged() {
        let dir = Dir::new("tooling");
        let file = dir.0.join("project-classes.json");
        let store = Store::open(&dir.0.join(crate::store::DB_FILE)).unwrap();
        let text = r#"{"_doc": "kept", "work": ["lighthouse"], "tooling": ["toolbox"]}"#;
        std::fs::write(&file, text).unwrap();
        let host = ClassesHost(SharedClasses::open(file.clone(), None));
        let pr = |n: u32, state: &str| Pr {
            number: Some(n),
            url: None,
            repo: Some("example/repo".into()),
            state: Some(state.into()),
            branch: None,
        };
        // As the engine leaves them: class and tooling from the file; the verdicts are recomputed.
        let in_project = |p: &'static str, class: Class, tooling: bool, prs: Vec<Pr>| {
            move |s: &mut Session| {
                s.project = Some(p.into());
                (s.class, s.tooling, s.prs) = (class, tooling, prs);
            }
        };
        let rows = [
            row(
                "w1",
                in_project("lighthouse", Class::Work, false, vec![pr(1, "open")]),
                None,
            ),
            row(
                "t1",
                in_project("toolbox", Class::Work, true, vec![pr(2, "open")]),
                None,
            ),
            row(
                "t2",
                in_project("toolbox", Class::Work, true, vec![pr(3, "merged")]),
                None,
            ),
            row(
                "p1",
                in_project("garden", Class::Personal, false, vec![pr(4, "merged")]),
                None,
            ),
            row(
                "p2",
                in_project("meadow", Class::Personal, false, vec![pr(5, "OPEN")]),
                None,
            ),
        ];
        let snap = Snapshot {
            at: now_ms(),
            live: Vec::new(),
            sessions: Arc::new(rows.into_iter().map(Arc::new).collect()),
        };
        let ctx = with_store(&snap, &store).with_host(&host);
        let projects = |q: &str| -> Vec<(String, bool, Option<bool>, String)> {
            let p: ProjectsResponse = typed(api(&ctx, "GET", &format!("/api/projects{q}"), None));
            let mut out: Vec<_> = p
                .projects
                .into_iter()
                .map(|p| (p.key, p.tooling, p.pr_finished, wire_name(&p.class)))
                .collect();
            out.sort();
            out
        };
        let v = |k: &str, t, f: Option<bool>, c: &str| (k.to_owned(), t, f, c.to_owned());
        assert_eq!(
            projects(""),
            [
                v("garden", false, Some(true), "personal"),
                v("lighthouse", false, Some(true), "work"),
                v("meadow", false, Some(false), "personal"),
                v("toolbox", true, Some(false), "work"),
            ]
        );
        assert_eq!(
            projects("?tooling=1"),
            [v("toolbox", true, Some(false), "work")]
        );
        assert_eq!(projects("?class=work&tooling=0").len(), 1);
        assert_eq!(
            api(&ctx, "GET", "/api/projects?tooling=yes", None).status,
            400
        );
        // Sessions: the filter, and each session's own verdict.
        let sessions = |q: &str| -> Vec<(String, Option<bool>)> {
            let r: SessionsResponse = typed(api(&ctx, "GET", &format!("/api/sessions?{q}"), None));
            let mut out: Vec<_> = r
                .sessions
                .into_iter()
                .map(|r| (r.session.id, r.session.pr_finished))
                .collect();
            out.sort();
            out
        };
        assert_eq!(
            sessions("tooling=1"),
            [("t1".to_owned(), None), ("t2".to_owned(), None)],
            "the list answers the engine's rows as they are"
        );
        assert_eq!(sessions("tooling=0").len(), 3);
        assert_eq!(
            api(&ctx, "GET", "/api/sessions?tooling=2", None).status,
            400
        );
        let detail = |id: &str| api(&ctx, "GET", &format!("/api/sessions/{id}"), None).body;
        let d = detail("t2");
        assert_eq!(
            (
                d["session"]["tooling"].clone(),
                d["session"]["pr_finished"].clone()
            ),
            (json!(true), json!(true))
        );
        assert_eq!(detail("t1")["session"]["pr_finished"], json!(false));
        assert_eq!(detail("w1")["session"]["pr_finished"], json!(true));
        assert_eq!(detail("p2")["session"]["pr_finished"], json!(false));
        let one = api(&ctx, "GET", "/api/projects/toolbox", None).body;
        assert_eq!(one["project"]["tooling"], json!(true));
        assert_eq!(one["sessions"][0]["tooling"], json!(true));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "only read");
    }

    /// A row in the flip table whose class is a blob, not text, through a second connection: the store's
    /// reads of the table fail, its writes don't.
    fn unreadable_flip(db: &std::path::Path) {
        let conn = rusqlite::Connection::open(db).unwrap();
        conn.execute_batch(
            "PRAGMA ignore_check_constraints = ON;
             INSERT INTO class_override (project, class, updated) VALUES ('odd', X'01', 0);",
        )
        .unwrap();
    }

    /// A host whose engine classifies with `0`.
    struct ConfigHost(Config);

    impl Host for ConfigHost {
        fn class_config(&self) -> Option<Config> {
            Some(self.0.clone())
        }
    }

    #[test]
    fn a_pinned_session_of_a_provider_that_is_off_is_left_out_of_live() {
        let dir = Dir::new("pins-off");
        let store = Store::open(&dir.0.join(crate::store::DB_FILE)).unwrap();
        for reference in ["claude_code:a", "opencode:b", "nobody:c", "bare"] {
            store
                .update_meta(MetaKind::Session, reference, 1, |m| m.pinned = true)
                .unwrap();
        }
        let snap = Snapshot::default();
        let mut cfg = Config::defaults(&crate::model::Paths {
            home: "/h".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        let off = crate::model::PluginConfig {
            enabled: Some(false),
            ..Default::default()
        };
        cfg.plugins.insert(crate::providers::opencode::ID, off);
        let host = ConfigHost(cfg);
        let ctx = with_store(&snap, &store).with_host(&host);
        let live: LiveResponse = typed(api(&ctx, "GET", "/api/live", None));
        let mut refs: Vec<&str> = live.pinned.iter().map(|p| p.reference.as_str()).collect();
        refs.sort();
        assert_eq!(refs, ["bare", "claude_code:a"]);
        // Kept: on again, it is back.
        let ctx = with_store(&snap, &store).with_host(&NoHost);
        let live: LiveResponse = typed(api(&ctx, "GET", "/api/live", None));
        assert_eq!(live.pinned.len(), 3);
    }

    #[test]
    fn a_flip_set_or_cleared_shows_before_the_engines_next_tick() {
        let dir = Dir::new("flipnow");
        let store = Store::open(&dir.0.join(crate::store::DB_FILE)).unwrap();
        // The engine flipped garden to work at its last tick; the flip has since been cleared.
        let garden = |s: &mut Session| {
            s.project = Some("garden".into());
            s.class = Class::Work;
        };
        let snap = Snapshot {
            at: now_ms(),
            live: Vec::new(),
            sessions: Arc::new(vec![Arc::new(row("g1", garden, None))]),
        };
        let mut cfg = Config::defaults(&crate::model::Paths {
            home: "/h".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        let host = ConfigHost(cfg.clone());
        let classes = |host: &dyn Host| {
            let ctx = with_store(&snap, &store).with_host(host);
            let list = api(&ctx, "GET", "/api/projects", None).body;
            let one = api(&ctx, "GET", "/api/projects/garden", None).body;
            let session = api(&ctx, "GET", "/api/sessions/g1?prose=0", None).body;
            [
                list["projects"][0]["class"].clone(),
                list["projects"][0]["override"].clone(),
                one["project"]["class"].clone(),
                one["sessions"][0]["class"].clone(),
                session["session"]["class"].clone(),
                session["override"].clone(),
            ]
        };
        // Cleared: the base rule (garden isn't a work repo), not the row's stale class.
        let (p, none) = (json!("personal"), Value::Null);
        assert_eq!(
            classes(&host),
            [p.clone(), none.clone(), p.clone(), p.clone(), p, none]
        );
        // Without the engine's config: the row's class.
        assert_eq!(classes(&NoHost)[0], "work");
        // Set to personal while the base rule says work: the flip.
        cfg.work_repos = vec!["garden".into()];
        store
            .set_class_override("garden", Some(Class::Personal), 1)
            .unwrap();
        let got = classes(&ConfigHost(cfg.clone()));
        assert_eq!(got[0], "personal");
        assert_eq!(got[1], "personal");
        assert_eq!(got[4], "personal");
        // The flips can't be read: the engine's class (the row's), not the base rule.
        unreadable_flip(&dir.0.join(crate::store::DB_FILE));
        let got = classes(&ConfigHost(cfg));
        assert_eq!(
            got,
            [
                json!("work"),
                Value::Null,
                json!("work"),
                json!("work"),
                json!("work"),
                Value::Null
            ]
        );
    }

    #[test]
    fn settings_and_meta_persist_across_a_restart() {
        let dir = Dir::new("persist");
        let path = dir.0.join(crate::store::DB_FILE);
        let snap = Snapshot {
            at: now_ms(),
            live: vec![row("a", |_| {}, Some(LiveStatus::Idle))],
            sessions: Arc::new(vec![
                Arc::new(row("a", |_| {}, Some(LiveStatus::Idle))),
                Arc::new(row("b", |_| {}, None)),
            ]),
        };
        let mut changed = serde_json::to_value(Settings::default()).unwrap();
        changed["skin"] = "starship".into();
        changed["overlay"] = true.into();
        changed["stale_after_s"] = 600.into();
        {
            let store = Store::open(&path).unwrap();
            let ctx = with_store(&snap, &store);
            assert_eq!(
                api(&ctx, "PUT", "/api/settings", Some(&changed)).status,
                200
            );
            let pin = json!({ "kind": "session", "ref": "a", "pinned": true, "tags": ["x"] });
            let r: MetaResponse = typed(api(&ctx, "POST", "/api/meta", Some(&pin)));
            assert!(r.meta.pinned);
            // Omitted fields keep their value.
            let done = json!({ "kind": "session", "ref": "a", "done": true });
            let r: MetaResponse = typed(api(&ctx, "POST", "/api/meta", Some(&done)));
            assert!(r.meta.pinned && r.meta.done);
            assert_eq!(r.meta.tags, ["x"]);
            // Pinned a moment later, so the pin order doesn't come down to the kind tiebreak
            // (`pinned_at` is in milliseconds).
            std::thread::sleep(std::time::Duration::from_millis(5));
            let project = json!({ "kind": "project", "ref": "switchyard", "pinned": true });
            assert_eq!(api(&ctx, "POST", "/api/meta", Some(&project)).status, 200);
        }
        // The app restarted: a new store over the same file.
        let store = Store::open(&path).unwrap();
        let ctx = with_store(&snap, &store);
        let got = api(&ctx, "GET", "/api/settings", None);
        assert_eq!(got.body, changed);
        let live: LiveResponse = typed(api(&ctx, "GET", "/api/live", None));
        let pins: Vec<(MetaKind, &str)> = live
            .pinned
            .iter()
            .map(|p| (p.kind, p.reference.as_str()))
            .collect();
        assert_eq!(
            pins,
            [(MetaKind::Session, "a"), (MetaKind::Project, "switchyard")]
        );
        let meta = live.sessions[0].meta.as_ref().unwrap();
        assert!(meta.pinned && meta.done);
        let list: SessionsResponse = typed(api(&ctx, "GET", "/api/sessions", None));
        let metas: Vec<bool> = list.sessions.iter().map(|r| r.meta.is_some()).collect();
        assert_eq!(metas, [true, false]);
        let only = |q: &str| -> Vec<String> {
            let r: SessionsResponse = typed(api(&ctx, "GET", &format!("/api/sessions?{q}"), None));
            ids(&r.sessions, |r| &r.session.id)
        };
        assert_eq!(only("pinned=1"), ["a"]);
        assert_eq!(only("tag=x"), ["a"]);
        assert!(only("tag=y").is_empty());
        assert_eq!(only("pinned=0").len(), 2);
    }

    #[test]
    fn two_agents_with_the_same_session_id_are_kept_apart() {
        // AC #26: rows, meta, live status and Open of `claude_code:x` and `opencode:x`.
        let store = Store::open_in_memory().unwrap();
        let oc = |s: &mut Session| s.provider = crate::providers::opencode::ID;
        let snap = Snapshot {
            at: now_ms(),
            live: vec![row("x", |_| {}, Some(LiveStatus::Busy))],
            sessions: Arc::new(vec![
                Arc::new(row("x", |_| {}, Some(LiveStatus::Busy))),
                Arc::new(row("x", oc, None)),
            ]),
        };
        let ctx = with_store(&snap, &store);
        // A bare id is refused, naming both refs; each ref answers its own row.
        for path in ["/api/sessions/x", "/api/sessions/x/open"] {
            let method = if path.ends_with("open") {
                "POST"
            } else {
                "GET"
            };
            let r = api(&ctx, method, path, None);
            assert_eq!(
                (r.status, &r.body["code"]),
                (409, &json!("ambiguous")),
                "{path}"
            );
            let msg = r.body["error"].as_str().unwrap();
            assert!(
                msg.contains("claude_code:x") && msg.contains("opencode:x"),
                "{msg}"
            );
        }
        for p in ["claude_code", "opencode"] {
            let d: SessionDetail = typed(api(
                &ctx,
                "GET",
                &format!("/api/sessions/{p}:x?prose=0"),
                None,
            ));
            assert_eq!(d.session.session.provider.as_str(), p);
            assert_eq!(d.session.status.is_some(), p == "claude_code", "{p}");
        }
        // Meta on one is not the other's.
        let r = api(
            &ctx,
            "POST",
            "/api/meta",
            Some(&json!({ "kind": "session", "ref": "opencode:x", "pinned": true })),
        );
        assert_eq!(r.status, 200, "{}", r.body);
        let rows: SessionsResponse = typed(api(&ctx, "GET", "/api/sessions", None));
        let pinned: Vec<(&str, bool)> = rows
            .sessions
            .iter()
            .map(|r| {
                (
                    r.session.provider.as_str(),
                    r.meta.as_ref().is_some_and(|m| m.pinned),
                )
            })
            .collect();
        assert!(
            pinned.contains(&("opencode", true)) && pinned.contains(&("claude_code", false)),
            "{pinned:?}"
        );
        let live: LiveResponse = typed(api(&ctx, "GET", "/api/live", None));
        assert_eq!(live.sessions.len(), 1);
        assert_eq!(
            live.sessions[0].session.provider,
            crate::providers::claude_code::ID
        );
        assert!(live.sessions[0].meta.as_ref().is_none_or(|m| !m.pinned));
        let pins: Vec<String> = live.pinned.iter().map(|p| p.reference.clone()).collect();
        assert_eq!(pins, ["opencode:x"]);
    }

    #[test]
    fn a_hold_round_trips_through_meta_live_and_sessions() {
        let store = Store::open_in_memory().unwrap();
        let snap = Snapshot {
            at: now_ms(),
            live: vec![row("a", |_| {}, Some(LiveStatus::Idle))],
            sessions: Arc::new(vec![
                Arc::new(row("a", |_| {}, Some(LiveStatus::Idle))),
                Arc::new(row("b", |_| {}, None)),
            ]),
        };
        let ctx = with_store(&snap, &store);
        let post = |body: Value| -> UserMeta {
            let r: MetaResponse = typed(api(&ctx, "POST", "/api/meta", Some(&body)));
            r.meta
        };
        // Not held: the meta answers without the hold's keys.
        let pin = api(
            &ctx,
            "POST",
            "/api/meta",
            Some(&json!({ "kind": "session", "ref": "a", "pinned": true })),
        );
        assert!(pin.body["meta"].get("held_at").is_none(), "{}", pin.body);
        let held = post(
            json!({ "kind": "session", "ref": "a", "held": true, "hold_note": "SY-12 check" }),
        );
        let at = held.held_at.expect("held");
        assert_eq!(held.hold_note.as_deref(), Some("SY-12 check"));
        assert!(held.pinned, "the rest kept");
        // Held again: a fresh hold (as of now), the note kept; a note alone replaces the note
        // and keeps the time.
        std::thread::sleep(std::time::Duration::from_millis(2));
        let again = post(json!({ "kind": "session", "ref": "a", "held": true }));
        assert!(again.held_at.unwrap() > at);
        assert_eq!(again.hold_note.as_deref(), Some("SY-12 check"));
        let at = again.held_at.unwrap();
        let noted = post(json!({ "kind": "session", "ref": "a", "hold_note": "a reply" }));
        assert_eq!(
            (noted.held_at, noted.hold_note.as_deref()),
            (Some(at), Some("a reply"))
        );
        // A long note is cut to its maximum.
        let long = "n".repeat(HOLD_NOTE_MAX + 50);
        let cut = post(json!({ "kind": "session", "ref": "a", "hold_note": long }));
        assert_eq!(cut.hold_note.unwrap().len(), HOLD_NOTE_MAX);
        let noted = post(json!({ "kind": "session", "ref": "a", "hold_note": "a reply" }));
        assert_eq!(noted.held_at, Some(at));
        // A note alone doesn't hold a session that isn't.
        let b = post(json!({ "kind": "session", "ref": "b", "hold_note": "x" }));
        assert_eq!((b.held_at, b.hold_note), (None, None));
        // Live rows, the sessions list and its filter carry it.
        let live: LiveResponse = typed(api(&ctx, "GET", "/api/live", None));
        let meta = live.sessions[0].meta.as_ref().unwrap();
        assert_eq!(
            (meta.held_at, meta.hold_note.as_deref()),
            (Some(at), Some("a reply"))
        );
        let raw = api(&ctx, "GET", "/api/live", None);
        assert_eq!(raw.body["sessions"][0]["meta"]["held_at"], at);
        let only = |q: &str| -> Vec<String> {
            let r: SessionsResponse = typed(api(&ctx, "GET", &format!("/api/sessions?{q}"), None));
            ids(&r.sessions, |r| &r.session.id)
        };
        assert_eq!(only("held=1"), ["a"]);
        assert_eq!(only("held=0").len(), 2);
        // Unheld: the note goes too.
        let un = post(json!({ "kind": "session", "ref": "a", "held": false, "hold_note": "y" }));
        assert_eq!((un.held_at, un.hold_note.as_deref()), (None, None));
        assert!(only("held=1").is_empty());
        // Unheld again: nothing written (the meta as it was, its `updated` kept); unknown, none
        // made. With another change it is written.
        std::thread::sleep(std::time::Duration::from_millis(2));
        assert_eq!(
            post(json!({ "kind": "session", "ref": "a", "held": false })),
            un
        );
        let none = post(json!({ "kind": "session", "ref": "zz", "held": false }));
        assert_eq!((none.held_at, none.updated), (None, None));
        assert_eq!(store.meta(MetaKind::Session, "zz").unwrap(), None);
        let done = post(json!({ "kind": "session", "ref": "a", "held": false, "done": true }));
        assert!(done.done && done.updated > un.updated);
        // Projects can't be held; unknown keys are still refused.
        let project = json!({ "kind": "project", "ref": "garden", "held": true });
        assert_eq!(api(&ctx, "POST", "/api/meta", Some(&project)).status, 400);
        let bad = json!({ "kind": "session", "ref": "a", "hold": true });
        assert_eq!(api(&ctx, "POST", "/api/meta", Some(&bad)).status, 400);
    }

    #[test]
    fn live_staleness_follows_the_stored_threshold() {
        let store = Store::open_in_memory().unwrap();
        let snap = Snapshot {
            at: now_ms() - 120_000,
            live: vec![row("a", |_| {}, Some(LiveStatus::Busy))],
            sessions: Arc::new(vec![]),
        };
        let ctx = with_store(&snap, &store);
        let stale =
            |ctx: &Ctx| api(ctx, "GET", "/api/live", None).body["sessions"][0]["stale"].clone();
        assert_eq!(stale(&ctx), true, "default 90 s");
        let mut s = serde_json::to_value(Settings::default()).unwrap();
        s["stale_after_s"] = 300.into();
        assert_eq!(api(&ctx, "PUT", "/api/settings", Some(&s)).status, 200);
        assert_eq!(stale(&ctx), false);
        // An invalid PUT stores nothing.
        s["stale_after_s"] = 1.into();
        assert_eq!(api(&ctx, "PUT", "/api/settings", Some(&s)).status, 400);
        assert_eq!(store.settings().unwrap().stale_after_s, 300);
    }

    /// Counts the index re-reads it was asked for.
    #[derive(Default)]
    struct CountingHost(std::sync::atomic::AtomicUsize);

    impl Host for CountingHost {
        fn reindex(&self) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }

    impl CountingHost {
        fn count(&self) -> usize {
            self.0.load(std::sync::atomic::Ordering::Relaxed)
        }
    }

    /// A snapshot with a desktop session "d" (its record at `record`), a CLI session "c" (no
    /// record), and a live session "z" with no index row.
    fn archive_snapshot(record: &std::path::Path) -> Snapshot {
        let mut d = row(
            "d",
            |s| {
                s.kind = SessionKind::Code;
                s.archivable = true;
            },
            None,
        );
        d.record = Some(record.to_path_buf());
        Snapshot {
            at: 1,
            live: vec![row("z", |_| {}, Some(LiveStatus::Busy))],
            sessions: Arc::new(vec![Arc::new(d), Arc::new(row("c", |_| {}, None))]),
        }
    }

    fn code_of(r: &ApiResponse) -> (u16, &str) {
        (r.status, r.body["code"].as_str().unwrap_or("(none)"))
    }

    #[test]
    fn archive_flips_the_desktop_record_and_asks_for_a_reindex() {
        let dir = Dir::new("archive");
        let record = dir.0.join("local_d.json");
        let text = "{\"sessionId\": \"local_d\", \"cliSessionId\": \"d\", \"isArchived\": false}";
        std::fs::write(&record, text).unwrap();
        let snap = archive_snapshot(&record);
        let host = CountingHost::default();
        let ctx = Ctx::new(&snap).with_host(&host);
        let post = |id: &str, body: Value| {
            api(
                &ctx,
                "POST",
                &format!("/api/sessions/{id}/archive"),
                Some(&body),
            )
        };
        let r: OkResponse = typed(post("d", json!({ "archived": true })));
        assert!(r.ok);
        assert_eq!(
            std::fs::read_to_string(&record).unwrap(),
            text.replace("false", "true")
        );
        assert_eq!(host.count(), 1);
        // Already set: no write, still a re-read (as ccsessiond's `refresh(force_index=True)`).
        assert_eq!(post("d", json!({ "archived": true })).status, 200);
        assert_eq!(host.count(), 2);
        assert_eq!(post("d", json!({ "archived": false })).status, 200);
        assert_eq!(std::fs::read_to_string(&record).unwrap(), text);
        assert_eq!(host.count(), 3);
        assert_eq!(
            api(&ctx, "GET", "/api/sessions/d/archive", None).status,
            405
        );
    }

    #[test]
    fn archive_refusals_carry_ccsessions_status_and_code() {
        let dir = Dir::new("refusals");
        let record = dir.0.join("local_d.json");
        let snap = archive_snapshot(&record);
        let host = CountingHost::default();
        let ctx = Ctx::new(&snap).with_host(&host);
        let post = |id: &str, body: Option<Value>| {
            api(
                &ctx,
                "POST",
                &format!("/api/sessions/{id}/archive"),
                body.as_ref(),
            )
        };
        let flag = Some(json!({ "archived": true }));
        for bad in [None, Some(json!({})), Some(json!({ "archived": "yes" }))] {
            assert_eq!(code_of(&post("d", bad)), (400, "bad_request"));
        }
        // Other keys are ignored, as in ccsession: this one reaches the record lookup.
        let extra = Some(json!({ "archived": true, "x": 1 }));
        assert_eq!(code_of(&post("d", extra)), (404, "record_gone"));
        assert_eq!(code_of(&post("nope", flag.clone())), (404, "not_found"));
        let r = post("z", flag.clone());
        assert_eq!(code_of(&r), (404, "not_found"), "live only, no index row");
        assert_eq!(r.body["error"], "no such session: z");
        assert_eq!(code_of(&post("c", flag.clone())), (409, "not_desktop"));
        assert_eq!(code_of(&post("d", flag.clone())), (404, "record_gone"));
        let two = "{\"isArchived\": false, \"x\": {\"isArchived\": false}}";
        std::fs::write(&record, two).unwrap();
        let r = post("d", flag.clone());
        assert_eq!(code_of(&r), (409, "not_single_flag"));
        assert_eq!(r.body["error"], "2 isArchived flags in the record");
        let broken = "{\"isArchived\": false,";
        std::fs::write(&record, broken).unwrap();
        assert_eq!(
            code_of(&post("d", flag.clone())),
            (409, "unreadable_record")
        );
        assert_eq!(std::fs::read_to_string(&record).unwrap(), broken);
        // A dir where the record should be: neither missing nor a file.
        std::fs::remove_file(&record).unwrap();
        std::fs::create_dir(&record).unwrap();
        assert_eq!(code_of(&post("d", flag)), (500, "archive_failed"));
        assert_eq!(host.count(), 0, "no re-read after a refusal");
        let e: ApiErrorBody = serde_json::from_value(post("c", None).body).unwrap();
        assert_eq!(e.code.as_deref(), Some("bad_request"));
    }

    #[test]
    fn trailing_slash_and_method_case_are_tolerated() {
        assert_eq!(call("get", "/api/live/", None).status, 200);
    }

    #[test]
    fn percent_decode_handles_escapes_plus_and_malformed_input() {
        assert_eq!(percent_decode("a%20b+c", true), "a b c");
        assert_eq!(percent_decode("a+b", false), "a+b");
        assert_eq!(percent_decode("100%", false), "100%");
        assert_eq!(percent_decode("%zz%4", false), "%zz%4");
        assert_eq!(percent_decode("%C3%A9", false), "é");
        assert_eq!(
            query_param("q=x&class=work", "class").as_deref(),
            Some("work")
        );
        assert_eq!(query_param("", "class"), None);
    }
}
