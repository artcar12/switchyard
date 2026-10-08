//! The session search index (spec §2 Dashboard ⌘K search, §3 Store): one row per session of the
//! engine's snapshot in `search_session` (the facets' metadata and the searchable text), and an
//! FTS5 index over its text in `search_fts` (external content, kept in step by triggers; tokenizer
//! `unicode61 tokenchars '-_'`). It holds session text (titles, prompts) in Switchyard's own DB by
//! design; nothing here logs it.
//!
//! - **Searched**: title, first and last prompt, project, branch and summary (`Session::summary`,
//!   the desktop record's post-turn summary; phase 7's project summaries are planned in).
//! - **Kept in step** (`sync_search`): the app hands it each snapshot whose rows changed, on a
//!   thread of its own, never the engine's. Rows are diffed by identity, (provider, id): a row
//!   whose `Arc` is the one seen last time is skipped unhashed, the others are hashed (FNV-1a,
//!   stable across builds) over their text and their metadata separately, and only what changed
//!   is written: a row whose text changed is written whole (and indexed again), one whose
//!   metadata only changed (`last` moves on every turn) gets a plain update the FTS index never
//!   sees. Rows gone from the snapshot are
//!   deleted only when the snapshot holds the full index (`complete`; after the prime it holds
//!   only what the live sessions needed). Writes go in transactions of `CHUNK` rows, so a big
//!   first build never holds the store's lock (and the api) for long.
//! - **Rebuilt**: the search tables are derived data. When one is missing, or `search_state`'s
//!   `version` isn't `SEARCH_VERSION` (never built, or built by another build), the first sync
//!   drops them, creates them from `SEARCH_DDL` and fills them from the snapshot. A change to
//!   what is indexed bumps `SEARCH_VERSION` and edits `SEARCH_DDL`; migration 2 stays as it is.
//! - **Queries** (`search`): the user's words are quoted, so FTS5 syntax and special characters
//!   in them are plain text; every word must match (the last one as a prefix, for search as you
//!   type). Ranked by bm25 (title and project weigh most), then most recent. Snippets mark the
//!   matches with `SNIPPET_OPEN` and `SNIPPET_CLOSE` (control characters, which session text
//!   doesn't hold, so brackets in it stay text).

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::Value;

use super::{Store, StoreError, tags_of};
use crate::api::{Facets, ProjectHit, SearchResponse, SessionHit};
use crate::engine::Row;
use crate::model::{Class, Provider, Session};

/// The search tables' version: what `SEARCH_DDL` builds and how rows are hashed (`hashes`).
pub const SEARCH_VERSION: i64 = 1;

/// The search tables as this build makes them (see the module docs).
const SEARCH_DDL: &str = "CREATE TABLE search_session (
         n            INTEGER PRIMARY KEY,
         provider     TEXT NOT NULL,
         id           TEXT NOT NULL,
         meta_hash    INTEGER NOT NULL,
         text_hash    INTEGER NOT NULL,
         account      TEXT NOT NULL,
         class        TEXT NOT NULL,
         last         INTEGER,
         title        TEXT,
         first_prompt TEXT,
         last_prompt  TEXT,
         project      TEXT,
         branch       TEXT,
         summary      TEXT,
         UNIQUE (provider, id)
     );
     CREATE INDEX search_session_project ON search_session (project);
     CREATE VIRTUAL TABLE search_fts USING fts5 (
         title, first_prompt, last_prompt, project, branch, summary,
         content = 'search_session', content_rowid = 'n',
         tokenize = \"unicode61 tokenchars '-_'\"
     );
     CREATE TRIGGER search_session_ai AFTER INSERT ON search_session BEGIN
         INSERT INTO search_fts (rowid, title, first_prompt, last_prompt, project, branch, summary)
         VALUES (new.n, new.title, new.first_prompt, new.last_prompt, new.project, new.branch,
                 new.summary);
     END;
     CREATE TRIGGER search_session_ad AFTER DELETE ON search_session BEGIN
         INSERT INTO search_fts (search_fts, rowid, title, first_prompt, last_prompt, project,
                                 branch, summary)
         VALUES ('delete', old.n, old.title, old.first_prompt, old.last_prompt, old.project,
                 old.branch, old.summary);
     END;
     CREATE TRIGGER search_session_au
         AFTER UPDATE OF title, first_prompt, last_prompt, project, branch, summary
         ON search_session BEGIN
         INSERT INTO search_fts (search_fts, rowid, title, first_prompt, last_prompt, project,
                                 branch, summary)
         VALUES ('delete', old.n, old.title, old.first_prompt, old.last_prompt, old.project,
                 old.branch, old.summary);
         INSERT INTO search_fts (rowid, title, first_prompt, last_prompt, project, branch, summary)
         VALUES (new.n, new.title, new.first_prompt, new.last_prompt, new.project, new.branch,
                 new.summary);
     END;";

