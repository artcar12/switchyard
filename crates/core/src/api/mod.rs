//! The REST-shaped api behind the UI's transport seam (spec §3): `api(method, path, body)`. The
//! Tauri `api` command forwards to it over IPC; a v2 HTTP server could forward to it too.
//!
//! `/api/live` and `/api/sessions` answer from the engine's snapshot (`engine::Snapshot`), which the
//! caller passes in. The other routes answer with empty, well-typed bodies until the store lands
//! (phase 6): writes are validated and echoed but not stored; actions (open, summary, open config)
//! are stubs. Settings are the defaults until the store keeps them, and no session has meta yet.
//!
//! ## Actions that need the app
//!
//! Every UI action goes through this one seam; the app has no per-action commands. Actions the
//! core can't do on its own (open a session, open the config file) will be served through a host
//! trait the app implements and passes into `api()` (phase 4). Until then those routes are stubs.
//!
//! ## Project keys
//!
//! A project key is the project's name: the repo directory under `Config::projects_root`, with
//! `.claude/worktrees/<x>` folded into its repo (`Session::project`). It does not include the
//! class, so the per-project flip never changes a key. Sessions with no project have no key
//! (`project_key: null`). The api makes keys (`project_key`); the UI only passes back the
//! `project_key` it was given, URL-encoded in paths.

mod types;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use types::*;

use crate::engine::{Row, Snapshot};
use crate::model::{Class, LiveStatus, Settings, UserMeta};

/// Every route the api answers, as (method, path). `{key}` is a URL-encoded project key and
/// `{id}` a URL-encoded session id.
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/live"),
    ("GET", "/api/projects"),
    ("GET", "/api/projects/{key}"),
    ("POST", "/api/projects/{key}/summary"),
    ("GET", "/api/sessions"),
    ("POST", "/api/sessions/{id}/open"),
    ("POST", "/api/sessions/{id}/archive"),
    ("GET", "/api/search"),
    ("GET", "/api/facets"),
    ("POST", "/api/meta"),
    ("POST", "/api/override"),
    ("GET", "/api/settings"),
    ("PUT", "/api/settings"),
    ("POST", "/api/config/open"),
];

/// The project key for a session's project (see the module docs): the project name, or `None`.
pub fn project_key(project: Option<&str>) -> Option<String> {
    project.filter(|p| !p.is_empty()).map(str::to_owned)
}

/// Answer one request from `snapshot` (the engine's current one). `path` may carry a query
/// string; `body` is the parsed JSON body, if any.
pub fn api(snapshot: &Snapshot, method: &str, path: &str, body: Option<&Value>) -> ApiResponse {
    let method = method.to_ascii_uppercase();
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let route = if route.len() > 1 {
        route.trim_end_matches('/')
    } else {
        route
    };

    match route {
        "/api/live" => only(&method, &["GET"], || {
            ok(&live(snapshot, now_ms(), &Settings::default()))
        }),
        "/api/projects" => only(&method, &["GET"], || {
            if let Some(c) = query_param(query, "class")
                && parse_class(&c).is_none()
            {
                return error(400, format!("class must be work or personal, not {c:?}"));
            }
            ok(&ProjectsResponse {
                projects: Vec::new(),
            })
        }),
        "/api/sessions" => only(&method, &["GET"], || match sessions(snapshot, query) {
            Ok(r) => ok(&r),
            Err(e) => e,
        }),
        "/api/search" => only(&method, &["GET"], || {
            ok(&SearchResponse {
                projects: Vec::new(),
                sessions: Vec::new(),
            })
        }),
        "/api/facets" => only(&method, &["GET"], || {
            ok(&Facets {
                accounts: Vec::new(),
                providers: Vec::new(),
                projects: Vec::new(),
                tags: Vec::new(),
            })
        }),
        "/api/meta" => only(&method, &["POST"], || {
            let req: MetaRequest = match parse(body) {
                Ok(r) => r,
                Err(e) => return e,
            };
            if req.reference.is_empty() {
                return error(400, "ref must not be empty");
            }
            let base = UserMeta::default();
            ok(&MetaResponse {
                ok: true,
                meta: UserMeta {
                    pinned: req.pinned.unwrap_or(base.pinned),
                    done: req.done.unwrap_or(base.done),
                    tags: req.tags.unwrap_or(base.tags),
                    note: req.note.unwrap_or(base.note),
                    updated: Some(now_ms()),
                },
            })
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
            ok(&OkResponse { ok: true })
        }),
        "/api/settings" => match method.as_str() {
            "GET" => ok(&Settings::default()),
            "PUT" => match parse::<Settings>(body) {
                Ok(s) => match s.validate() {
                    Ok(()) => ok(&s),
                    Err(m) => error(400, m),
                },
                Err(e) => e,
            },
            _ => not_allowed(&["GET", "PUT"]),
        },
        "/api/config/open" => only(&method, &["POST"], || ok(&OkResponse { ok: true })),
        _ => dynamic(&method, route, body),
    }
}

