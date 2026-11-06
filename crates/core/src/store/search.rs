//! The session search index (spec §2 Dashboard ⌘K search, §3 Store): one row per session of the
//! engine's snapshot in `search_session` (the facets' metadata and the searchable text), and an
//! FTS5 index over its text in `search_fts` (external content, kept in step by triggers; tokenizer
//! `unicode61 tokenchars '-_'`). It holds session text (titles, prompts) in Switchyard's own DB by
//! design; nothing here logs it.
//!
//! - **Searched**: a session's title, first and last prompt, project, branch and summary
//!   (`Session::summary`, the desktop record's post-turn summary; phase 7's project summaries
//!   are planned in), and its user meta's tags and note. A project's own tags and note find the
//!   project (its hit), not each of its sessions. Account and provider are facets, not text.
//!   Control characters in the text become spaces, so the snippet marks are the only ones.
//! - **Kept in step with the snapshot** (`sync_search`): the app hands it each snapshot whose
//!   rows changed, on a thread of its own, never the engine's. Rows are diffed by identity,
//!   (provider, id): a row whose `Arc` is the one seen last time is skipped unhashed, the others
//!   are hashed (FNV-1a, fixed across builds) over their text and their facets (account, class)
//!   separately, and only what changed is written. A row whose text changed is written whole
//!   (and indexed again); one whose facets or last use only changed gets a plain update the FTS
//!   index never sees (last use moves on every turn of a busy session). The `last` column holds
//!   the session's last use (`Session::last_used`: its last message, else its `last`), so hits are
//!   dated and ordered like the rest of the UI, and opening a session writes nothing; rows stored by a build that kept `last` there are
//!   rewritten by the first sync, their stored value no longer matching. Rows gone from the
//!   snapshot are deleted per provider, only for the providers whose sessions the snapshot holds
//!   in full (`engine::FullIndex`: after the prime it holds only what the live sessions needed,
//!   and a provider whose scans fail keeps only what it had). Writes go in transactions of
//!   `CHUNK` rows, so a big first build never holds the store's lock (and the api) for long.
//! - **Kept in step with the user meta**: `Store::update_meta` updates the rows of the session
//!   or project it changes in its own transaction, and rows written by a sync read the meta
//!   then, in the same statement.
//! - **Rebuilt**: the search tables are derived data. When one is missing, or `search_state`'s
//!   `version` isn't `SEARCH_VERSION` (never built, or built by another build), the first sync
//!   drops them, creates them from `SEARCH_DDL` and fills them from the snapshot. A change to
//!   what is indexed bumps `SEARCH_VERSION` and edits `SEARCH_DDL`; migration 2 stays as it is.
//! - **Queries** (`search`): the user's words are quoted, so FTS5 syntax and special characters
//!   in them are plain text; every word must match (the last one as a prefix, for search as you
//!   type). Ranked by bm25 (title and project weigh most), then most recent. Snippets mark the
//!   matches with `SNIPPET_OPEN` and `SNIPPET_CLOSE`.

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde_json::Value;

use super::{Store, StoreError, tags_of};
use crate::api::{Facets, ProjectHit, SearchResponse, SessionHit};
use crate::engine::Row;
use crate::model::{Class, MetaKind, ProviderId, Session, UserMeta, parse_session_ref};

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
         tags         TEXT,
         note         TEXT,
         project_tags TEXT,
         project_note TEXT,
         UNIQUE (provider, id)
     );
     CREATE INDEX search_session_id ON search_session (id);
     CREATE INDEX search_session_project ON search_session (project);
     CREATE VIRTUAL TABLE search_fts USING fts5 (
         title, first_prompt, last_prompt, project, branch, summary, tags, note, project_tags,
         project_note,
         content = 'search_session', content_rowid = 'n',
         tokenize = \"unicode61 tokenchars '-_'\"
     );
     CREATE TRIGGER search_session_ai AFTER INSERT ON search_session BEGIN
         INSERT INTO search_fts (rowid, title, first_prompt, last_prompt, project, branch, summary,
                                 tags, note, project_tags, project_note)
         VALUES (new.n, new.title, new.first_prompt, new.last_prompt, new.project, new.branch,
                 new.summary, new.tags, new.note, new.project_tags, new.project_note);
     END;
     CREATE TRIGGER search_session_ad AFTER DELETE ON search_session BEGIN
         INSERT INTO search_fts (search_fts, rowid, title, first_prompt, last_prompt, project,
                                 branch, summary, tags, note, project_tags, project_note)
         VALUES ('delete', old.n, old.title, old.first_prompt, old.last_prompt, old.project,
                 old.branch, old.summary, old.tags, old.note, old.project_tags, old.project_note);
     END;
     CREATE TRIGGER search_session_au
         AFTER UPDATE OF title, first_prompt, last_prompt, project, branch, summary, tags, note,
                         project_tags, project_note
         ON search_session BEGIN
         INSERT INTO search_fts (search_fts, rowid, title, first_prompt, last_prompt, project,
                                 branch, summary, tags, note, project_tags, project_note)
         VALUES ('delete', old.n, old.title, old.first_prompt, old.last_prompt, old.project,
                 old.branch, old.summary, old.tags, old.note, old.project_tags, old.project_note);
         INSERT INTO search_fts (rowid, title, first_prompt, last_prompt, project, branch, summary,
                                 tags, note, project_tags, project_note)
         VALUES (new.n, new.title, new.first_prompt, new.last_prompt, new.project, new.branch,
                 new.summary, new.tags, new.note, new.project_tags, new.project_note);
     END;";