/// Everything `SEARCH_DDL` creates; a sync rebuilds when one is missing.
const SEARCH_OBJECTS: &[&str] = &[
    "search_session",
    "search_session_project",
    "search_fts",
    "search_session_ai",
    "search_session_ad",
    "search_session_au",
];

/// Rows written per transaction.
const CHUNK: usize = 256;

/// Where a snippet's match starts and ends.
pub const SNIPPET_OPEN: char = '\u{2}';
pub const SNIPPET_CLOSE: char = '\u{3}';

/// Tokens of context in a snippet.
const SNIPPET_TOKENS: i64 = 14;

/// The most project hits a search returns.
const PROJECT_HITS: usize = 8;

/// What a sync knows of the index between calls (one per syncing thread). `Default` knows
/// nothing: the next sync reads the stored rows' hashes first, and rebuilds if it must.
#[derive(Default)]
pub struct SearchSync {
    known: Option<HashMap<Provider, HashMap<String, Known>>>,
    pass: u64,
}

struct Known {
    hash: Hashes,
    /// The row last seen with this hash (none when read from the DB).
    row: Option<Arc<Row>>,
    /// The sync that last saw it in a snapshot.
    pass: u64,
}

/// What a sync did (counts only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SyncReport {
    /// The search tables were missing or older and were built again.
    pub rebuilt: bool,
    pub added: usize,
    pub changed: usize,
    pub removed: usize,
}

impl SyncReport {
    /// Whether any row was written or deleted.
    pub fn wrote(&self) -> bool {
        self.added + self.changed + self.removed > 0
    }
}

/// A session's hashes: its searched text, and the rest the index keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hashes {
    meta: i64,
    text: i64,
}

enum Write {
    /// A new row, or one whose text changed.
    Upsert(Arc<Row>, Hashes),
    /// A row whose metadata only changed.
    Meta(Arc<Row>, Hashes),
    Delete(Provider, String),
}

impl Store {
    /// Bring the search index in step with `sessions` (a snapshot's `sessions`); `complete`: they
    /// are the full index, so rows missing from them are deleted. See the module docs. On an
    /// error `state` is reset, so the next sync starts again from what is stored.
    pub fn sync_search(
        &self,
        sessions: &[Arc<Row>],
        complete: bool,
        state: &mut SearchSync,
    ) -> Result<SyncReport, StoreError> {
        let r = self.sync_inner(sessions, complete, state);
        if r.is_err() {
            *state = SearchSync::default();
        }
        r
    }

