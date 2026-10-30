//! The agy provider over R1's scrubbed fixtures (tests/fixtures/agy, copied from
//! `spikes/r1-formats/fixtures/agy` plus `running-command`, built from R1's documented formats).
//!
//! Each fixture dir is a store: `conversation_summaries.sql`, `conversations/<uuid>.sql`, the
//! transcript and `expected.json`, whose cases give the presence-lock holder's start time (null =
//! no agy process) and the expected status. Each case runs against a fake process table and
//! platform, so the start times are exact and the cases run the same on both OSes; one test
//! also finds a real process holding the lock through the native platform.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use rusqlite::Connection;
use serde_json::Value;
use switchyard_core::model::{Config, LiveStatus, Paths, SessionKind};
use switchyard_core::platform::{Platform, ProcInfo, ProcPath, ProcStart, native};
use switchyard_core::providers::agy::Agy;
use switchyard_core::providers::{Scan, SessionProvider, TailLimits};

const STATES: [&str; 5] = [
    "background-task",
    "idle-final",
    "running-command",
    "stale-after-kill",
    "waiting-permission",
];

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/agy")
        .join(name)
}

/// A temp home holding one fixture as a store, removed on drop.
struct Store {
    dir: PathBuf,
    home: PathBuf,
    /// The conversation's workspace (`{{CWD}}`).
    cwd: PathBuf,
    id: String,
}