/// Everything `SEARCH_DDL` creates; a sync rebuilds when one is missing.
const SEARCH_OBJECTS: &[&str] = &[
    "search_session",
    "search_session_id",
    "search_session_project",
    "search_fts",
    "search_session_ai",
    "search_session_ad",
    "search_session_au",
];

/// The FTS columns a session is found by, and those its project is found by.
const SESSION_COLUMNS: &str = "{title first_prompt last_prompt project branch summary tags note}";
const PROJECT_COLUMNS: &str = "{project project_tags project_note}";

/// Rows written per transaction.
const CHUNK: usize = 256;

/// Where a snippet's match starts and ends.
pub const SNIPPET_OPEN: char = '\u{2}';
pub const SNIPPET_CLOSE: char = '\u{3}';

/// Tokens of context in a snippet.
const SNIPPET_TOKENS: i64 = 14;

/// The most project hits a search returns.
const PROJECT_HITS: usize = 8;

/// The user meta's text as a row holds it: tags (space-separated) and note, null when empty,
/// control characters as spaces. `?1` is the meta's kind, `?2` its ref.
const META_TAGS: &str = "(SELECT NULLIF(replace(replace(group_concat(j.value, ' '), char(2), ' '),
                                char(3), ' '), '')
     FROM user_meta m,
          json_each(CASE WHEN json_valid(m.tags) THEN m.tags ELSE '[]' END) j
     WHERE m.kind = ?1 AND m.ref = ?2)";
const META_NOTE: &str = "(SELECT NULLIF(replace(replace(note, char(2), ' '), char(3), ' '), '')
     FROM user_meta WHERE kind = ?1 AND ref = ?2)";

/// What a sync knows of the index between calls (one per syncing thread). `Default` knows
/// nothing: the next sync reads the stored rows' hashes first, and rebuilds if it must.
#[derive(Default)]
pub struct SearchSync {
    known: Option<HashMap<ProviderId, HashMap<String, Known>>>,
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
    /// Rows whose text or facets (account, class) changed.
    pub changed: usize,
    /// Rows whose last use alone changed.
    pub moved: usize,
    pub removed: usize,
}

impl SyncReport {
    /// Whether any row was written or deleted.
    pub fn wrote(&self) -> bool {
        self.added + self.changed + self.moved + self.removed > 0
    }

    /// Whether search results or facets may differ beyond the order of equal hits: rows came,
    /// went, or changed text or facets.
    pub fn results_changed(&self) -> bool {
        self.rebuilt || self.added + self.changed + self.removed > 0
    }
}

/// What the index keeps of a session, as hashes (its text; its facets) and its last use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hashes {
    meta: i64,
    text: i64,
    last: Option<i64>,
}

enum Write {
    /// A new row, or one whose text changed.
    Upsert(Arc<Row>, Hashes),
    /// A row whose facets or last use only changed.
    Meta(Arc<Row>, Hashes),
    Delete(ProviderId, String),
}

impl Store {
    /// Bring the search index in step with `sessions` (a snapshot's `sessions`). Rows missing
    /// from them are deleted for the providers in `full` only (the snapshot holds their sessions
    /// in full). See the module docs. On an error `state` is reset, so the next sync starts
    /// again from what is stored.
    pub fn sync_search(
        &self,
        sessions: &[Arc<Row>],
        full: &BTreeSet<ProviderId>,
        state: &mut SearchSync,
    ) -> Result<SyncReport, StoreError> {
        let r = self.sync_inner(sessions, full, state);
        if r.is_err() {
            *state = SearchSync::default();
        }
        r
    }