    fn sync_inner(
        &self,
        sessions: &[Arc<Row>],
        complete: bool,
        state: &mut SearchSync,
    ) -> Result<SyncReport, StoreError> {
        let mut report = SyncReport::default();
        if state.known.is_none() {
            let mut conn = self.conn();
            if !search_ready(&conn)? {
                rebuild_tables(&mut conn)?;
                report.rebuilt = true;
            }
            state.known = Some(stored_hashes(&conn)?);
        }
        state.pass += 1;
        let pass = state.pass;
        let known = state.known.get_or_insert_with(HashMap::new);
        let mut writes = Vec::new();
        for row in sessions {
            let s = &row.session;
            let by_id = known.entry(s.provider).or_default();
            if let Some(k) = by_id.get_mut(s.id.as_str()) {
                k.pass = pass;
                if k.row.as_ref().is_some_and(|r| Arc::ptr_eq(r, row)) {
                    continue;
                }
                let hash = hashes(s);
                k.row = Some(Arc::clone(row));
                if k.hash == hash {
                    continue;
                }
                let text_changed = k.hash.text != hash.text;
                k.hash = hash;
                report.changed += 1;
                writes.push(if text_changed {
                    Write::Upsert(Arc::clone(row), hash)
                } else {
                    Write::Meta(Arc::clone(row), hash)
                });
            } else {
                let hash = hashes(s);
                by_id.insert(
                    s.id.clone(),
                    Known {
                        hash,
                        row: Some(Arc::clone(row)),
                        pass,
                    },
                );
                report.added += 1;
                writes.push(Write::Upsert(Arc::clone(row), hash));
            }
        }
        if complete {
            for (provider, by_id) in known.iter_mut() {
                by_id.retain(|id, k| {
                    let seen = k.pass == pass;
                    if !seen {
                        writes.push(Write::Delete(*provider, id.clone()));
                    }
                    seen
                });
            }
            report.removed = writes
                .iter()
                .filter(|w| matches!(w, Write::Delete(..)))
                .count();
        }
        for chunk in writes.chunks(CHUNK) {
            let mut conn = self.conn();
            let tx = conn.transaction()?;
            for w in chunk {
                match w {
                    Write::Upsert(row, hash) => upsert(&tx, &row.session, *hash)?,
                    Write::Meta(row, hash) => {
                        let s = &row.session;
                        tx.prepare_cached(
                            "UPDATE search_session SET meta_hash = ?3, account = ?4, class = ?5,
                                 last = ?6
                             WHERE provider = ?1 AND id = ?2",
                        )?
                        .execute(params![
                            s.provider.as_str(),
                            s.id,
                            hash.meta,
                            s.account,
                            class_name(s.class),
                            s.last
                        ])?;
                    }
                    Write::Delete(provider, id) => {
                        tx.execute(
                            "DELETE FROM search_session WHERE provider = ?1 AND id = ?2",
                            params![provider.as_str(), id],
                        )?;
                    }
                }
            }
            tx.commit()?;
        }
        Ok(report)
    }