impl Store {
    fn new(name: &str, tag: &str) -> Store {
        let dir = std::env::temp_dir().join(format!(
            "switchyard-agy-fx-{}-{name}-{tag}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        let home = dir.join("home");
        let cwd = home.join("Projects/demo");
        fs::create_dir_all(&cwd).unwrap();
        let src = fixture(name);
        let sub = |text: &str| {
            text.replace("{{CWD}}", &cwd.to_string_lossy())
                .replace("{{HOME}}", &home.to_string_lossy())
                .replace("{{USER}}", "user")
        };
        let root = home.join(".gemini/antigravity-cli");
        fs::create_dir_all(root.join("conversations")).unwrap();
        fs::create_dir_all(root.join("presence")).unwrap();
        let sql = fs::read_to_string(src.join("conversation_summaries.sql")).unwrap();
        Connection::open(root.join("conversation_summaries.db"))
            .unwrap()
            .execute_batch(&sub(&sql))
            .unwrap();
        let conv = fs::read_dir(src.join("conversations"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let id = conv.file_stem().unwrap().to_string_lossy().into_owned();
        Connection::open(root.join(format!("conversations/{id}.db")))
            .unwrap()
            .execute_batch(&sub(&fs::read_to_string(&conv).unwrap()))
            .unwrap();
        let logs = format!("brain/{id}/.system_generated/logs");
        fs::create_dir_all(root.join(&logs)).unwrap();
        let t = fs::read_to_string(src.join(&logs).join("transcript.jsonl")).unwrap();
        fs::write(root.join(&logs).join("transcript.jsonl"), sub(&t)).unwrap();
        // The lock file stays after agy exits: its existence means nothing.
        fs::write(root.join(format!("presence/{id}.lock")), b"").unwrap();
        Store { dir, home, cwd, id }
    }

    fn root(&self) -> PathBuf {
        self.home.join(".gemini/antigravity-cli")
    }

    fn lock(&self) -> PathBuf {
        fs::canonicalize(self.root().join(format!("presence/{}.lock", self.id))).unwrap()
    }

    fn config(&self) -> Config {
        Config::defaults(&Paths {
            home: self.home.clone(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        })
    }

    /// Every file under the store, with its size and mtime.
    fn listing(&self) -> Vec<(PathBuf, u64, std::time::SystemTime)> {
        fn walk(d: &Path, out: &mut Vec<(PathBuf, u64, std::time::SystemTime)>) {
            for e in fs::read_dir(d).unwrap() {
                let p = e.unwrap().path();
                let md = fs::metadata(&p).unwrap();
                if md.is_dir() {
                    walk(&p, out);
                } else {
                    out.push((p, md.len(), md.modified().unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root(), &mut out);
        out.sort();
        out
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// A platform whose processes are what the test says.
#[derive(Default)]
struct FakePlatform {
    starts: HashMap<u32, ProcStart>,
    files: HashMap<u32, Vec<PathBuf>>,
}

impl Platform for FakePlatform {
    fn is_alive(&self, pid: u32) -> bool {
        self.starts.contains_key(&pid)
    }
    fn start_time(&self, pid: u32) -> Option<ProcStart> {
        self.starts.get(&pid).copied()
    }
    fn process_table(&self) -> Option<Vec<ProcInfo>> {
        None
    }
    fn parent_pid(&self, _pid: u32) -> Option<u32> {
        None
    }
    fn arguments(&self, _pid: u32) -> Option<Vec<String>> {
        None
    }
    fn exe(&self, _pid: u32) -> Option<ProcPath> {
        None
    }
    fn cwd(&self, _pid: u32) -> Option<ProcPath> {
        None
    }
    fn open_files(&self, pid: u32) -> Option<Vec<PathBuf>> {
        self.starts
            .contains_key(&pid)
            .then(|| self.files.get(&pid).cloned().unwrap_or_default())
    }
}

/// `2026-10-07T19:24:55.682Z` as epoch ms.
fn iso_ms(s: &str) -> i64 {
    let s = s.strip_suffix('Z').unwrap();
    let (date, time) = s.split_once('T').unwrap();
    let d: Vec<i64> = date.split('-').map(|x| x.parse().unwrap()).collect();
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let t: Vec<i64> = hms.split(':').map(|x| x.parse().unwrap()).collect();
    let ms: i64 = format!("{frac:0<3}")[..3].parse().unwrap();
    let (y, m) = if d[1] <= 2 {
        (d[0] - 1, d[1] + 9)
    } else {
        (d[0], d[1] - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + d[2] - 1;
    let days = era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468;
    (days * 86_400 + t[0] * 3600 + t[1] * 60 + t[2]) * 1000 + ms
}

fn proc_row(pid: u32, args: &[&str], cwd: &Path, start: ProcStart) -> ProcInfo {
    ProcInfo {
        pid,
        ppid: 1,
        start: Some(start),
        args: args.iter().map(|a| a.to_string()).collect(),
        exe: None,
        cwd: Some(ProcPath {
            path: cwd.to_path_buf(),
            deleted: false,
        }),
    }
}

fn status_name(s: LiveStatus) -> &'static str {
    match s {
        LiveStatus::Waiting => "waiting",
        LiveStatus::Busy => "busy",
        LiveStatus::Idle => "idle",
        LiveStatus::Error => "error",
        LiveStatus::Unknown => "unknown",
    }
}

#[test]
fn every_fixture_indexes_one_cli_session() {
    for name in STATES {
        let store = Store::new(name, "index");
        let mut p = Agy::new(&store.config());
        let d = p.index(Scan::Changed).unwrap();
        assert!(d.full, "{name}");
        assert_eq!(d.sessions.len(), 1, "{name}");
        let s = &d.sessions[0];
        assert_eq!(s.id, store.id);
        assert_eq!(s.provider, switchyard_core::providers::agy::ID);
        assert_eq!(s.kind, SessionKind::Cli);
        assert_eq!(s.cwd.as_deref(), Some(&*store.cwd.to_string_lossy()));
        assert_eq!(s.project.as_deref(), Some("demo"), "{name}");
        assert!(s.title.as_deref().is_some_and(|t| !t.is_empty()), "{name}");
        assert!(s.turns >= 1, "{name}");
        assert!(s.first_prompt.is_some() && s.created.is_some(), "{name}");
        assert!(s.last.is_some(), "{name}");
        // The newest USER_INPUT or PLANNER_RESPONSE line's created_at (19:24:53Z = base).
        let base = 1_791_401_093_000;
        let newest = match name {
            "background-task" => base + 138_000,
            "idle-final" => base + 476_000,
            "stale-after-kill" => base + 922_000,
            _ => base,
        };
        assert_eq!(s.last_message, Some(newest), "{name}");
        assert_eq!((s.pid, s.status_since), (None, None));
        // Nothing changed: nothing to report, and the store isn't copied again.
        let again = p.index(Scan::Changed).unwrap();
        assert!(!again.full && again.sessions.is_empty() && again.removed.is_empty());
        let cmd = p.resume_cmd(s).unwrap();
        assert_eq!(cmd.cwd, store.cwd);
        assert_eq!(
            cmd.argv,
            ["agy".to_string(), format!("--conversation={}", store.id)]
        );
    }
}

#[test]
fn the_idle_fixture_has_the_last_prompt_and_reply() {
    let store = Store::new("idle-final", "prose");
    let mut p = Agy::new(&store.config());
    let s = p.index(Scan::Changed).unwrap().sessions.remove(0);
    let prose = p.prose(&s.id).unwrap();
    assert!(prose.len() >= 2);
    assert!(prose.iter().all(|e| !e.text.is_empty()));
    assert!(!prose[0].text.contains("USER_REQUEST"));
    assert!(s.last_reply.is_some() && s.last_prompt.is_some());
    assert!(p.prose("not-a-session").unwrap().is_empty());
    // The detached source reads the same turns; a session with no transcript (yet) has none.
    let all = p
        .prose_source(&s)
        .unwrap()
        .read_tail(TailLimits {
            turns: usize::MAX,
            turn_chars: usize::MAX - 1,
            line_bytes: usize::MAX,
        })
        .unwrap();
    assert_eq!((&all.entries, all.total), (&prose, prose.len()));
    let unknown = switchyard_core::model::Session {
        id: "not-a-session".into(),
        ..s.clone()
    };
    let none = p
        .prose_source(&unknown)
        .unwrap()
        .read_tail(TailLimits {
            turns: usize::MAX,
            turn_chars: usize::MAX - 1,
            line_bytes: usize::MAX,
        })
        .unwrap();
    assert_eq!((none.entries.len(), none.total), (0, 0));
    let odd = switchyard_core::model::Session {
        id: "../x".into(),
        ..s.clone()
    };
    assert!(p.prose_source(&odd).is_none());
}

/// Idle, busy (running and background shell), waiting, and ended (no process: index only).
#[test]
fn fixture_cases_give_the_expected_status() {
    let mut ran = 0;
    for name in STATES {
        let store = Store::new(name, "live");
        let expected: Value =
            serde_json::from_str(&fs::read_to_string(fixture(name).join("expected.json")).unwrap())
                .unwrap();
        let mut p = Agy::new(&store.config());
        assert!(p.live_needs_procs());
        p.index(Scan::Changed).unwrap();
        for case in expected["cases"].as_array().unwrap() {
            let what = format!("{name} | {}", case["name"]);
            let want = case["expect"]["status"].as_str().unwrap();
            let Some(start) = case["lock_holder"]["start"].as_str() else {
                // Ended: no agy process, so not live (the index row stays).
                assert_eq!(want, "idle", "{what}");
                let none = p.live(&FakePlatform::default(), &[]).unwrap();
                assert!(none.is_empty(), "{what}");
                ran += 1;
                continue;
            };
            let start = ProcStart {
                epoch_ms: Some(iso_ms(start)),
                ticks: None,
            };
            let mut plat = FakePlatform::default();
            plat.starts.insert(4242, start);
            plat.files.insert(4242, vec![store.lock()]);
            let procs = [proc_row(4242, &["agy"], &store.cwd, start)];
            let live = p.live(&plat, &procs).unwrap();
            assert_eq!(live.len(), 1, "{what}");
            let l = &live[0];
            assert_eq!(status_name(l.status), want, "{what}");
            assert_eq!(
                l.session.waiting_for.as_deref(),
                case["expect"]["waiting_for"].as_str(),
                "{what}"
            );
            assert_eq!(l.session.id, store.id);
            assert_eq!(l.session.pid, Some(4242));
            assert_eq!(l.session.started, start.epoch_ms);
            assert!(l.session.status_since.is_some());
            // The index row underneath.
            assert!(l.session.title.is_some() && l.session.first_prompt.is_some());

            // A second instance (`--conversation=<uuid>`, no lock) is found by its argv.
            let mut plat = FakePlatform::default();
            plat.starts.insert(4343, start);
            let conv = format!("--conversation={}", store.id);
            let procs = [proc_row(
                4343,
                &["/usr/local/bin/agy", &conv],
                &store.cwd,
                start,
            )];
            let live = p.live(&plat, &procs).unwrap();
            assert_eq!(live.len(), 1, "{what}");
            assert_eq!(status_name(live[0].status), want, "{what} (argv)");
            assert_eq!(live[0].session.pid, Some(4343));
            ran += 1;
        }
    }
    assert_eq!(ran, 14);
}

#[test]
fn processes_that_are_not_sessions_are_skipped() {
    let store = Store::new("waiting-permission", "skip");
    let mut p = Agy::new(&store.config());
    p.index(Scan::Changed).unwrap();
    let start = ProcStart {
        epoch_ms: Some(iso_ms("2026-10-07T19:24:20Z")),
        ticks: None,
    };
    let mut plat = FakePlatform::default();
    let mut procs = Vec::new();
    for (pid, args) in [
        (1, vec!["agy", "models"]),
        (2, vec!["agy", "mcp", "serve"]),
        (3, vec!["agentapi"]),
        (4, vec!["/bin/zsh", "-c", "agy"]),
    ] {
        plat.starts.insert(pid, start);
        plat.files.insert(pid, vec![store.lock()]);
        procs.push(proc_row(pid, &args, &store.cwd, start));
    }
    assert!(p.live(&plat, &procs).unwrap().is_empty());
    // The table is older than the platform: a pid reused since then isn't the agy process.
    let reused = ProcStart {
        epoch_ms: Some(iso_ms("2026-10-07T19:24:21Z")),
        ticks: None,
    };
    plat.starts.insert(5, reused);
    plat.files.insert(5, vec![store.lock()]);
    procs.push(proc_row(5, &["agy"], &store.cwd, start));
    assert!(p.live(&plat, &procs).unwrap().is_empty());
    // A gone process neither.
    plat.starts.remove(&5);
    assert!(p.live(&plat, &procs).unwrap().is_empty());
}

#[test]
fn changes_written_to_the_wal_are_read_and_nothing_is_written_to_the_store() {
    let store = Store::new("waiting-permission", "wal");
    let mut p = Agy::new(&store.config());
    p.index(Scan::Changed).unwrap();
    let start = ProcStart {
        epoch_ms: Some(iso_ms("2026-10-07T19:24:20Z")),
        ticks: None,
    };
    let mut plat = FakePlatform::default();
    plat.starts.insert(7, start);
    plat.files.insert(7, vec![store.lock()]);
    let procs = [proc_row(7, &["agy"], &store.cwd, start)];

    let before = store.listing();
    assert_eq!(
        p.live(&plat, &procs).unwrap()[0].status,
        LiveStatus::Waiting
    );
    assert_eq!(store.listing(), before, "the provider wrote to the store");
    // Polling again copies nothing (unchanged) and still writes nothing.
    assert_eq!(
        p.live(&plat, &procs).unwrap()[0].status,
        LiveStatus::Waiting
    );
    assert_eq!(store.listing(), before);

    // agy approves and runs the command, then ends the turn, keeping its WAL open as it does
    // while it runs: the changes are only in the -wal files.
    let root = store.root();
    let conv = Connection::open(root.join(format!("conversations/{}.db", store.id))).unwrap();
    let sums = Connection::open(root.join("conversation_summaries.db")).unwrap();
    for c in [&conv, &sums] {
        c.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")
            .unwrap();
    }
    conv.execute("UPDATE steps SET status = 2 WHERE idx = 2", [])
        .unwrap();
    assert_eq!(p.live(&plat, &procs).unwrap()[0].status, LiveStatus::Busy);
    conv.execute("UPDATE steps SET status = 3 WHERE idx = 2", [])
        .unwrap();
    sums.execute(
        "UPDATE conversation_summaries SET status = 'CASCADE_RUN_STATUS_IDLE', not_fully_idle = 0",
        [],
    )
    .unwrap();
    assert!(root.join("conversation_summaries.db-wal").exists());
    let before = store.listing();
    let live = p.live(&plat, &procs).unwrap();
    assert_eq!(live[0].status, LiveStatus::Idle);
    assert_eq!(store.listing(), before, "the provider wrote to the store");
    drop((conv, sums));
}

#[test]
fn a_store_that_is_missing_or_empty_costs_nothing_and_shows_nothing() {
    let dir = std::env::temp_dir().join(format!("switchyard-agy-none-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let cfg = Config::defaults(&Paths {
        home: dir.clone(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    let mut p = Agy::new(&cfg);
    assert!(!p.live_needs_procs());
    let d = p.index(Scan::Changed).unwrap();
    assert!(d.full && d.sessions.is_empty());
    assert!(p.live(&FakePlatform::default(), &[]).unwrap().is_empty());
    assert!(!dir.join(".gemini").exists());
    let _ = fs::remove_dir_all(&dir);
}

/// A child that is `sleep 30` named `agy`, holding the presence lock open as its stdin.
struct FakeAgy(Child);

impl Drop for FakeAgy {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn a_real_process_holding_the_lock_is_live() {
    use std::os::unix::process::CommandExt as _;
    let store = Store::new("idle-final", "real");
    let mut p = Agy::new(&store.config());
    p.index(Scan::Changed).unwrap();
    let child = Command::new("sleep")
        .arg0("agy")
        .arg("30")
        .current_dir(&store.cwd)
        .stdin(fs::File::open(store.lock()).unwrap())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let child = FakeAgy(child);
    let pid = child.0.id();
    let platform = native();
    // spawn() can return before the exec: wait until the table shows `agy 30`.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let live = loop {
        let procs = platform.process_table().unwrap();
        let live = p.live(&platform, &procs).unwrap();
        if !live.is_empty() || std::time::Instant::now() > deadline {
            break live;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].session.id, store.id);
    assert_eq!(live[0].session.pid, Some(pid));
    assert_eq!(live[0].status, LiveStatus::Idle);
    drop(child);
    let procs = platform.process_table().unwrap();
    assert!(p.live(&platform, &procs).unwrap().is_empty());
}

#[test]
fn fixtures_are_scrubbed() {
    // Generic patterns only (see claude_fixtures.rs): no real home dirs.
    for name in STATES {
        let mut stack = vec![fixture(name)];
        while let Some(d) = stack.pop() {
            for e in fs::read_dir(&d).unwrap() {
                let p = e.unwrap().path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                let text = fs::read_to_string(&p).unwrap();
                for bad in ["/Users/", "/home/", "/private/var/folders/"] {
                    assert!(!text.contains(bad), "{}: {bad}", p.display());
                }
            }
        }
    }
}
