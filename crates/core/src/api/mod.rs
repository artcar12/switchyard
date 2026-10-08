//! The REST-shaped api behind the UI's transport seam (spec §3): `api(method, path, body)`. The
//! Tauri `api` command forwards to it over IPC; a v2 HTTP server could forward to it too.
//!
//! Phase 1 answers every route the UI calls with an empty snapshot: empty, well-typed bodies.
//! Writes are validated and echoed but not stored. Phase 2 wires in the engine and the store.

mod types;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

pub use types::*;

use crate::model::{Class, Settings, UserMeta};

/// Every route the api answers, as (method, path). `{key}` is a URL-encoded project key.
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/live"),
    ("GET", "/api/projects"),
    ("GET", "/api/projects/{key}"),
    ("GET", "/api/sessions"),
    ("GET", "/api/search"),
    ("GET", "/api/facets"),
    ("POST", "/api/meta"),
    ("POST", "/api/override"),
    ("GET", "/api/settings"),
    ("PUT", "/api/settings"),
];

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
                Ok(s) => ok(&s),
                Err(e) => e,
            },
            _ => not_allowed(&["GET", "PUT"]),
        },
        _ => match route.strip_prefix("/api/projects/") {
            Some(key) if !key.is_empty() => only(&method, &["GET"], || {
                error(
                    404,
                    format!("no such project: {}", percent_decode(key, false)),
                )
            }),
            _ => error(404, format!("no such route: {route}")),
        },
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
            let path = path.replace("{key}", "some%2Fkey");
            let body = match path.as_str() {
                "/api/meta" => Some(json!({ "kind": "session", "ref": "x" })),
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
                assert!(path.starts_with("/api/projects/"), "{path}");
            }
        }
    }

    #[test]
    fn unknown_project_is_404_with_decoded_key() {
        let r = get("/api/projects/personal%3Aswitch%20yard");
        assert_eq!(r.status, 404);
        let e: ApiErrorBody = serde_json::from_value(r.body).unwrap();
        assert_eq!(e.error, "no such project: personal:switch yard");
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
        let body = json!({ "kind": "project", "ref": "personal:x", "pinned": true, "tags": ["a"] });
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