    /// The sessions and projects matching `q` (see the module docs): at most `limit` sessions,
    /// best first. Words with nothing searchable in them (punctuation only) are ignored; a query
    /// with none matches nothing.
    pub fn search(&self, q: &str, limit: usize) -> Result<SearchResponse, StoreError> {
        let mut found = SearchResponse {
            projects: Vec::new(),
            sessions: Vec::new(),
        };
        let words = query_words(q);
        if words.is_empty() {
            return Ok(found);
        }
        let all = words.join(" ");
        let in_project = words
            .iter()
            .map(|w| format!("project : {w}"))
            .collect::<Vec<_>>()
            .join(" AND ");
        let conn = self.conn();
        let mut st = conn.prepare_cached(
            "SELECT s.provider, s.id, s.class, s.project, s.title, s.last,
                    snippet(search_fts, -1, char(2), char(3), '…', ?3)
             FROM search_fts JOIN search_session s ON s.n = search_fts.rowid
             WHERE search_fts MATCH ?1
             ORDER BY bm25(search_fts, 5.0, 1.0, 1.0, 4.0, 2.0, 2.0), s.last DESC
             LIMIT ?2",
        )?;
        let rows = st.query_map(
            params![
                all,
                i64::try_from(limit).unwrap_or(i64::MAX),
                SNIPPET_TOKENS
            ],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<i64>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            },
        )?;
        for row in rows {
            let (provider, id, class, project, title, last, snippet) = row?;
            let (Some(provider), Some(class)) = (parse_name(&provider), parse_name(&class)) else {
                continue;
            };
            found.sessions.push(SessionHit {
                id,
                provider,
                class,
                project_key: crate::api::project_key(project.as_deref()),
                project,
                title,
                last,
                snippet: one_line(&snippet.unwrap_or_default()),
            });
        }
        // Projects whose name matches; class and last from their newest session.
        let mut st = conn.prepare_cached(
            "SELECT project, class, MAX(last), COUNT(*) FROM search_session
             WHERE project IS NOT NULL AND project <> ''
               AND n IN (SELECT rowid FROM search_fts WHERE search_fts MATCH ?1)
             GROUP BY project
             ORDER BY MAX(last) IS NULL, MAX(last) DESC, project
             LIMIT ?2",
        )?;
        let rows = st.query_map(params![in_project, PROJECT_HITS as i64], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, i64>(3)?,
            ))
        })?;
        for row in rows {
            let (project, class, last, sessions) = row?;
            let Some(class) = parse_name(&class) else {
                continue;
            };
            found.projects.push(ProjectHit {
                key: project.clone(),
                class,
                project: Some(project),
                sessions: u32::try_from(sessions).unwrap_or(u32::MAX),
                last,
            });
        }
        Ok(found)
    }

    /// The filter values (GET /api/facets): the indexed sessions' accounts, providers and
    /// projects (each with its newest session's class), and every tag in the user meta.
    pub fn facets(&self) -> Result<Facets, StoreError> {
        let conn = self.conn();
        let accounts = strings(
            &conn,
            "SELECT DISTINCT account FROM search_session WHERE account <> ''
             ORDER BY account COLLATE NOCASE, account",
        )?;
        let present: BTreeSet<Provider> =
            strings(&conn, "SELECT DISTINCT provider FROM search_session")?
                .iter()
                .filter_map(|p| parse_name(p))
                .collect();
        let providers = Provider::ALL
            .into_iter()
            .filter(|p| present.contains(p))
            .collect();
        let mut st = conn.prepare_cached(
            "SELECT project, class, MAX(last) FROM search_session
             WHERE project IS NOT NULL AND project <> ''
             GROUP BY project ORDER BY project COLLATE NOCASE, project",
        )?;
        let projects = st
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter_map(|(project, class)| Some((parse_name::<Class>(&class)?, project)))
            .collect();
        let tags: BTreeSet<String> = strings(&conn, "SELECT tags FROM user_meta")?
            .iter()
            .flat_map(|t| tags_of(t))
            .filter(|t| !t.is_empty())
            .collect();
        Ok(Facets {
            accounts,
            providers,
            projects,
            tags: tags.into_iter().collect(),
        })
    }
}