    fn sync_inner(
        &self,
        sessions: &[Arc<Row>],
        full: &BTreeSet<ProviderId>,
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
                let was = std::mem::replace(&mut k.hash, hash);
                if was.text != hash.text {
                    report.changed += 1;
                    writes.push(Write::Upsert(Arc::clone(row), hash));
                } else {
                    if was.meta != hash.meta {
                        report.changed += 1;
                    } else {
                        report.moved += 1;
                    }
                    writes.push(Write::Meta(Arc::clone(row), hash));
                }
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
        for (provider, by_id) in known.iter_mut() {
            if !full.contains(provider) {
                continue;
            }
            by_id.retain(|id, k| {
                // A row the reading plugin doesn't find but the Rust reader beside it still does
                // stays (P6 swap, SY-44.7.2): only rows neither side finds go.
                let seen = k.pass == pass || crate::plugins::paired::rust_has(*provider, id);
                if !seen {
                    report.removed += 1;
                    writes.push(Write::Delete(*provider, id.clone()));
                }
                seen
            });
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
                            hash.last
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
    /// with none matches nothing. Only sessions of the `shown` providers (the enabled ones) are
    /// found; the rest stay in the index, hidden, for when their provider is on again.
    pub fn search(
        &self,
        q: &str,
        limit: usize,
        shown: &[ProviderId],
    ) -> Result<SearchResponse, StoreError> {
        let mut found = SearchResponse {
            projects: Vec::new(),
            sessions: Vec::new(),
        };
        let words = query_words(q);
        if words.is_empty() {
            return Ok(found);
        }
        let in_columns = |columns: &str| {
            words
                .iter()
                .map(|w| format!("{columns} : {w}"))
                .collect::<Vec<_>>()
                .join(" AND ")
        };
        let shown = shown_json(shown);
        let conn = self.conn();
        let mut st = conn.prepare_cached(
            "SELECT s.provider, s.id, s.class, s.project, s.title, s.last,
                    snippet(search_fts, -1, char(2), char(3), '…', ?3)
             FROM search_fts JOIN search_session s ON s.n = search_fts.rowid
             WHERE search_fts MATCH ?1 AND s.provider IN (SELECT value FROM json_each(?4))
             ORDER BY bm25(search_fts, 5.0, 1.0, 1.0, 4.0, 2.0, 2.0, 3.0, 1.0, 1.0, 1.0),
                      s.last DESC
             LIMIT ?2",
        )?;
        let rows = st.query_map(
            params![
                in_columns(SESSION_COLUMNS),
                i64::try_from(limit).unwrap_or(i64::MAX),
                SNIPPET_TOKENS,
                shown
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
                tooling: false,
                project_key: crate::api::project_key(project.as_deref()),
                project,
                title,
                last,
                snippet: one_line(&snippet.unwrap_or_default()),
            });
        }
        // Projects whose name, tags or note match; class and last from their last used session.
        let mut st = conn.prepare_cached(
            "SELECT project, class, MAX(last), COUNT(*) FROM search_session
             WHERE project IS NOT NULL AND project <> ''
               AND provider IN (SELECT value FROM json_each(?3))
               AND n IN (SELECT rowid FROM search_fts WHERE search_fts MATCH ?1)
             GROUP BY project
             ORDER BY MAX(last) IS NULL, MAX(last) DESC, project
             LIMIT ?2",
        )?;
        let rows = st.query_map(
            params![in_columns(PROJECT_COLUMNS), PROJECT_HITS as i64, shown],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<i64>>(2)?,
                    r.get::<_, i64>(3)?,
                ))
            },
        )?;
        for row in rows {
            let (project, class, last, sessions) = row?;
            let Some(class) = parse_name(&class) else {
                continue;
            };
            found.projects.push(ProjectHit {
                key: project.clone(),
                class,
                tooling: false,
                project: Some(project),
                sessions: u32::try_from(sessions).unwrap_or(u32::MAX),
                last,
            });
        }
        Ok(found)
    }

    /// The filter values (GET /api/facets): the `shown` providers' indexed sessions' accounts,
    /// providers (in `shown` order) and projects (each with its last used session's class), and
    /// every tag in the user meta.
    pub fn facets(&self, shown: &[ProviderId]) -> Result<Facets, StoreError> {
        let json = shown_json(shown);
        let conn = self.conn();
        let column = |sql: &str| -> Result<Vec<String>, StoreError> {
            let mut st = conn.prepare_cached(sql)?;
            let rows = st.query_map([&json], |r| r.get::<_, String>(0))?;
            Ok(rows.collect::<Result<_, _>>()?)
        };
        let accounts = column(
            "SELECT DISTINCT account FROM search_session WHERE account <> ''
               AND provider IN (SELECT value FROM json_each(?1))
             ORDER BY account COLLATE NOCASE, account",
        )?;
        let present: BTreeSet<String> = column(
            "SELECT DISTINCT provider FROM search_session
             WHERE provider IN (SELECT value FROM json_each(?1))",
        )?
        .into_iter()
        .collect();
        let providers = shown
            .iter()
            .copied()
            .filter(|p| present.contains(p.as_str()))
            .collect();
        let mut st = conn.prepare_cached(
            "SELECT project, class, MAX(last) FROM search_session
             WHERE project IS NOT NULL AND project <> ''
               AND provider IN (SELECT value FROM json_each(?1))
             GROUP BY project ORDER BY project COLLATE NOCASE, project",
        )?;
        let projects = st
            .query_map([&json], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?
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

/// `ids` as a JSON array, for `IN (SELECT value FROM json_each(?))`.
fn shown_json(ids: &[ProviderId]) -> String {
    serde_json::to_string(&ids.iter().map(|p| p.as_str()).collect::<Vec<_>>()).unwrap_or_default()
}

/// The user meta of `kind` `reference` changed to `meta` (in `Store::update_meta`'s
/// transaction): the rows of that session (any provider), or of every session of that project,
/// take its text. Search tables that aren't there are left to the next rebuild, which reads the
/// meta anyway.
pub(super) fn meta_changed(tx: &Transaction<'_>, kind: MetaKind, reference: &str, meta: &UserMeta) {
    let tags = clean(&meta.tags.join(" "));
    let note = clean(&meta.note);
    let _ = match (kind, parse_session_ref(reference)) {
        (MetaKind::Session, Some((provider, id))) => tx.execute(
            "UPDATE search_session SET tags = ?3, note = ?4 WHERE provider = ?1 AND id = ?2",
            params![provider.as_str(), id, tags, note],
        ),
        // A bare ref (not placed yet): every provider's session of that id.
        (MetaKind::Session, None) => tx.execute(
            "UPDATE search_session SET tags = ?2, note = ?3 WHERE id = ?1",
            params![reference, tags, note],
        ),
        (MetaKind::Project, _) => tx.execute(
            "UPDATE search_session SET project_tags = ?2, project_note = ?3 WHERE project = ?1",
            params![reference, tags, note],
        ),
    };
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

/// The stored rows' hashes, by provider and id. Rows of a provider that is off or that no manifest
/// claims are kept (plugin design §9): a sync deletes rows only for the providers its snapshot
/// holds in full. A row whose provider isn't a valid id is skipped (and kept).
fn stored_hashes(
    conn: &Connection,
) -> rusqlite::Result<HashMap<ProviderId, HashMap<String, Known>>> {
    let mut known: HashMap<ProviderId, HashMap<String, Known>> = HashMap::new();
    let mut st =
        conn.prepare("SELECT provider, id, meta_hash, text_hash, last FROM search_session")?;
    let rows = st.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            Hashes {
                meta: r.get(2)?,
                text: r.get(3)?,
                last: r.get(4)?,
            },
        ))
    })?;
    for row in rows {
        let (provider, id, hash) = row?;
        if let Some(p) = ProviderId::new(&provider) {
            known.entry(p).or_default().insert(
                id,
                Known {
                    hash,
                    row: None,
                    pass: 0,
                },
            );
        }
    }
    Ok(known)
}

