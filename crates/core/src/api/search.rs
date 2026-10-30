//! GET /api/search and GET /api/facets, answered from the store's search index
//! (`store::search`), which the app keeps in step with the engine's snapshot; a hit's class and
//! tooling mark follow the shared project-classes file when there is one. Without a store
//! (the CLI, or a DB that couldn't be opened) both answer empty lists.

use super::{ApiResponse, Ctx, Facets, SearchResponse, error, ok, query_param};
use crate::providers::registry;

/// Sessions a search returns by default, and at most.
const LIMIT: usize = 50;
const LIMIT_MAX: usize = 200;

/// GET /api/search?q=<words>[&limit=<n>]: sessions whose title, prompts, project, branch or
/// summary hold every word (the last as a prefix), best first, with a snippet; and projects whose
/// name does. FTS5 syntax in `q` is searched as text. An empty `q` finds nothing.
pub(super) fn search(ctx: &Ctx, query: &str) -> ApiResponse {
    let q = query_param(query, "q").unwrap_or_default();
    let limit = match query_param(query, "limit").filter(|v| !v.is_empty()) {
        None => LIMIT,
        Some(v) => match v.parse::<usize>() {
            Ok(n) => n.min(LIMIT_MAX),
            Err(_) => return error(400, format!("limit must be a count, not {v:?}")),
        },
    };
    let Some(store) = ctx.store else {
        return ok(&SearchResponse {
            projects: Vec::new(),
            sessions: Vec::new(),
        });
    };
    match store.search(&q, limit, &registry::enabled_ids(&ctx.config())) {
        Ok(mut r) => {
            // The index keeps the class the engine gave; the shared file's rules, as the host has
            // them now, set the class and the tooling mark.
            if let Some(shared) = ctx.host.project_classes().and_then(|h| h.rules()) {
                let of = |key: &str| (shared.class_of(key), shared.is_tooling(key));
                for p in &mut r.projects {
                    (p.class, p.tooling) = of(&p.key);
                }
                for s in &mut r.sessions {
                    if let Some(key) = &s.project_key {
                        (s.class, s.tooling) = of(key);
                    }
                }
            }
            ok(&r)
        }
        // The error never repeats the query: it is session-like text.
        Err(e) => {
            store.log_once(&format!("[store] search failed: {}", e.kind()));
            error(500, "the search failed")
        }
    }
}

