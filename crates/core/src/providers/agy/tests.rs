//! The provider's own rules: process matching, what is not a session, keeping the previous state
//! when the private copy fails, and the index delta. The R1 fixtures run in
//! `tests/agy_fixtures.rs`.

use std::sync::atomic::{AtomicBool, Ordering};

use rusqlite::Connection;

use super::copy::FileSig;
use super::*;
use crate::model::Paths;
use crate::platform::ProcPath;

const ID: &str = "556bfe30-006e-4e8c-aca8-3c06ee06f97e";

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| a.to_string()).collect()
}

#[test]
fn agy_processes_and_their_conversation_argument() {
    assert!(is_session_proc(&s(&["agy"])));
    assert!(is_session_proc(&s(&["/usr/local/bin/agy", "-p", "hi"])));
    assert!(is_session_proc(&s(&["agy", "--conversation=x"])));
    for not in [
        &["agy", "models"][..],
        &["agy", "remote-control"],
        &["agentapi"],
        &["agy-helper"],
        &[],
    ] {
        assert!(!is_session_proc(&s(not)), "{not:?}");
    }
    assert_eq!(
        conversation_arg(&s(&["agy", &format!("--conversation={ID}")])),
        Some(ID)
    );
    assert_eq!(
        conversation_arg(&s(&["agy", "--conversation", ID])),
        Some(ID)
    );
    assert_eq!(
        conversation_arg(&s(&["agy", "-conversation", ID])),
        Some(ID)
    );
    assert_eq!(conversation_arg(&s(&["agy", "--conversation"])), None);
    assert_eq!(conversation_arg(&s(&["agy", "--conversation=../x"])), None);
    assert_eq!(conversation_arg(&s(&["agy", "-c"])), None);
    assert_eq!(
        conversation_arg(&s(&["agy", "-p", "--conversation=x y"])),
        None
    );
}