/// Write a session's row whole, with its session's and its project's meta as stored now.
fn upsert(tx: &Transaction<'_>, s: &Session, hash: Hashes) -> rusqlite::Result<()> {
    let meta = |kind: &str, of: &str| {
        let at = |sql: &str| sql.replace("?1", kind).replace("?2", of);
        (at(META_TAGS), at(META_NOTE))
    };
    // A session's meta is keyed `provider:id`.
    let (tags, note) = meta("'session'", "(?1 || ':' || ?2)");
    let (project_tags, project_note) = meta("'project'", "?11");
    let sql = format!(
        "INSERT INTO search_session (provider, id, meta_hash, text_hash, account, class, last,
             title, first_prompt, last_prompt, project, branch, summary, tags, note,
             project_tags, project_note)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13,
                 {tags}, {note}, {project_tags}, {project_note})
         ON CONFLICT (provider, id) DO UPDATE SET meta_hash = excluded.meta_hash,
             text_hash = excluded.text_hash, account = excluded.account,
             class = excluded.class, last = excluded.last, title = excluded.title,
             first_prompt = excluded.first_prompt, last_prompt = excluded.last_prompt,
             project = excluded.project, branch = excluded.branch, summary = excluded.summary,
             tags = excluded.tags, note = excluded.note, project_tags = excluded.project_tags,
             project_note = excluded.project_note"
    );
    // A bare ref the plugins migration couldn't place (its session wasn't indexed then) is this
    // session's from the first sync that sees it.
    tx.prepare_cached(
        "UPDATE OR IGNORE user_meta SET ref = ?1 || ':' || ?2 WHERE kind = 'session' AND ref = ?2",
    )?
    .execute(params![s.provider.as_str(), s.id])?;
    let text = |t: &Option<String>| t.as_deref().and_then(clean);
    tx.prepare_cached(&sql)?.execute(params![
        s.provider.as_str(),
        s.id,
        hash.meta,
        hash.text,
        s.account,
        class_name(s.class),
        hash.last,
        text(&s.title),
        text(&s.first_prompt),
        text(&s.last_prompt),
        text(&s.project),
        text(&s.branch),
        text(&s.summary),
    ])?;
    Ok(())
}

