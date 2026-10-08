//! The REST-shaped api behind the UI's transport seam (spec §3): `api(method, path, body)`. The
//! Tauri `api` command forwards to it over IPC; a v2 HTTP server could forward to it too.
//!
//! Phase 1 answers every route the UI calls with an empty snapshot: empty, well-typed bodies.
//! Writes are validated and echoed but not stored; actions (open, summary, open config) are stubs.
//! Phase 2 wires in the engine and the store.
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

use crate::model::{Class, Settings, UserMeta};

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

/// Answer one request. `path` may carry a query string; `body` is the parsed JSON body, if any.
pub fn api(method: &str, path: &str, body: Option<&Value>) -> ApiResponse {
    let method = method.to_ascii_uppercase();
    let (route, query) = path.split_once('?').unwrap_or((path, ""));
    let route = if route.len() > 1 {
        route.trim_end_matches('/')
    } else {
        route
    };

    match route {
        "/api/live" => only(&method, &["GET"], || {
            ok(&LiveResponse {
                now: now_ms(),
                sessions: Vec::new(),
                open_items: Vec::new(),
                pinned: Vec::new(),
            })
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
        "/api/sessions" => only(&method, &["GET"], || {
            ok(&SessionsResponse {
                total: 0,
                sessions: Vec::new(),
            })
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

    use super::*;

    fn get(path: &str) -> ApiResponse {
        api("GET", path, None)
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
            let r = api(method, &path, body.as_ref());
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
        assert_eq!(api("POST", "/api/projects//summary", None).status, 404);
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
        let r = api("POST", "/api/sessions/abc/open", None);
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
        assert_eq!(api("GET", "/api/sessions/abc/open", None).status, 405);
        let s: OkResponse = typed(api("POST", "/api/projects/switchyard/summary", None));
        assert!(s.ok);
        let c: OkResponse = typed(api("POST", "/api/config/open", None));
        assert!(c.ok);
        let archive = |body: Option<Value>| api("POST", "/api/sessions/abc/archive", body.as_ref());
        let a: OkResponse = typed(archive(Some(json!({ "archived": false }))));
        assert!(a.ok);
        assert_eq!(archive(None).status, 400);
        assert_eq!(archive(Some(json!({}))).status, 400);
        assert_eq!(
            archive(Some(json!({ "archived": true, "x": 1 }))).status,
            400
        );
        assert_eq!(api("GET", "/api/sessions/abc/archive", None).status, 405);
    }

    #[test]
    fn override_requires_class_and_takes_null_to_clear() {
        let missing = json!({ "key": "k" });
        assert_eq!(api("POST", "/api/override", Some(&missing)).status, 400);
        let clear = json!({ "key": "k", "class": null });
        assert_eq!(api("POST", "/api/override", Some(&clear)).status, 200);
        let extra = json!({ "key": "k", "class": "work", "id": "x" });
        assert_eq!(api("POST", "/api/override", Some(&extra)).status, 400);
    }

    #[test]
    fn settings_put_is_a_validated_full_replace() {
        let full = serde_json::to_value(Settings::default()).unwrap();
        assert_eq!(api("PUT", "/api/settings", Some(&full)).status, 200);
        let partial = json!({ "skin": "starship" });
        assert_eq!(api("PUT", "/api/settings", Some(&partial)).status, 400);
        let mut unknown = full.clone();
        unknown["refresh_s"] = 5.into();
        assert_eq!(api("PUT", "/api/settings", Some(&unknown)).status, 400);
        let mut low = full.clone();
        low["stale_after_s"] = 14.into();
        let r = api("PUT", "/api/settings", Some(&low));
        assert_eq!(r.status, 400);
        assert!(r.body["error"].as_str().unwrap().contains("stale_after_s"));
        let mut high = full;
        high["hide_idle_after_s"] = 604_801.into();
        assert_eq!(api("PUT", "/api/settings", Some(&high)).status, 400);
    }

    #[test]
    fn errors_for_bad_requests() {
        assert_eq!(get("/api/nope").status, 404);
        assert_eq!(get("/api/projects/").status, 200); // trailing slash = the list
        assert_eq!(api("POST", "/api/live", None).status, 405);
        assert_eq!(api("DELETE", "/api/settings", None).status, 405);
        assert_eq!(get("/api/projects?class=other").status, 400);
        assert_eq!(api("POST", "/api/meta", None).status, 400);
        let bad_kind = json!({ "kind": "x", "ref": "r" });
        assert_eq!(api("POST", "/api/meta", Some(&bad_kind)).status, 400);
        let empty_ref = json!({ "kind": "project", "ref": "" });
        assert_eq!(api("POST", "/api/meta", Some(&empty_ref)).status, 400);
        let empty_key = json!({ "key": "", "class": "work" });
        assert_eq!(api("POST", "/api/override", Some(&empty_key)).status, 400);
    }

    #[test]
    fn meta_echoes_the_fields_it_was_given() {
        let body = json!({ "kind": "project", "ref": "switchyard", "pinned": true, "tags": ["a"] });
        let r: MetaResponse = typed(api("post", "/api/meta", Some(&body)));
        assert!(r.ok && r.meta.pinned && !r.meta.done);
        assert_eq!(r.meta.tags, vec!["a".to_owned()]);
        assert!(r.meta.updated.is_some());
    }

    #[test]
    fn trailing_slash_and_method_case_are_tolerated() {
        assert_eq!(api("get", "/api/live/", None).status, 200);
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