#[test]
fn resume_argv_uses_the_configured_cli() {
    let mut cfg = Config::defaults(&Paths {
        home: "/h".into(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    assert_eq!(
        resume_argv(&cfg, ID),
        ["agy".to_string(), format!("--conversation={ID}")]
    );
    cfg.provider_paths
        .insert(crate::providers::agy::ID, "/opt/agy".into());
    assert_eq!(resume_argv(&cfg, ID)[0], "/opt/agy");
}

/// A temp home with an agy store whose summaries table starts empty; removed on drop.
struct Home {
    dir: PathBuf,
    cfg: Config,
}

impl Home {
    fn new(tag: &str) -> Home {
        let dir =
            std::env::temp_dir().join(format!("switchyard-agy-u-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cfg = Config::defaults(&Paths {
            home: dir.join("home"),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        fs::create_dir_all(cfg.agy_dir.join("presence")).unwrap();
        fs::create_dir_all(cfg.agy_dir.join("conversations")).unwrap();
        fs::create_dir_all(dir.join("runs")).unwrap();
        fs::create_dir_all(dir.join("tmp")).unwrap();
        let ddl = fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures/agy/idle-final/conversation_summaries.sql"),
        )
        .unwrap();
        let c = Connection::open(cfg.agy_dir.join(SUMMARIES_DB)).unwrap();
        c.execute_batch(&ddl).unwrap();
        c.execute("DELETE FROM conversation_summaries", []).unwrap();
        Home { dir, cfg }
    }

    fn db(&self) -> Connection {
        Connection::open(self.cfg.agy_dir.join(SUMMARIES_DB)).unwrap()
    }

    /// A row; `extra` is `column = value` SQL for the defaults it changes.
    fn add(&self, id: &str, workspace: &Path, extra: &str) {
        let c = self.db();
        c.execute(
            "INSERT INTO conversation_summaries (conversation_id, title, last_modified_time, \
             workspace_uris, last_user_input_time, app_data_dir, status) VALUES (?1, 'T', \
             '2026-10-07 19:24:54.5+00:00', ?2, '0001-01-01 00:00:00+00:00', 'antigravity-cli', \
             'CASCADE_RUN_STATUS_IDLE')",
            rusqlite::params![id, format!("[\"file://{}\"]", workspace.display())],
        )
        .unwrap();
        if !extra.is_empty() {
            c.execute(
                &format!("UPDATE conversation_summaries SET {extra} WHERE conversation_id = ?1"),
                [id],
            )
            .unwrap();
        }
    }

    /// A write that grows the summaries DB, so its signature changes even within one mtime
    /// tick (Linux's are coarse); the edits above it may rewrite a page in place.
    fn grow(&self) {
        grow(&self.cfg.agy_dir.join(SUMMARIES_DB));
    }

    fn runs(&self) -> PathBuf {
        self.dir.join("runs")
    }

    fn provider(&self, fs: Arc<dyn CopyFs>) -> Agy {
        Agy::with_parts(&self.cfg, self.runs(), fs, self.dir.join("tmp"))
    }

    fn tmp_is_empty(&self) -> bool {
        fs::read_dir(self.dir.join("tmp")).unwrap().next().is_none()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// The real file system, whose copies come out as garbage while `garble` is set, and which
/// counts them.
#[derive(Default)]
struct Switch {
    garble: AtomicBool,
    copies: std::sync::atomic::AtomicU32,
}

impl CopyFs for Switch {
    fn stat(&self, path: &Path) -> std::io::Result<Option<FileSig>> {
        RealFs.stat(path)
    }
    fn copy(&self, from: &Path, to: &Path) -> std::io::Result<bool> {
        self.copies.fetch_add(1, Ordering::Relaxed);
        let ok = RealFs.copy(from, to)?;
        if self.garble.load(Ordering::Relaxed) {
            fs::write(to, vec![0x5a; 8192])?;
        }
        Ok(ok)
    }
}

/// A platform where every pid in `files` is alive since `start` with those files open.
struct Plat {
    start: ProcStart,
    files: HashMap<u32, Vec<PathBuf>>,
}

impl Platform for Plat {
    fn is_alive(&self, pid: u32) -> bool {
        self.files.contains_key(&pid)
    }
    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        self.files.contains_key(&pid).then_some(self.start)
    }
    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        None
    }
    fn parent_pid(&self, _: u32) -> Option<u32> {
        None
    }
    fn arguments(&self, _: u32) -> Option<Vec<String>> {
        None
    }
    fn exe(&self, _: u32) -> Option<ProcPath> {
        None
    }
    fn cwd(&self, _: u32) -> Option<ProcPath> {
        None
    }
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        self.files.get(&pid).cloned()
    }
}

const START: ProcStart = ProcStart {
    epoch_ms: Some(1_791_401_060_000),
    ticks: None,
};

fn agy_proc(pid: u32, cwd: &Path) -> ProcInfo {
    ProcInfo {
        pid,
        ppid: 1,
        start: Some(START),
        args: s(&["agy"]),
        exe: None,
        cwd: Some(ProcPath {
            path: cwd.to_path_buf(),
            deleted: false,
        }),
    }
}

fn lock(home: &Home, id: &str) -> PathBuf {
    let p = home.cfg.agy_dir.join(format!("presence/{id}.lock"));
    fs::write(&p, b"").unwrap();
    fs::canonicalize(p).unwrap()
}

fn grow(db: &Path) {
    Connection::open(db)
        .unwrap()
        .execute_batch(
            "CREATE TABLE IF NOT EXISTS pad (b); INSERT INTO pad VALUES (zeroblob(8192));",
        )
        .unwrap();
}

fn ids(d: &IndexDelta) -> Vec<&str> {
    d.sessions.iter().map(|s| s.id.as_str()).collect()
}

#[test]
fn summary_runs_sub_agents_and_desktop_rows_are_not_sessions() {
    let home = Home::new("filters");
    let work = home.dir.join("home/Projects/garden");
    fs::create_dir_all(&work).unwrap();
    let run = home.runs().join("run-1");
    fs::create_dir_all(&run).unwrap();
    // agy may store the run dir resolved or not: both are filtered.
    let linked = home.dir.join("runs-link");
    std::os::unix::fs::symlink(home.runs(), &linked).unwrap();
    home.add("aaaa", &work, "");
    home.add("bbbb", &run, "");
    home.add("cccc", &linked.join("run-2"), "");
    home.add(
        "dddd",
        &work,
        "parent_conversation_id = 'aaaa', nesting_depth = 1",
    );
    home.add("eeee", &work, "app_data_dir = 'antigravity'");
    home.add("ffff", &work, "nesting_depth = 1");
    // Summary-run dir given through the link, rows stored with the real path.
    let mut p = Agy::with_parts(
        &home.cfg,
        linked.clone(),
        Arc::new(RealFs),
        home.dir.join("tmp"),
    );
    let d = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&d), ["aaaa"]);
    let s = &d.sessions[0];
    assert_eq!(s.project.as_deref(), Some("garden"));
    assert_eq!(s.project_source, ProjectSource::Cwd);
    assert_eq!(s.last, Some(1_791_401_094_500));
    assert_eq!(s.created, None);

    // Live: a lock on a summary run's conversation, or a process working in the run dir, or a
    // sub-agent's lock, is no session.
    let plat = Plat {
        start: START,
        files: HashMap::from([
            (1, vec![lock(&home, "bbbb")]),
            (2, vec![lock(&home, "aaaa")]),
            (3, vec![lock(&home, "dddd")]),
        ]),
    };
    let procs = [agy_proc(1, &work), agy_proc(2, &run), agy_proc(3, &work)];
    assert!(p.live(&plat, &procs).unwrap().is_empty());
    let procs = [agy_proc(2, &work)];
    let live = p.live(&plat, &procs).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].session.id, "aaaa");
    // No steps DB yet: the summary decides.
    assert_eq!(live[0].status, LiveStatus::Idle);
}