/// GET /api/facets: the filter values, from the same index (and the tags from the user meta); a
/// project's class follows the shared project-classes file as the hits' does.
pub(super) fn facets(ctx: &Ctx) -> ApiResponse {
    let Some(store) = ctx.store else {
        return ok(&Facets {
            accounts: Vec::new(),
            providers: Vec::new(),
            projects: Vec::new(),
            tags: Vec::new(),
        });
    };
    match store.facets(&registry::enabled_ids(&ctx.config())) {
        Ok(mut f) => {
            // As the hits: the shared file's rules, as the app has them now, over the index's.
            if let Some(shared) = ctx.host.project_classes().and_then(|h| h.rules()) {
                for (class, project) in &mut f.projects {
                    if let Some(key) = super::project_key(Some(project)) {
                        *class = shared.class_of(&key);
                    }
                }
            }
            ok(&f)
        }
        Err(e) => {
            store.log_once(&format!("[store] facets failed: {}", e.kind()));
            error(500, "could not read the facets")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use serde_json::{Value, json};

    use super::super::api;
    use super::*;
    use crate::engine::{Row, Snapshot};
    use crate::model::tests::sample_session;
    use crate::model::{Class, MetaKind, ProviderId, Session};
    use crate::store::{SearchSync, Store};

    fn row(id: &str, f: impl FnOnce(&mut Session)) -> Arc<Row> {
        let mut s = Session {
            id: id.into(),
            ..sample_session()
        };
        f(&mut s);
        Arc::new(Row {
            session: s,
            status: None,
            owner: None,
            record: None,
            resume: None,
            prose: None,
        })
    }

    /// Invented sessions over two projects, three accounts and two providers.
    fn golden_snapshot() -> Snapshot {
        let rows = vec![
            row("s-lantern", |s| {
                s.project = Some("lighthouse".into());
                s.class = Class::Work;
                s.account = "work".into();
                s.branch = Some("feat/beam-timer".into());
                s.title = Some("Tune the lantern rotation".into());
                s.first_prompt = Some("The lantern turns too fast at night.\nSlow it down.".into());
                s.last_prompt = Some("Now add a test for the rotation speed".into());
                s.last = Some(1_700_000_300_000);
            }),
            row("s-fog", |s| {
                s.project = Some("lighthouse".into());
                s.class = Class::Work;
                s.account = "work".into();
                s.branch = Some("main".into());
                s.title = Some("Fog horn schedule".into());
                s.first_prompt = Some("Sound the horn every [30] seconds in fog".into());
                s.summary = Some("Horn timer moved to a config value.".into());
                s.last = Some(1_700_000_200_000);
            }),
            row("s-garden", |s| {
                s.provider = crate::providers::opencode::ID;
                s.project = Some("garden-planner".into());
                s.class = Class::Personal;
                s.account = "opencode".into();
                s.branch = None;
                s.title = Some("Plan the tomato beds".into());
                s.first_prompt = Some("Which beds get the most sun for tomatoes?".into());
                s.last = Some(1_700_000_100_000);
            }),
            row("s-loose", |s| {
                s.project = None;
                s.account = "cli".into();
                s.branch = None;
                s.title = None;
                s.first_prompt = Some("what does a lantern fish eat".into());
                s.last = None;
            }),
        ];
        Snapshot {
            at: 1,
            live: vec![],
            sessions: Arc::new(rows),
        }
    }

    fn golden_store(snap: &Snapshot) -> Store {
        let store = Store::open_in_memory().unwrap();
        store
            .sync_search(&snap.sessions, &full(), &mut SearchSync::default())
            .unwrap();
        for (kind, r, tags) in [
            (MetaKind::Session, "s-fog", vec!["sound", "timers"]),
            (MetaKind::Project, "lighthouse", vec!["timers", "coast"]),
        ] {
            store
                .update_meta(kind, r, 1, |m| {
                    m.tags = tags.into_iter().map(String::from).collect();
                })
                .unwrap();
        }
        store
    }

    /// Every provider read in full.
    fn full() -> BTreeSet<ProviderId> {
        crate::providers::FIRST_PARTY.into_iter().collect()
    }

    fn get(snap: &Snapshot, store: Option<&Store>, path: &str) -> (u16, Value) {
        let r = api(&Ctx::new(snap).with_store(store), "GET", path, None);
        (r.status, r.body)
    }

    /// A host whose shared project-classes handle is `0`.
    struct ClassesHost(crate::engine::SharedClasses);

    impl super::super::Host for ClassesHost {
        fn project_classes(&self) -> Option<crate::engine::SharedClasses> {
            Some(self.0.clone())
        }
    }

    #[test]
    fn the_shared_file_sets_the_hits_class_and_tooling_mark() {
        let snap = golden_snapshot();
        let store = golden_store(&snap);
        let dir = std::env::temp_dir().join(format!("switchyard-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-classes.json");
        std::fs::write(&file, r#"{"work": [], "tooling": ["lighthouse"]}"#).unwrap();
        let host = ClassesHost(crate::engine::SharedClasses::open(file.clone(), None));
        let ctx = Ctx::new(&snap).with_store(Some(&store)).with_host(&host);
        let body = api(&ctx, "GET", "/api/search?q=lantern", None).body;
        let marks: Vec<_> = body["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| (s["id"].clone(), s["class"].clone(), s["tooling"].clone()))
            .collect();
        assert_eq!(
            marks,
            [
                (json!("s-lantern"), json!("work"), json!(true)),
                (json!("s-loose"), json!("personal"), json!(false)),
            ]
        );
        let body = api(&ctx, "GET", "/api/search?q=light", None).body;
        assert_eq!(body["projects"][0]["tooling"], json!(true));
        // The facets agree with the hits: the file's class, not the index's.
        std::fs::write(&file, r#"{"work": []}"#).unwrap();
        host.0
            .set_rules(Some(crate::model::ProjectClasses::default()));
        let hits = api(&ctx, "GET", "/api/search?q=light", None).body;
        assert_eq!(hits["projects"][0]["class"], json!("personal"));
        let facets = api(&ctx, "GET", "/api/facets", None).body;
        let lighthouse = facets["projects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p[1] == "lighthouse")
            .cloned();
        assert_eq!(lighthouse, Some(json!(["personal", "lighthouse"])));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn search_golden() {
        let snap = golden_snapshot();
        let store = golden_store(&snap);
        let search = |q: &str| get(&snap, Some(&store), &format!("/api/search?q={q}"));
        assert_eq!(
            search("lantern"),
            (
                200,
                json!({
                    "projects": [],
                    "sessions": [
                        {
                            "id": "s-lantern", "provider": "claude_code", "class": "work", "tooling": false,
                            "project": "lighthouse", "project_key": "lighthouse",
                            "title": "Tune the lantern rotation", "last": 1_700_000_300_000_i64,
                            "snippet": "Tune the \u{2}lantern\u{3} rotation"
                        },
                        {
                            "id": "s-loose", "provider": "claude_code", "class": "personal", "tooling": false,
                            "project": null, "project_key": null, "title": null, "last": null,
                            "snippet": "what does a \u{2}lantern\u{3} fish eat"
                        }
                    ]
                })
            )
        );
        // Prefix of the last word, two words, a project name, a branch; brackets in the text
        // stay text.
        assert_eq!(
            search("horn+sec"),
            (
                200,
                json!({
                    "projects": [],
                    "sessions": [{
                        "id": "s-fog", "provider": "claude_code", "class": "work", "tooling": false,
                        "project": "lighthouse", "project_key": "lighthouse",
                        "title": "Fog horn schedule", "last": 1_700_000_200_000_i64,
                        "snippet": "Sound the \u{2}horn\u{3} every [30] \u{2}seconds\u{3} in fog"
                    }]
                })
            )
        );
        let (status, body) = search("light");
        assert_eq!(status, 200);
        assert_eq!(
            body["projects"],
            json!([{
                "key": "lighthouse", "class": "work", "tooling": false, "project": "lighthouse", "sessions": 2,
                "last": 1_700_000_300_000_i64
            }])
        );
        let ids = |b: &Value| -> Vec<String> {
            b["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| s["id"].as_str().unwrap().to_owned())
                .collect()
        };
        // Both by their project (bm25 favours the shorter session).
        assert_eq!(ids(&body), ["s-fog", "s-lantern"]);
        assert_eq!(
            search("garden-planner").1["projects"][0]["key"],
            "garden-planner"
        );
        assert_eq!(ids(&search("beam-timer").1), ["s-lantern"]);
        assert_eq!(ids(&search("config+value").1), ["s-fog"], "summary");
        assert_eq!(ids(&search("TOMATO").1), ["s-garden"], "any case");
        // Title outranks a prompt; limit.
        assert_eq!(
            ids(&get(&snap, Some(&store), "/api/search?q=lantern&limit=1").1),
            ["s-lantern"]
        );
        // Nothing to search: empty, never an error.
        for q in ["", "+++", "%22", "zzz", "a%22b%22c", "NEAR(x", "*", "-"] {
            assert_eq!(
                search(q),
                (200, json!({ "projects": [], "sessions": [] })),
                "{q}"
            );
        }
        assert_eq!(
            get(&snap, Some(&store), "/api/search?q=x&limit=lots").0,
            400
        );
        // No store: empty.
        assert_eq!(
            get(&snap, None, "/api/search?q=lantern"),
            (200, json!({ "projects": [], "sessions": [] }))
        );
    }

    #[test]
    fn facets_golden() {
        let snap = golden_snapshot();
        let store = golden_store(&snap);
        assert_eq!(
            get(&snap, Some(&store), "/api/facets"),
            (
                200,
                json!({
                    "accounts": ["cli", "opencode", "work"],
                    "providers": ["claude_code", "opencode"],
                    "projects": [["personal", "garden-planner"], ["work", "lighthouse"]],
                    "tags": ["coast", "sound", "timers"]
                })
            )
        );
        // A removed session leaves the facets.
        let rest = Snapshot {
            sessions: Arc::new(
                snap.sessions
                    .iter()
                    .filter(|r| r.session.id != "s-garden")
                    .cloned()
                    .collect(),
            ),
            ..snap.clone()
        };
        store
            .sync_search(&rest.sessions, &full(), &mut SearchSync::default())
            .unwrap();
        let (_, body) = get(&rest, Some(&store), "/api/facets");
        assert_eq!(body["providers"], json!(["claude_code"]));
        assert_eq!(body["projects"], json!([["work", "lighthouse"]]));
        assert_eq!(
            get(&snap, None, "/api/facets"),
            (
                200,
                json!({ "accounts": [], "providers": [], "projects": [], "tags": [] })
            )
        );
    }

    /// A tiny deterministic generator for the invented corpus.
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> usize {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as usize
        }

        fn words(&mut self, vocab: &[String], n: usize) -> String {
            (0..n)
                .map(|_| vocab[self.next() % vocab.len()].as_str())
                .collect::<Vec<_>>()
                .join(" ")
        }
    }

    /// 1,000 invented sessions, prompts at the reader's clip (280 chars).
    fn corpus(n: usize) -> Vec<Arc<Row>> {
        // 8,000 words, about the distinct-word count of real prompts at this size.
        let syllables = [
            "ka", "lo", "mir", "tan", "sel", "vor", "pe", "dun", "rai", "fo", "gle", "zu", "bri",
            "sa", "nek", "ul", "ho", "tri", "wen", "ca",
        ];
        let mut vocab = Vec::new();
        for a in syllables {
            for b in syllables {
                for c in syllables {
                    vocab.push(format!("{a}{b}{c}"));
                }
            }
        }
        let mut g = Lcg(7);
        (0..n)
            .map(|i| {
                let title = g.words(&vocab, 6);
                let first: String = g.words(&vocab, 60).chars().take(280).collect();
                let last: String = g.words(&vocab, 60).chars().take(280).collect();
                let summary = g.words(&vocab, 25);
                let project = format!("repo-{}", i % 40);
                row(&format!("s{i:04}"), |s| {
                    s.title = Some(title);
                    s.first_prompt = Some(first);
                    s.last_prompt = Some(last);
                    s.summary = Some(summary);
                    s.project = Some(project);
                    s.account = ["cli", "work", "personal"][i % 3].into();
                    s.last = Some(1_700_000_000_000 + i as i64);
                })
            })
            .collect()
    }

    /// This thread's CPU time: the query runs on it (in-memory SQLite, no other thread), so this is
    /// its cost without the time the thread spent waiting for a core.
    #[cfg(unix)]
    fn thread_cpu() -> Duration {
        let mut ts = libc::timespec {
            tv_sec: 0,
            tv_nsec: 0,
        };
        // SAFETY: `ts` is a valid timespec for clock_gettime to write.
        let rc = unsafe { libc::clock_gettime(libc::CLOCK_THREAD_CPUTIME_ID, &mut ts) };
        assert_eq!(rc, 0, "clock_gettime(CLOCK_THREAD_CPUTIME_ID)");
        Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32)
    }

    /// Elsewhere, wall time (best of three still absorbs one descheduling).
    #[cfg(not(unix))]
    fn thread_cpu() -> Duration {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed()
    }

    /// Spec: a search answers within 50 ms on 1,000 sessions. The bound holds in release
    /// (`cargo test --release -p switchyard-core search_is_fast`); a debug build (SQLite and the
    /// api unoptimised) gets 100 ms. Timed in this thread's CPU time, not wall time, so a busy
    /// machine (parallel builds, SY-38) can't fail it while a slow query still does.
    #[test]
    fn search_is_fast_on_1000_sessions() {
        let rows = corpus(1000);
        let store = Store::open_in_memory().unwrap();
        let t = Instant::now();
        let r = store
            .sync_search(&rows, &full(), &mut SearchSync::default())
            .unwrap();
        let built = t.elapsed();
        assert_eq!(r.added, 1000);
        let snap = Snapshot {
            at: 1,
            live: vec![],
            sessions: Arc::new(rows),
        };
        // Debug builds compile SQLite unoptimised too; measured worst there is about 20 ms.
        let bound = if cfg!(debug_assertions) {
            Duration::from_millis(100)
        } else {
            Duration::from_millis(50)
        };
        // Each query's best of three runs, so one descheduling doesn't fail it.
        let timed = |path: &str| {
            let mut best = Duration::MAX;
            let mut answer = (0, Value::Null);
            for _ in 0..3 {
                let t = thread_cpu();
                answer = get(&snap, Some(&store), path);
                best = best.min(thread_cpu().saturating_sub(t));
            }
            (best, answer)
        };
        // Multi-word queries: two words of s0000's title (all words must match), and one of them
        // with a prefix that matches nearly every session.
        let title = snap.sessions[0].session.title.clone().unwrap();
        let words: Vec<&str> = title.split(' ').collect();
        let (w0, w1) = (words[0], words[1]);
        let both = format!("{w0} {w1}");
        let w0_ka = format!("{w0} ka");
        let mut worst = Duration::ZERO;
        let mut hits = Vec::new();
        let mut ranked = Vec::new();
        for q in [
            both.as_str(),
            w0_ka.as_str(),
            "kalomir",
            "ka",
            "k",
            "mirtan selvor",
            "repo-7",
            "zuzuzu+fofo+gle",
            "nothing-here",
            "%22",
            "s",
            "t",
        ] {
            let (took, (status, body)) = timed(&format!("/api/search?q={q}"));
            assert_eq!(status, 200, "{q}");
            let ids: Vec<String> = body["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|h| h["id"].as_str().unwrap().to_owned())
                .collect();
            hits.push(ids.len());
            ranked.push(ids);
            worst = worst.max(took);
        }
        let (facets, (status, _)) = timed("/api/facets");
        assert_eq!(status, 200);
        eprintln!(
            "search on 1000 sessions: build {built:?}, worst query {worst:?}, facets {facets:?}, hits {hits:?}"
        );
        // Ranked: s0000 (both words in its title) first; for "w0 ka*", the sessions with w0 in
        // their title (weighted most) before those with it in their prompts or summary only.
        assert_eq!(ranked[0].first().map(String::as_str), Some("s0000"));
        let in_title = |id: &str| {
            snap.sessions.iter().any(|r| {
                r.session.id == id
                    && r.session
                        .title
                        .as_deref()
                        .unwrap()
                        .split(' ')
                        .any(|w| w == w0)
            })
        };
        let order: Vec<bool> = ranked[1].iter().map(|id| in_title(id)).collect();
        assert!(order.len() >= 5 && order[0], "{order:?}");
        assert!(order.contains(&false), "{order:?}");
        assert!(order.windows(2).all(|p| p[0] || !p[1]), "{order:?}");
        assert!(hits[2] > 0 && hits[3] == LIMIT, "{hits:?}");
        assert!(worst < bound, "worst query {worst:?} (bound {bound:?})");
        assert!(facets < bound, "facets {facets:?} (bound {bound:?})");
    }
}