/// Whether every search table is there at this build's version.
fn search_ready(conn: &Connection) -> rusqlite::Result<bool> {
    let mut st = conn.prepare("SELECT COUNT(*) FROM sqlite_master WHERE name = ?1")?;
    if st.query_row(["search_state"], |r| r.get::<_, i64>(0))? == 0 {
        return Ok(false);
    }
    let version: Option<i64> = conn
        .query_row(
            "SELECT value FROM search_state WHERE key = 'version'",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if version != Some(SEARCH_VERSION) {
        return Ok(false);
    }
    for name in SEARCH_OBJECTS {
        if st.query_row([name], |r| r.get::<_, i64>(0))? == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Drop whatever search tables there are and create them empty from `SEARCH_DDL` (and the state
/// table, as migration 2 made it, if that is gone too).
fn rebuild_tables(conn: &mut Connection) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS search_state (
             key   TEXT PRIMARY KEY,
             value INTEGER NOT NULL
         ) WITHOUT ROWID;
         DROP TRIGGER IF EXISTS search_session_ai;
         DROP TRIGGER IF EXISTS search_session_ad;
         DROP TRIGGER IF EXISTS search_session_au;
         DROP TABLE IF EXISTS search_fts;
         DROP TABLE IF EXISTS search_session;",
    )?;
    tx.execute_batch(SEARCH_DDL)?;
    tx.execute(
        "INSERT INTO search_state (key, value) VALUES ('version', ?1)
         ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        [SEARCH_VERSION],
    )?;
    tx.commit()
}

/// The stored rows' hashes, by provider and id. Rows of a provider this build doesn't know are
/// left out, so a complete sync deletes them.
fn stored_hashes(conn: &Connection) -> rusqlite::Result<HashMap<Provider, HashMap<String, Known>>> {
    let mut known: HashMap<Provider, HashMap<String, Known>> = HashMap::new();
    let mut st = conn.prepare("SELECT provider, id, meta_hash, text_hash FROM search_session")?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            Hashes {
                meta: r.get(2)?,
                text: r.get(3)?,
            },
        ))
    })?;
    let mut unknown = Vec::new();
    for row in rows {
        let (provider, id, hash) = row?;
        match parse_name::<Provider>(&provider) {
            Some(p) => {
                known.entry(p).or_default().insert(
                    id,
                    Known {
                        hash,
                        row: None,
                        pass: 0,
                    },
                );
            }
            None => unknown.push(provider),
        }
    }
    drop(st);
    for provider in unknown {
        conn.execute("DELETE FROM search_session WHERE provider = ?1", [provider])?;
    }
    Ok(known)
}

fn upsert(tx: &Transaction<'_>, s: &Session, hash: Hashes) -> rusqlite::Result<()> {
    let mut st = tx.prepare_cached(
        "INSERT INTO search_session (provider, id, meta_hash, text_hash, account, class, last,
             title, first_prompt, last_prompt, project, branch, summary)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
         ON CONFLICT (provider, id) DO UPDATE SET meta_hash = excluded.meta_hash,
             text_hash = excluded.text_hash, account = excluded.account, class = excluded.class, last = excluded.last,
             title = excluded.title, first_prompt = excluded.first_prompt,
             last_prompt = excluded.last_prompt, project = excluded.project,
             branch = excluded.branch, summary = excluded.summary",
    )?;
    st.execute(params![
        s.provider.as_str(),
        s.id,
        hash.meta,
        hash.text,
        s.account,
        class_name(s.class),
        s.last,
        s.title,
        s.first_prompt,
        s.last_prompt,
        s.project,
        s.branch,
        s.summary,
    ])?;
    Ok(())
}

/// A session's hashes (see the module docs): 64-bit FNV-1a, which is fixed, so hashes stored by
/// one build compare with another's. Each field is length-prefixed, `None` apart from `""`.
fn hashes(s: &Session) -> Hashes {
    fn feed(h: &mut u64, field: Option<&str>) {
        let mut byte = |b: u8| {
            *h ^= u64::from(b);
            *h = h.wrapping_mul(0x0000_0100_0000_01b3);
        };
        match field {
            None => byte(0),
            Some(text) => {
                byte(1);
                for b in (text.len() as u64).to_le_bytes() {
                    byte(b);
                }
                for &b in text.as_bytes() {
                    byte(b);
                }
            }
        }
    }
    const BASIS: u64 = 0xcbf2_9ce4_8422_2325;
    let (mut meta, mut text) = (BASIS, BASIS);
    let last = s.last.map(|l| l.to_string());
    for f in [
        Some(s.account.as_str()),
        Some(class_name(s.class)),
        last.as_deref(),
    ] {
        feed(&mut meta, f);
    }
    for f in [
        &s.title,
        &s.first_prompt,
        &s.last_prompt,
        &s.project,
        &s.branch,
        &s.summary,
    ] {
        feed(&mut text, f.as_deref());
    }
    Hashes {
        meta: meta as i64,
        text: text as i64,
    }
}