/// Routes with a key or id in the path. Keys and ids are single URL-encoded segments.
fn dynamic(method: &str, route: &str, body: Option<&Value>) -> ApiResponse {
    let segment = |s: &str| (!s.is_empty() && !s.contains('/')).then(|| percent_decode(s, false));
    if let Some(rest) = route.strip_prefix("/api/projects/") {
        if rest.strip_suffix("/summary").and_then(segment).is_some() {
            // Phase 7 runs the summary; the stub accepts the request.
            return only(method, &["POST"], || ok(&OkResponse { ok: true }));
        }
        if let Some(key) = segment(rest) {
            return only(method, &["GET"], || {
                error(404, format!("no such project: {key}"))
            });
        }
    }
    let open_id = route
        .strip_prefix("/api/sessions/")
        .and_then(|r| r.strip_suffix("/open"))
        .and_then(segment);
    if open_id.is_some() {
        // Opening lands with the app (Platform and the claude-open sidecar); the stub says so.
        return only(method, &["POST"], || {
            ok(&OpenResponse::Failed {
                ok: OkFalse,
                error: "not implemented yet".to_owned(),
                detail: None,
            })
        });
    }
    let archive_id = route
        .strip_prefix("/api/sessions/")
        .and_then(|r| r.strip_suffix("/archive"))
        .and_then(segment);
    if archive_id.is_some() {
        // Archiving lands in phase 4 (set_archived on the desktop record); the stub validates the
        // body and accepts it.
        return only(method, &["POST"], || match parse::<ArchiveRequest>(body) {
            Ok(_) => ok(&OkResponse { ok: true }),
            Err(e) => e,
        });
    }
    error(404, format!("no such route: {route}"))
}