/// Text as the index keeps it: control characters as spaces (session text never marks a
/// snippet), null when empty.
fn clean(text: &str) -> Option<String> {
    let t: String = text
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    (!t.trim().is_empty()).then_some(t)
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
    for f in [Some(s.account.as_str()), Some(class_name(s.class))] {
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
        last: s.last_used(),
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
    use crate::providers::FIRST_PARTY;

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

    fn titled(id: &str, title: &str) -> Arc<Row> {
        row(id, |s| s.title = Some(title.into()))
    }

    /// Every provider read in full.
    fn all() -> BTreeSet<ProviderId> {
        crate::providers::FIRST_PARTY.into_iter().collect()
    }

    fn none() -> BTreeSet<ProviderId> {
        BTreeSet::new()
    }

    fn hit_ids(store: &Store, q: &str) -> Vec<String> {
        store
            .search(q, 50, &FIRST_PARTY)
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

    /// FTS5's own check that the index matches its content table.
    fn fts_in_step(store: &Store) {
        store
            .conn()
            .execute_batch("INSERT INTO search_fts (search_fts) VALUES ('integrity-check')")
            .unwrap();
    }

    /// The FTS index's stored data, whole: equal before and after means it wasn't written.
    fn fts_data(store: &Store) -> String {
        store
            .conn()
            .query_row(
                "SELECT group_concat(id || ':' || hex(block), ',')
                 FROM (SELECT id, block FROM search_fts_data ORDER BY id)",
                [],
                |r| r.get(0),
            )
            .unwrap()
    }

    #[test]
    fn the_index_follows_new_changed_and_removed_rows() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        let a = titled("a", "Tune the lantern");
        let b = titled("b", "Paint the harbour");
        let r = store
            .sync_search(&[a.clone(), b.clone()], &all(), &mut sync)
            .unwrap();
        assert_eq!(
            r,
            SyncReport {
                added: 2,
                ..SyncReport::default()
            }
        );
        assert_eq!(hit_ids(&store, "lantern"), ["a"]);
        // The same rows: nothing to do.
        let r = store
            .sync_search(&[a.clone(), b.clone()], &all(), &mut sync)
            .unwrap();
        assert!(!r.wrote() && !r.rebuilt);
        // An equal row in a new Arc (a live row laid over again): hashed, not written.
        let a2 = titled("a", "Tune the lantern");
        let r = store
            .sync_search(&[a2.clone(), b.clone()], &all(), &mut sync)
            .unwrap();
        assert!(!r.wrote());
        // Changed, and one removed.
        let a3 = titled("a", "Tune the bellows");
        let r = store
            .sync_search(std::slice::from_ref(&a3), &all(), &mut sync)
            .unwrap();
        assert_eq!((r.added, r.changed, r.removed), (0, 1, 1));
        assert!(r.results_changed());
        assert!(hit_ids(&store, "lantern").is_empty());
        assert_eq!(hit_ids(&store, "bellows"), ["a"]);
        assert!(hit_ids(&store, "harbour").is_empty());
        assert_eq!(stored(&store), 1);
        fts_in_step(&store);
        // Facets only (class): a plain update, the FTS index untouched.
        let before = fts_data(&store);
        let a4 = row("a", |s| {
            s.title = Some("Tune the bellows".into());
            s.class = Class::Work;
        });
        let r = store.sync_search(&[a4], &all(), &mut sync).unwrap();
        assert_eq!((r.added, r.changed, r.moved, r.removed), (0, 1, 0, 0));
        assert!(r.results_changed());
        assert_eq!(fts_data(&store), before, "the FTS index was written");
        // `last` only (a turn): moved, the FTS index untouched, the results the same rows.
        let a5 = row("a", |s| {
            s.title = Some("Tune the bellows".into());
            s.class = Class::Work;
            s.last = Some(1_700_000_900_000);
        });
        let r = store.sync_search(&[a5], &all(), &mut sync).unwrap();
        assert_eq!((r.added, r.changed, r.moved, r.removed), (0, 0, 1, 0));
        assert!(r.wrote() && !r.results_changed());
        assert_eq!(fts_data(&store), before, "the FTS index was written");
        let hit = &store.search("bellows", 50, &FIRST_PARTY).unwrap().sessions[0];
        assert_eq!(
            (hit.last, hit.class),
            (Some(1_700_000_900_000), Class::Work)
        );
        fts_in_step(&store);
        // Sanity: a text change does write it.
        store
            .sync_search(&[titled("a", "Tune the horn")], &all(), &mut sync)
            .unwrap();
        assert_ne!(fts_data(&store), before);
        fts_in_step(&store);
    }

    #[test]
    fn hits_are_dated_and_ordered_by_last_use() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        // Equal matches: "opened" was opened (its `last` moved) after "used" was last used.
        let opened = row("opened", |s| {
            s.title = Some("Tune the lantern".into());
            s.project = Some("harbour".into());
            s.last_message = Some(1_000);
            s.last = Some(9_000);
        });
        let used = row("used", |s| {
            s.title = Some("Tune the lantern".into());
            s.project = Some("harbour".into());
            s.last_message = Some(5_000);
            s.last = Some(5_000);
        });
        let fresh = row("fresh", |s| {
            s.title = Some("Tune the lantern".into());
            s.last_message = None;
            s.last = Some(3_000);
        });
        store
            .sync_search(&[opened, used.clone(), fresh], &all(), &mut sync)
            .unwrap();
        let found = store.search("lantern", 50, &FIRST_PARTY).unwrap();
        let hits: Vec<(&str, Option<i64>)> = found
            .sessions
            .iter()
            .map(|h| (h.id.as_str(), h.last))
            .collect();
        assert_eq!(
            hits,
            [
                ("used", Some(5_000)),
                ("fresh", Some(3_000)),
                ("opened", Some(1_000))
            ]
        );
        let found = store.search("harbour", 50, &FIRST_PARTY).unwrap();
        assert_eq!(found.projects[0].last, Some(5_000));
        // Opening a session again (`last` alone): nothing to write.
        let reopened = row("used", |s| {
            s.title = Some("Tune the lantern".into());
            s.project = Some("harbour".into());
            s.last_message = Some(5_000);
            s.last = Some(12_000);
        });
        let r = store.sync_search(&[reopened], &none(), &mut sync).unwrap();
        assert!(!r.wrote());
        // A row stored with its `last` (by an older build) is rewritten by the next sync.
        store
            .conn()
            .execute("UPDATE search_session SET last = 9 WHERE id = 'used'", [])
            .unwrap();
        let mut sync = SearchSync::default();
        let r = store.sync_search(&[used], &none(), &mut sync).unwrap();
        assert_eq!(r.moved, 1);
        assert_eq!(
            store.search("harbour", 50, &FIRST_PARTY).unwrap().projects[0].last,
            Some(5_000)
        );
    }

    #[test]
    fn hashes_are_fixed_across_builds() {
        // Stored hashes are compared by later builds: this value must never change without
        // a SEARCH_VERSION bump.
        let h = hashes(&sample_session());
        assert_eq!(
            (h.meta, h.text),
            (-778_977_362_081_737_106, 8_887_508_181_609_314_518),
            "update the expected values only with a SEARCH_VERSION bump"
        );
        let mut s = sample_session();
        s.title = Some(String::new());
        assert_ne!(hashes(&s).text, h.text, "None and \"\" differ");
        s.last = Some(1);
        assert_eq!(hashes(&s).meta, h.meta, "last is kept apart");
    }

    #[test]
    fn a_snapshot_not_full_adds_and_changes_but_never_removes() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        let (a, b) = (titled("a", "lantern"), titled("b", "harbour"));
        store
            .sync_search(&[a, b.clone()], &all(), &mut sync)
            .unwrap();
        // The prime: b changed, c new, a not read yet.
        let b2 = titled("b", "harbour wall");
        let c = titled("c", "compass");
        let r = store
            .sync_search(&[b2.clone(), c.clone()], &none(), &mut sync)
            .unwrap();
        assert_eq!((r.added, r.changed, r.removed), (1, 1, 0));
        assert_eq!(stored(&store), 3);
        assert_eq!(hit_ids(&store, "wall"), ["b"]);
        assert_eq!(hit_ids(&store, "lantern"), ["a"]);
        // Once the provider is read in full, what it doesn't hold goes.
        let r = store.sync_search(&[b2, c], &all(), &mut sync).unwrap();
        assert_eq!((r.added, r.changed, r.removed), (0, 0, 1));
        assert!(hit_ids(&store, "lantern").is_empty());
    }

    #[test]
    fn removals_wait_per_provider() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        let a = titled("a", "lantern");
        let b = titled("b", "harbour");
        let x = row("x", |s| {
            s.provider = crate::providers::agy::ID;
            s.title = Some("compass".into());
        });
        store
            .sync_search(&[a.clone(), b, x], &all(), &mut sync)
            .unwrap();
        // Agy's scans fail (not full, its session missing); Claude Code's b was deleted.
        let full = BTreeSet::from([crate::providers::claude_code::ID]);
        let r = store
            .sync_search(std::slice::from_ref(&a), &full, &mut sync)
            .unwrap();
        assert_eq!((r.added, r.changed, r.removed), (0, 0, 1));
        assert!(hit_ids(&store, "harbour").is_empty());
        assert_eq!(hit_ids(&store, "compass"), ["x"]);
        assert_eq!(stored(&store), 2);
    }

    #[test]
    fn the_same_id_under_two_providers_is_two_rows() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        let a = titled("x", "lantern");
        let b = row("x", |s| {
            s.provider = crate::providers::agy::ID;
            s.title = Some("harbour".into());
        });
        store
            .sync_search(&[a, b.clone()], &all(), &mut sync)
            .unwrap();
        assert_eq!(stored(&store), 2);
        store.sync_search(&[b], &all(), &mut sync).unwrap();
        assert_eq!(hit_ids(&store, "harbour"), ["x"]);
        assert!(hit_ids(&store, "lantern").is_empty());
    }

    fn temp_db(name: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("switchyard-search-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join(super::super::DB_FILE);
        (dir, path)
    }

    #[test]
    fn a_restart_diffs_against_what_is_stored() {
        let (dir, path) = temp_db("restart");
        let (a, b) = (titled("a", "lantern"), titled("b", "harbour"));
        {
            let store = Store::open(&path).unwrap();
            store
                .sync_search(&[a.clone(), b.clone()], &all(), &mut SearchSync::default())
                .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let mut sync = SearchSync::default();
        // Equal rows are found by hash: nothing written. A first snapshot not yet full (the
        // prime) removes nothing.
        let r = store
            .sync_search(std::slice::from_ref(&a), &none(), &mut sync)
            .unwrap();
        assert_eq!(r, SyncReport::default());
        assert_eq!(hit_ids(&store, "harbour"), ["b"]);
        let r = store.sync_search(&[a], &all(), &mut sync).unwrap();
        assert_eq!((r.rebuilt, r.removed), (false, 1));
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_or_older_tables_are_rebuilt_from_the_snapshot() {
        let store = Store::open_in_memory().unwrap();
        let rows = [titled("a", "lantern"), titled("b", "harbour")];
        store
            .sync_search(&rows, &all(), &mut SearchSync::default())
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
                .sync_search(&rows, &all(), &mut SearchSync::default())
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
            .sync_search(&[titled("a", "lantern")], &all(), &mut sync)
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
                .sync_search(&[titled("a", "lantern"), b.clone()], &all(), &mut sync)
                .is_err()
        );
        store
            .conn()
            .execute_batch("DROP TRIGGER no_writes")
            .unwrap();
        let r = store
            .sync_search(&[titled("a", "lantern"), b], &all(), &mut sync)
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
        // A new DB comes with them ready: the first sync only fills them.
        let store = Store::open_in_memory().unwrap();
        assert!(search_ready(&store.conn()).unwrap());
    }

    #[test]
    fn a_schema_1_db_is_upgraded_and_keeps_its_data() {
        let (dir, path) = temp_db("upgrade");
        std::fs::create_dir_all(&dir).unwrap();
        {
            // A DB as the build before search left it.
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(super::super::MIGRATIONS[0]).unwrap();
            conn.execute_batch(
                "CREATE TABLE schema_version (version INTEGER NOT NULL);
                 INSERT INTO schema_version (version) VALUES (1);
                 INSERT INTO user_meta (kind, ref, pinned, done, tags, note)
                 VALUES ('session', 'a', 1, 0, '[\"beacon\"]', 'mind the reef');",
            )
            .unwrap();
        }
        let store = Store::open(&path).unwrap();
        let version: i64 = store
            .conn()
            .query_row("SELECT version FROM schema_version", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, super::super::SCHEMA_VERSION);
        let meta = store.meta(MetaKind::Session, "a").unwrap().unwrap();
        assert!(meta.pinned);
        assert_eq!(meta.tags, ["beacon"]);
        let r = store
            .sync_search(
                &[titled("a", "lantern")],
                &all(),
                &mut SearchSync::default(),
            )
            .unwrap();
        assert_eq!((r.rebuilt, r.added), (false, 1));
        assert_eq!(hit_ids(&store, "lantern"), ["a"]);
        assert_eq!(
            hit_ids(&store, "reef"),
            ["a"],
            "the stored note is searched"
        );
        assert_eq!(store.facets(&FIRST_PARTY).unwrap().tags, ["beacon"]);
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tags_and_notes_are_searched_and_follow_the_meta() {
        let store = Store::open_in_memory().unwrap();
        let mut sync = SearchSync::default();
        store
            .update_meta(MetaKind::Session, "a", 1, |m| {
                m.tags = vec!["release-blocker".into()];
                m.note = "ask about the tide tables".into();
            })
            .unwrap();
        store
            .update_meta(MetaKind::Project, "switchyard", 1, |m| {
                m.note = "the signal box".into();
            })
            .unwrap();
        // Rows written after the meta read it.
        let rows = [titled("a", "lantern"), titled("b", "harbour")];
        store.sync_search(&rows, &all(), &mut sync).unwrap();
        assert_eq!(hit_ids(&store, "release-blocker"), ["a"]);
        assert_eq!(hit_ids(&store, "tide"), ["a"]);
        // A project's note finds the project, not each of its sessions.
        let found = store.search("signal", 50, &FIRST_PARTY).unwrap();
        assert!(found.sessions.is_empty());
        assert_eq!(found.projects.len(), 1);
        assert_eq!(found.projects[0].sessions, 2);
        // A change to the meta is searchable at once, without a sync.
        store
            .update_meta(MetaKind::Session, "a", 2, |m| {
                m.tags = vec!["shipped".into()];
                m.note.clear();
            })
            .unwrap();
        store
            .update_meta(MetaKind::Session, "b", 2, |m| m.note = "tide".into())
            .unwrap();
        assert!(hit_ids(&store, "release-blocker").is_empty());
        assert_eq!(hit_ids(&store, "shipped"), ["a"]);
        assert_eq!(hit_ids(&store, "tide"), ["b"]);
        fts_in_step(&store);
        // And the next sync doesn't write the unchanged sessions again.
        let r = store.sync_search(&rows, &all(), &mut sync).unwrap();
        assert!(!r.wrote());
        assert_eq!(hit_ids(&store, "shipped"), ["a"]);
    }

    #[test]
    fn a_provider_that_is_off_is_hidden_from_search_and_facets_but_kept() {
        let store = Store::open_in_memory().unwrap();
        let other = row("o", |s| {
            s.provider = crate::providers::opencode::ID;
            s.title = Some("Lantern wiring".into());
            s.project = Some("garden".into());
            s.account = "other".into();
        });
        let rows = [titled("c", "Lantern polish"), other];
        store
            .sync_search(&rows, &all(), &mut SearchSync::default())
            .unwrap();
        let claude = [crate::providers::claude_code::ID];
        let ids = |shown: &[ProviderId]| -> Vec<String> {
            let found = store.search("lantern", 50, shown).unwrap();
            found.sessions.into_iter().map(|h| h.id).collect()
        };
        assert_eq!(ids(&claude), ["c"]);
        let f = store.facets(&claude).unwrap();
        assert_eq!(f.providers, claude);
        assert!(!f.accounts.contains(&"other".to_string()));
        assert!(f.projects.iter().all(|(_, p)| p != "garden"));
        assert!(
            store
                .search("garden", 50, &claude)
                .unwrap()
                .projects
                .is_empty()
        );
        // On again: the row was never dropped.
        let mut both = ids(&FIRST_PARTY);
        both.sort();
        assert_eq!(both, ["c", "o"]);
    }

    #[test]
    fn control_characters_in_session_text_never_mark_a_snippet() {
        let store = Store::open_in_memory().unwrap();
        store
            .update_meta(MetaKind::Session, "a", 1, |m| {
                m.note = "a \u{2}fake\u{3} mark".into();
            })
            .unwrap();
        let title = "Tune \u{2}the\u{3} lantern\u{1}\u{3} now\u{2}";
        store
            .sync_search(&[titled("a", title)], &all(), &mut SearchSync::default())
            .unwrap();
        let hits = store.search("lantern", 50, &FIRST_PARTY).unwrap().sessions;
        assert_eq!(hits[0].snippet, "Tune the \u{2}lantern\u{3} now");
        let hits = store.search("fake", 50, &FIRST_PARTY).unwrap().sessions;
        assert_eq!(hits[0].snippet, "a \u{2}fake\u{3} mark");
        // The same after the meta changes.
        store
            .update_meta(MetaKind::Session, "a", 2, |m| {
                m.note = "\u{2}x\u{3} fake".into();
            })
            .unwrap();
        let hits = store.search("fake", 50, &FIRST_PARTY).unwrap().sessions;
        assert_eq!(hits[0].snippet, "x \u{2}fake\u{3}");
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
            .sync_search(&rows, &all(), &mut SearchSync::default())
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
            assert!(store.search(q, 50, &FIRST_PARTY).is_ok(), "{q:?}");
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