#[test]
fn the_index_reports_changes_and_removals_and_copies_only_on_change() {
    let home = Home::new("delta");
    let work = home.dir.join("home/Projects/garden");
    let fs_ = Arc::new(Switch::default());
    let mut p = home.provider(fs_.clone());
    home.add("aaaa", &work, "");
    home.add("bbbb", &work, "");
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.full);
    assert_eq!(ids(&d), ["aaaa", "bbbb"]);
    assert_eq!(fs_.copies.load(Ordering::Relaxed), 1);
    let d = p.index(Scan::Changed).unwrap();
    assert!(!d.full && d.sessions.is_empty() && d.removed.is_empty());
    assert_eq!(
        fs_.copies.load(Ordering::Relaxed),
        1,
        "unchanged, yet copied"
    );

    home.db()
        .execute(
            "UPDATE conversation_summaries SET title = 'U' WHERE conversation_id = 'bbbb'",
            [],
        )
        .unwrap();
    home.db()
        .execute(
            "DELETE FROM conversation_summaries WHERE conversation_id = 'aaaa'",
            [],
        )
        .unwrap();
    home.add("cccc", &work, "");
    home.grow();
    let d = p.index(Scan::Changed).unwrap();
    assert_eq!(ids(&d), ["bbbb", "cccc"]);
    assert_eq!(d.sessions[0].title.as_deref(), Some("U"));
    assert_eq!(d.removed, ["aaaa"]);
    let d = p.index(Scan::Full).unwrap();
    assert!(d.full);
    assert_eq!(ids(&d), ["bbbb", "cccc"]);
    assert!(home.tmp_is_empty());
}

#[test]
fn a_copy_that_stays_torn_keeps_the_previous_state() {
    let home = Home::new("torn");
    let work = home.dir.join("home/Projects/garden");
    let fs_ = Arc::new(Switch::default());
    let mut p = home.provider(fs_.clone());
    home.add("aaaa", &work, "status = 'CASCADE_RUN_STATUS_RUNNING'");
    assert_eq!(ids(&p.index(Scan::Changed).unwrap()), ["aaaa"]);
    let plat = Plat {
        start: START,
        files: HashMap::from([(1, vec![lock(&home, "aaaa")])]),
    };
    let procs = [agy_proc(1, &work)];
    assert_eq!(p.live(&plat, &procs).unwrap()[0].status, LiveStatus::Busy);

    // agy changes the store, and every copy comes out torn (NOTADB).
    home.add("bbbb", &work, "");
    home.db()
        .execute(
            "UPDATE conversation_summaries SET status = 'CASCADE_RUN_STATUS_IDLE'",
            [],
        )
        .unwrap();
    home.grow();
    fs_.garble.store(true, Ordering::Relaxed);
    let before = fs_.copies.load(Ordering::Relaxed);
    let err = p.index(Scan::Changed).unwrap_err();
    assert!(err.to_string().contains("4 copies"), "{err}");
    assert_eq!(fs_.copies.load(Ordering::Relaxed) - before, 4);
    // Live keeps the summary it had: still busy, not unknown.
    let live = p.live(&plat, &procs).unwrap();
    assert_eq!(live[0].status, LiveStatus::Busy);
    assert_eq!(live[0].session.title.as_deref(), Some("T"));
    assert!(home.tmp_is_empty());

    // The copies come out whole again: the change lands.
    fs_.garble.store(false, Ordering::Relaxed);
    let d = p.index(Scan::Changed).unwrap();
    assert!(!d.full);
    assert_eq!(ids(&d), ["bbbb"]);
    assert_eq!(p.live(&plat, &procs).unwrap()[0].status, LiveStatus::Idle);
}