/// GET /api/live: the snapshot's live rows in claude-dash's order: waiting first, longest-waiting
/// first, then busy, idle and unknown, most recent status change first (error last, as
/// claude-dash ranks statuses it doesn't list). Every row is stale when the snapshot's last live
/// read is older than `stale_after_s` (the engine stalled), as claude-dash marked a machine that
/// stopped reporting.
fn live(snapshot: &Snapshot, now: i64, settings: &Settings) -> LiveResponse {
    let stale = now.saturating_sub(snapshot.at) > i64::from(settings.stale_after_s) * 1000;
    let mut sessions: Vec<LiveRow> = snapshot
        .live
        .iter()
        .filter_map(|r| {
            Some(LiveRow {
                status: r.status?,
                stale,
                project_key: project_key(r.session.project.as_deref()),
                meta: None,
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
        let since = r.session.status_since.unwrap_or(0);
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
    }
}

/// GET /api/sessions, as claude-dash's `sessions` query over the snapshot's session rows:
///
/// - `account`, `project`, `kind`: equal (`-` matches null); `class`; `status` (a live status, or
///   `ended` for no live process); `outcome`; `archived` `0`/`1`; `from`/`to` bound `last`
///   (epoch ms); `tag` and `pinned=1` match nothing until sessions have meta (phase 6).
/// - `q`: every word must appear in the title, prompts, reply or summary, case-insensitively (the
///   store's full-text search replaces this in phase 6).
/// - `sort`: `last` (default `-last`), `created`, `turns`, `project`, `title` or `account`, `-` for
///   descending; nulls last either way; ties keep the snapshot's order (newest `last` first).
/// - `limit` (default 100, at most 1000) and `offset` page the result; `total` counts before
///   paging.
fn sessions(snapshot: &Snapshot, query: &str) -> Result<SessionsResponse, ApiResponse> {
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
    let meta_filter = param("tag").is_some() || param("pinned").as_deref() == Some("1");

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
        !meta_filter
            && eq(&account, Some(&s.account))
            && eq(&project, s.project.as_deref())
            && eq(&kind, Some(&wire_name(&s.kind)))
            && class.is_none_or(|c| s.class == c)
            && status.as_deref().is_none_or(|want| {
                r.status
                    .map_or_else(|| "ended".to_owned(), |st| wire_name(&st))
                    == want
            })
            && outcome
                .as_deref()
                .is_none_or(|want| wire_name(&s.outcome) == want)
            && archived.as_deref().is_none_or(|a| s.archived == (a == "1"))
            && from.is_none_or(|f| s.last.is_some_and(|l| l >= f))
            && to.is_none_or(|t| s.last.is_some_and(|l| l <= t))
            && (words.is_empty() || found())
    };
    let mut rows: Vec<&Row> = snapshot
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
            _ => s.last,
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
            meta: None,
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
    };
    ApiResponse {
        status,
        body: serde_json::to_value(body).unwrap_or(Value::Null),
    }
}

fn parse<T: DeserializeOwned>(body: Option<&Value>) -> Result<T, ApiResponse> {
    let body = body.ok_or_else(|| error(400, "missing JSON body"))?;
    serde_json::from_value(body.clone()).map_err(|e| error(400, format!("bad body: {e}")))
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
    use crate::engine::Row;
    use crate::model::tests::sample_session;
    use crate::model::{Outcome, Session, SessionKind};

    /// A request against the empty snapshot.
    fn call(method: &str, path: &str, body: Option<&Value>) -> ApiResponse {
        api(&Snapshot::empty(), method, path, body)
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
            ],
            sessions: Arc::new(vec![]),
        };
        let r = live(&snap, 10_000 + 90_000, &Settings::default());
        assert_eq!(
            ids(&r.sessions, |r| &r.session.id),
            [
                "wait-old", "wait-new", "busy", "idle-new", "idle-old", "unknown", "err"
            ]
        );
        assert!(r.sessions.iter().all(|r| !r.stale));
        assert_eq!(r.sessions[0].project_key.as_deref(), Some("switchyard"));
        assert!(live(&snap, 10_000 + 90_001, &Settings::default()).sessions[0].stale);
        // Through the router.
        let body = api(&snap, "GET", "/api/live", None).body;
        assert_eq!(body["sessions"].as_array().unwrap().len(), 7);
        assert_eq!(body["sessions"][0]["status"], "waiting");
        assert_eq!(body["sessions"][0]["machine"], "host");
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
        let r: SessionsResponse = typed(api(snap, "GET", &format!("/api/sessions?{query}"), None));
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
        assert_eq!(list(&snap, "outcome=error"), ["c"]);
        assert_eq!(list(&snap, "archived=1"), ["b"]);
        assert_eq!(list(&snap, "archived=0").len(), 3);
        assert_eq!(list(&snap, "from=40"), ["a", "b"]);
        assert_eq!(list(&snap, "to=40"), ["b", "d"]);
        assert_eq!(list(&snap, "q=PARSER"), ["a", "d"]);
        assert_eq!(list(&snap, "q=parser+refactor"), ["d"]);
        assert!(list(&snap, "pinned=1").is_empty());
        assert!(list(&snap, "tag=x").is_empty());
        let r: SessionsResponse = typed(api(&snap, "GET", "/api/sessions?limit=2&offset=1", None));
        assert_eq!(r.total, 4);
        assert_eq!(ids(&r.sessions, |r| &r.session.id), ["b", "d"]);
        assert_eq!(r.sessions[0].status, None);
        let a: SessionsResponse = typed(api(&snap, "GET", "/api/sessions?status=busy", None));
        assert_eq!(a.sessions[0].status, Some(LiveStatus::Busy));
        for bad in ["limit=x", "offset=1.5", "from=yesterday", "class=other"] {
            let r = api(&snap, "GET", &format!("/api/sessions?{bad}"), None);
            assert_eq!(r.status, 400, "{bad}");
        }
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
                .replace("{id}", "abc%20def");
            let body = match path.as_str() {
                "/api/meta" => Some(json!({ "kind": "session", "ref": "x" })),
                p if p.ends_with("/archive") => Some(json!({ "archived": true })),
                "/api/override" => Some(json!({ "key": "k", "class": null })),
                "/api/settings" => Some(serde_json::to_value(Settings::default()).unwrap()),
                _ => None,
            };
            let r = call(method, &path, body.as_ref());
            assert!(
                matches!(r.status, 200 | 404),
                "{method} {path}: {} {}",
                r.status,
                r.body
            );
            if r.status == 404 {
                assert_eq!(
                    (*method, path.as_str()),
                    ("GET", "/api/projects/some%2Fkey")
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
    fn action_stubs() {
        let r = call("POST", "/api/sessions/abc/open", None);
        assert_eq!(
            r.body,
            json!({ "ok": false, "error": "not implemented yet" })
        );
        assert!(matches!(
            typed::<OpenResponse>(r),
            OpenResponse::Failed { .. }
        ));
        let opened: OpenResponse =
            serde_json::from_value(json!({ "ok": true, "instance": null })).unwrap();
        assert!(matches!(
            opened,
            OpenResponse::Opened { instance: None, .. }
        ));
        assert_eq!(call("GET", "/api/sessions/abc/open", None).status, 405);
        let s: OkResponse = typed(call("POST", "/api/projects/switchyard/summary", None));
        assert!(s.ok);
        let c: OkResponse = typed(call("POST", "/api/config/open", None));
        assert!(c.ok);
        let archive =
            |body: Option<Value>| call("POST", "/api/sessions/abc/archive", body.as_ref());
        let a: OkResponse = typed(archive(Some(json!({ "archived": false }))));
        assert!(a.ok);
        assert_eq!(archive(None).status, 400);
        assert_eq!(archive(Some(json!({}))).status, 400);
        assert_eq!(
            archive(Some(json!({ "archived": true, "x": 1 }))).status,
            400
        );
        assert_eq!(call("GET", "/api/sessions/abc/archive", None).status, 405);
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
        let mut high = full;
        high["hide_idle_after_s"] = 604_801.into();
        assert_eq!(call("PUT", "/api/settings", Some(&high)).status, 400);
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