fn class_name(c: Class) -> &'static str {
    match c {
        Class::Work => "work",
        Class::Personal => "personal",
    }
}

/// A unit enum from its serialised name.
fn parse_name<T: serde::de::DeserializeOwned>(name: &str) -> Option<T> {
    serde_json::from_value(Value::String(name.to_owned())).ok()
}

fn strings(conn: &Connection, sql: &str) -> rusqlite::Result<Vec<String>> {
    let mut st = conn.prepare_cached(sql)?;
    st.query_map([], |r| r.get(0))?.collect()
}

/// The query's words as FTS5 strings (see the module docs): each word quoted (a `"` in it
/// doubled), the last one a prefix. Control characters split words (FTS5 reads a NUL as the end
/// of the query, which would leave a quote open), and words without a letter or digit are
/// dropped: they hold no token, and an empty phrase would match nothing.
fn query_words(q: &str) -> Vec<String> {
    let q: String = q
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = q
        .split_whitespace()
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .collect();
    let n = words.len();
    words
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let quoted = format!("\"{}\"", w.replace('"', "\"\""));
            if i + 1 == n { quoted + "*" } else { quoted }
        })
        .collect()
}

/// A snippet on one line (prompts hold newlines).
fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::sample_session;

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
        })
    }

    fn titled(id: &str, title: &str) -> Arc<Row> {
        row(id, |s| s.title = Some(title.into()))
    }

    fn hit_ids(store: &Store, q: &str) -> Vec<String> {
        store
            .search(q, 50)
            .unwrap()
            .sessions
            .into_iter()
            .map(|h| h.id)
            .collect()
    }

    fn stored(store: &Store) -> i64 {
        store
            .conn()
            .query_row("SELECT COUNT(*) FROM search_session", [], |r| r.get(0))
            .unwrap()
    }

    #[test]
    fn the_index_follows_new_changed_and_removed_rows() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        let a = titled("a", "Tune the lantern");
        let b = titled("b", "Paint the harbour");
        let r = store
            .sync_search(&[a.clone(), b.clone()], true, &mut sync)
            .unwrap();
        assert_eq!(
            r,
            SyncReport {
                rebuilt: true,
                added: 2,
                changed: 0,
                removed: 0
            }
        );
        assert_eq!(hit_ids(&store, "lantern"), ["a"]);
        // The same rows: nothing to do.
        let r = store
            .sync_search(&[a.clone(), b.clone()], true, &mut sync)
            .unwrap();
        assert!(!r.wrote() && !r.rebuilt);
        // An equal row in a new Arc (a live row laid over again): hashed, not written.
        let a2 = titled("a", "Tune the lantern");
        let r = store
            .sync_search(&[a2.clone(), b.clone()], true, &mut sync)
            .unwrap();
        assert!(!r.wrote());
        // Changed, and one removed.
        let a3 = titled("a", "Tune the bellows");
        let r = store
            .sync_search(std::slice::from_ref(&a3), true, &mut sync)
            .unwrap();
        assert_eq!((r.added, r.changed, r.removed), (0, 1, 1));
        assert!(hit_ids(&store, "lantern").is_empty());
        assert_eq!(hit_ids(&store, "bellows"), ["a"]);
        assert!(hit_ids(&store, "harbour").is_empty());
        assert_eq!(stored(&store), 1);
        fts_in_step(&store);
        // Metadata only (a turn moved `last`): a plain update, the FTS index untouched.
        let a4 = row("a", |s| {
            s.title = Some("Tune the bellows".into());
            s.last = Some(1_700_000_900_000);
            s.class = Class::Work;
        });
        let r = store.sync_search(&[a4], true, &mut sync).unwrap();
        assert_eq!((r.added, r.changed, r.removed), (0, 1, 0));
        let hit = &store.search("bellows", 50).unwrap().sessions[0];
        assert_eq!(
            (hit.last, hit.class),
            (Some(1_700_000_900_000), Class::Work)
        );
        fts_in_step(&store);
    }

    /// FTS5's own check that the index matches its content table.
    fn fts_in_step(store: &Store) {
        store
            .conn()
            .execute_batch("INSERT INTO search_fts (search_fts) VALUES ('integrity-check')")
            .unwrap();
    }

    #[test]
    fn hashes_are_fixed_across_builds() {
        // Stored hashes are compared by later builds: this value must never change without
        // a SEARCH_VERSION bump.
        let h = hashes(&sample_session());
        assert_eq!(
            (h.meta, h.text),
            (-3_882_992_736_377_215_827, 8_887_508_181_609_314_518),
            "update the expected values only with a SEARCH_VERSION bump"
        );
        let mut s = sample_session();
        s.title = Some(String::new());
        assert_ne!(hashes(&s).text, h.text, "None and \"\" differ");
    }

    #[test]
    fn an_incomplete_snapshot_adds_and_changes_but_never_removes() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        let (a, b) = (titled("a", "lantern"), titled("b", "harbour"));
        store.sync_search(&[a, b.clone()], true, &mut sync).unwrap();
        let c = titled("c", "compass");
        let r = store
            .sync_search(std::slice::from_ref(&c), false, &mut sync)
            .unwrap();
        assert_eq!((r.added, r.removed), (1, 0));
        assert_eq!(stored(&store), 3);
        // The next complete one removes what it doesn't hold.
        let r = store.sync_search(&[b, c], true, &mut sync).unwrap();
        assert_eq!((r.added, r.changed, r.removed), (0, 0, 1));
        assert!(hit_ids(&store, "lantern").is_empty());
    }

    #[test]
    fn the_same_id_under_two_providers_is_two_rows() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        let a = titled("x", "lantern");
        let b = row("x", |s| {
            s.provider = Provider::Agy;
            s.title = Some("harbour".into());
        });
        store.sync_search(&[a, b.clone()], true, &mut sync).unwrap();
        assert_eq!(stored(&store), 2);
        store.sync_search(&[b], true, &mut sync).unwrap();
        assert_eq!(hit_ids(&store, "harbour"), ["x"]);
        assert!(hit_ids(&store, "lantern").is_empty());
    }

    #[test]
    fn a_restart_diffs_against_what_is_stored() {
        let dir =
            std::env::temp_dir().join(format!("switchyard-search-{}-restart", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(super::super::DB_FILE);
        let (a, b) = (titled("a", "lantern"), titled("b", "harbour"));
        {
            let store = Store::open(&path).unwrap();
            store
                .sync_search(&[a.clone(), b.clone()], true, &mut SearchSync::default())
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let mut sync = SearchSync::default();
        // Equal rows are found by hash: nothing written. A partial first snapshot (the prime)
        // removes nothing.
        let r = store
            .sync_search(std::slice::from_ref(&a), false, &mut sync)
            .unwrap();
        assert_eq!(r, SyncReport::default());
        assert_eq!(hit_ids(&store, "harbour"), ["b"]);
        let r = store.sync_search(&[a], true, &mut sync).unwrap();
        assert_eq!((r.rebuilt, r.removed), (false, 1));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_older_tables_are_rebuilt_from_the_snapshot() {
        let store = Store::open_in_memory().unwrap();
        let rows = [titled("a", "lantern"), titled("b", "harbour")];
        store
            .sync_search(&rows, true, &mut SearchSync::default())
            .unwrap();
        for break_it in [
            "DROP TABLE search_fts",
            "DROP TRIGGER search_session_au",
            "UPDATE search_state SET value = 0 WHERE key = 'version'",
            "DELETE FROM search_state",
            "DROP TABLE search_state",
        ] {
            store.conn().execute_batch(break_it).unwrap();
            let r = store
                .sync_search(&rows, true, &mut SearchSync::default())
                .unwrap();
            assert!(r.rebuilt, "{break_it}");
            assert_eq!(r.added, 2, "{break_it}");
            assert_eq!(hit_ids(&store, "harbour"), ["b"], "{break_it}");
            assert!(search_ready(&store.conn()).unwrap());
        }
    }

    #[test]
    fn a_failed_sync_starts_again_from_what_is_stored() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        store
            .sync_search(&[titled("a", "lantern")], true, &mut sync)
            .unwrap();
        store
            .conn()
            .execute_batch(
                "CREATE TRIGGER no_writes BEFORE INSERT ON search_session
                 BEGIN SELECT RAISE(ABORT, 'read only'); END;",
            )
            .unwrap();
        let b = titled("b", "harbour");
        assert!(
            store
                .sync_search(&[titled("a", "lantern"), b.clone()], true, &mut sync)
                .is_err()
        );
        store
            .conn()
            .execute_batch("DROP TRIGGER no_writes")
            .unwrap();
        let r = store
            .sync_search(&[titled("a", "lantern"), b], true, &mut sync)
            .unwrap();
        assert_eq!((r.added, r.changed), (1, 0));
        assert_eq!(hit_ids(&store, "harbour"), ["b"]);
    }

    #[test]
    fn migration_2_holds_the_search_tables_of_version_1() {
        let squash = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        if SEARCH_VERSION == 1 {
            assert!(squash(super::super::MIGRATIONS[1]).starts_with(&squash(SEARCH_DDL)));
        }
        // A new DB comes with the tables but not built: the first sync builds them.
        let store = Store::open_in_memory().unwrap();
        assert!(!search_ready(&store.conn()).unwrap());
    }

    #[test]
    fn query_words_are_quoted_and_the_last_is_a_prefix() {
        assert_eq!(query_words("fix  parser"), ["\"fix\"", "\"parser\"*"]);
        assert_eq!(query_words("a\"b OR"), ["\"a\"\"b\"", "\"OR\"*"]);
        assert!(query_words("  -- ** ( ) \" : ").is_empty());
        assert_eq!(query_words("switch-yard"), ["\"switch-yard\"*"]);
        assert_eq!(query_words("a\u{0}b\tc"), ["\"a\"", "\"b\"", "\"c\"*"]);
    }

    #[test]
    fn fts_syntax_and_special_characters_are_text() {
        let store = Store::open_in_memory().unwrap();
        let rows = [
            titled("a", "switch-yard parser_v2 NEAR the AND gate"),
            titled("b", "café ünïcode test"),
            titled("c", "quote \"this\" (and) that*"),
        ];
        store
            .sync_search(&rows, true, &mut SearchSync::default())
            .unwrap();
        for q in [
            "\"",
            "\"\"",
            "*",
            "(",
            ")",
            "AND",
            "OR",
            "NOT",
            "NEAR(",
            "a:b",
            "title:x",
            "-x",
            "^x",
            "{title}: x",
            "x\"y",
            "'",
            "\\",
            "%",
            "_",
            "\u{0}",
            "a\u{0}b",
            "x a\u{0}",
            "\u{0}\"",
            "✓",
            "\" OR \"",
        ] {
            assert!(store.search(q, 50).is_ok(), "{q:?}");
        }
        assert_eq!(hit_ids(&store, "switch-yard"), ["a"]);
        assert_eq!(hit_ids(&store, "parser_v"), ["a"], "prefix");
        assert_eq!(hit_ids(&store, "NEAR"), ["a"]);
        assert_eq!(hit_ids(&store, "and gate"), ["a"]);
        assert_eq!(hit_ids(&store, "CAFÉ"), ["b"]);
        assert_eq!(hit_ids(&store, "\"this\""), ["c"]);
        assert_eq!(hit_ids(&store, "that*"), ["c"]);
        // Shorter title, better bm25.
        assert_eq!(hit_ids(&store, "(and)"), ["c", "a"]);
    }
}