#[test]
fn a_steps_db_that_cannot_be_read_is_unknown_until_it_can() {
    let home = Home::new("steps");
    let work = home.dir.join("home/Projects/garden");
    let fs_ = Arc::new(Switch::default());
    let mut p = home.provider(fs_.clone());
    home.add(ID, &work, "");
    p.index(Scan::Changed).unwrap();
    let steps = home.cfg.agy_dir.join(format!("conversations/{ID}.db"));
    Connection::open(&steps)
        .unwrap()
        .execute_batch(
            "CREATE TABLE steps (idx INTEGER, step_type INTEGER, status INTEGER, metadata BLOB);
             INSERT INTO steps VALUES (0, 14, 3, NULL), (1, 132, 9, NULL);",
        )
        .unwrap();
    let plat = Plat {
        start: START,
        files: HashMap::from([(1, vec![lock(&home, ID)])]),
    };
    let procs = [agy_proc(1, &work)];
    fs_.garble.store(true, Ordering::Relaxed);
    let live = p.live(&plat, &procs).unwrap();
    assert_eq!(live[0].status, LiveStatus::Unknown);
    fs_.garble.store(false, Ordering::Relaxed);
    let live = p.live(&plat, &procs).unwrap();
    assert_eq!(live[0].status, LiveStatus::Waiting);
    assert_eq!(live[0].session.waiting_for.as_deref(), Some("permission"));
    let since = live[0].session.status_since;
    // Unchanged: nothing copied, the same status and since.
    let n = fs_.copies.load(Ordering::Relaxed);
    let live = p.live(&plat, &procs).unwrap();
    assert_eq!(fs_.copies.load(Ordering::Relaxed), n);
    assert_eq!(live[0].session.status_since, since);
    // A provider built to replace this one (a config change) keeps when the status began.
    std::thread::sleep(std::time::Duration::from_millis(5));
    let mut q = home.provider(fs_.clone());
    q.adopt_live_since(p.live_since());
    q.index(Scan::Changed).unwrap();
    let live = q.live(&plat, &procs).unwrap();
    assert_eq!(live[0].status, LiveStatus::Waiting);
    assert_eq!(live[0].session.status_since, since);
    // A torn re-read keeps the steps it had.
    Connection::open(&steps)
        .unwrap()
        .execute("UPDATE steps SET status = 3 WHERE idx = 1", [])
        .unwrap();
    grow(&steps);
    fs_.garble.store(true, Ordering::Relaxed);
    assert_eq!(
        p.live(&plat, &procs).unwrap()[0].status,
        LiveStatus::Waiting
    );
    fs_.garble.store(false, Ordering::Relaxed);
    assert_eq!(p.live(&plat, &procs).unwrap()[0].status, LiveStatus::Idle);
    assert!(home.tmp_is_empty());
}

#[test]
fn argv_counts_only_for_a_process_without_a_lock() {
    let home = Home::new("argv");
    let work = home.dir.join("home/Projects/garden");
    home.add("aaaa", &work, "");
    home.add("bbbb", &work, "status = 'CASCADE_RUN_STATUS_RUNNING'");
    let mut p = home.provider(Arc::new(RealFs));
    p.index(Scan::Changed).unwrap();
    // Started on aaaa, then forked to bbbb: it holds bbbb's lock, and aaaa is not open.
    let plat = Plat {
        start: START,
        files: HashMap::from([(1, vec![lock(&home, "bbbb")])]),
    };
    let mut proc1 = agy_proc(1, &work);
    proc1.args = s(&["agy", "--conversation=aaaa"]);
    let live = p.live(&plat, std::slice::from_ref(&proc1)).unwrap();
    let ids: Vec<&str> = live.iter().map(|l| l.session.id.as_str()).collect();
    assert_eq!(ids, ["bbbb"]);
    assert_eq!(live[0].status, LiveStatus::Busy);
    // Without a lock (a second instance), its argv names the conversation.
    let plat = Plat {
        start: START,
        files: HashMap::from([(1, vec![])]),
    };
    let live = p.live(&plat, &[proc1]).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].session.id, "aaaa");
}

#[test]
fn a_steps_db_without_its_table_yet_has_no_steps() {
    let home = Home::new("notable");
    let work = home.dir.join("home/Projects/garden");
    home.add(ID, &work, "status = 'CASCADE_RUN_STATUS_RUNNING'");
    let mut p = home.provider(Arc::new(RealFs));
    p.index(Scan::Changed).unwrap();
    let steps = home.cfg.agy_dir.join(format!("conversations/{ID}.db"));
    Connection::open(&steps)
        .unwrap()
        .execute_batch("CREATE TABLE trajectory_meta (trajectory_id TEXT);")
        .unwrap();
    let plat = Plat {
        start: START,
        files: HashMap::from([(1, vec![lock(&home, ID)])]),
    };
    let live = p.live(&plat, &[agy_proc(1, &work)]).unwrap();
    assert_eq!(live[0].status, LiveStatus::Busy);
}
