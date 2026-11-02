//! The runner with fake spawners: the private dir, the refusals and failures with their codes, one
//! run per project. Real programs (fake provider scripts) run in `tests/summaries.rs`.

use std::os::unix::fs::PermissionsExt as _;
use std::sync::mpsc;

use super::*;
use crate::model::tests::sample_session;

/// A temp dir, removed on drop.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Dir {
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "switchyard-sum-{}-{}-{tag}",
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

type Answer = Box<dyn Fn(&Cmd) -> io::Result<Ran> + Send + Sync>;

/// A spawner that answers with a closure (which may look at the run's dir while it exists).
struct Fake(Answer);

impl Spawner for Fake {
    fn run(&self, cmd: &Cmd, _wait: Duration, _on: OnTimeout) -> io::Result<Ran> {
        (self.0)(cmd)
    }
}

fn exited(stdout: &str) -> io::Result<Ran> {
    Ok(Ran::Exited {
        code: Some(0),
        stdout: stdout.as_bytes().to_vec(),
        stderr: Vec::new(),
    })
}

struct Rig {
    dir: Dir,
    summaries: Summaries,
    done: mpsc::Receiver<String>,
    saved: Arc<Mutex<Vec<(String, Topic)>>>,
}

impl Rig {
    fn summary_dir(&self) -> PathBuf {
        self.dir.0.join("summaries")
    }

    /// The next finished run's key.
    fn wait(&self) -> String {
        self.done
            .recv_timeout(Duration::from_secs(10))
            .expect("the run ended")
    }
}

fn rig(cfg_edit: impl Fn(&mut Config) + Send + Sync + 'static, answer: Answer) -> Rig {
    rig_with(cfg_edit, answer, |_, _| Ok(()))
}

fn rig_with(
    cfg_edit: impl Fn(&mut Config) + Send + Sync + 'static,
    answer: Answer,
    save: impl Fn(&str, &Topic) -> Result<(), String> + Send + Sync + 'static,
) -> Rig {
    let dir = Dir::new("rig");
    let home = dir.0.clone();
    let (tx, rx) = mpsc::channel();
    let tx = Mutex::new(tx);
    let saved = Arc::new(Mutex::new(Vec::new()));
    let kept = Arc::clone(&saved);
    let summaries = Summaries::new(Runner {
        spawner: Box::new(Fake(answer)),
        config: Box::new(move || {
            let mut cfg = Config::defaults(&Paths {
                home: home.clone(),
                claude_config_dir: None,
                xdg_config_home: None,
                xdg_data_home: None,
            });
            cfg.summary_dir = home.join("summaries");
            // As an install upgraded from before plugins has it (spec §12).
            cfg.summary_provider = Some(crate::providers::agy::ID);
            cfg_edit(&mut cfg);
            Ok(cfg)
        }),
        resolve: Box::new(|_, word| match word {
            "missing" => Err("missing wasn't found".into()),
            w => Ok(PathBuf::from("/fake/bin").join(w)),
        }),
        save: Box::new(move |key, topic| {
            save(key, topic)?;
            kept.lock().unwrap().push((key.to_owned(), topic.clone()));
            Ok(())
        }),
        done: Box::new(move |key| {
            let _ = tx.lock().unwrap().send(key.to_owned());
        }),
        log: Box::new(|_| {}),
        wait: Duration::from_secs(5),
    });
    Rig {
        dir,
        summaries,
        done: rx,
        saved,
    }
}

fn job(key: &str, providers: &[ProviderId]) -> Job {
    Job {
        key: key.into(),
        class: Class::Work,
        sources: providers
            .iter()
            .enumerate()
            .map(|(i, p)| Source {
                session: Session {
                    id: format!("s{i}"),
                    provider: *p,
                    title: Some(format!("Session {i}")),
                    ..sample_session()
                },
                prose: None,
            })
            .collect(),
    }
}

/// What the fake saw: the command, the prompt file's text, the dir's and the file's modes.
type Seen = Option<(Cmd, String, u32, u32)>;

#[test]
fn a_run_works_in_a_fresh_private_dir_that_is_removed_after() {
    let seen: Arc<Mutex<Seen>> = Arc::default();
    let look = Arc::clone(&seen);
    // The fake waits for the go-ahead, so the run is still going when its status is read.
    let (go, wait) = mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let r = rig(
        |c| {
            // agy (the preferred one) and Claude Code off: the newest session's provider with a
            // template runs.
            c.summary_templates
                .insert(crate::providers::agy::ID, String::new());
            c.summary_templates
                .insert(crate::providers::claude_code::ID, String::new());
            c.summary_templates.insert(
                crate::providers::opencode::ID,
                "opencode run --file {prompt_file} --dir {dir} 'two words'".into(),
            );
        },
        Box::new(move |cmd| {
            let dir = cmd.cwd.clone().unwrap();
            assert!(dir.join(RUN_MARKER).is_file());
            let prompt = std::fs::read_to_string(cmd.stdin.as_ref().unwrap()).unwrap();
            let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
            *look.lock().unwrap() = Some((
                cmd.clone(),
                prompt,
                mode(&dir),
                mode(cmd.stdin.as_ref().unwrap()),
            ));
            let _ = wait.lock().unwrap().recv();
            exited(r#"{"summary": "All good.", "open_items": [{"text": "x", "kind": "decision"}]}"#)
        }),
    );
    let started = r
        .summaries
        .start(job(
            "garden",
            &[
                crate::providers::opencode::ID,
                crate::providers::claude_code::ID,
            ],
        ))
        .unwrap();
    assert_eq!(r.summaries.status("garden").0, Some(started));
    go.send(()).unwrap();
    assert_eq!(r.wait(), "garden");
    assert_eq!(r.summaries.status("garden"), (None, None));

    let (cmd, prompt, dir_mode, file_mode) = seen.lock().unwrap().clone().unwrap();
    let dir = cmd.cwd.clone().unwrap();
    assert_eq!(dir.parent(), Some(r.summary_dir().join(RUNS_DIR).as_path()));
    assert!(
        dir.file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("run-")
    );
    assert_eq!((dir_mode, file_mode), (0o700, 0o600));
    assert_eq!(cmd.program, OsStr::new("/fake/bin/opencode"));
    let prompt_file = dir.join(PROMPT_FILE);
    assert_eq!(cmd.stdin.as_deref(), Some(prompt_file.as_path()));
    let args: Vec<&OsStr> = cmd.args.iter().map(|a| a.as_os_str()).collect();
    assert_eq!(
        args,
        [
            OsStr::new("run"),
            OsStr::new("--file"),
            prompt_file.as_os_str(),
            OsStr::new("--dir"),
            dir.as_os_str(),
            OsStr::new("two words"),
        ]
    );
    assert!(prompt.contains("Project: garden") && prompt.contains("Session 0"));
    assert!(!dir.exists(), "the private dir is removed");
    assert!(r.summary_dir().is_dir());

    let saved = r.saved.lock().unwrap();
    let (key, topic) = &saved[0];
    assert_eq!(key, "garden");
    assert_eq!(topic.summary.as_deref(), Some("All good."));
    assert_eq!((topic.open_count, topic.decision_count), (1, 1));
    assert_eq!((topic.sessions, topic.class), (2, Class::Work));
    assert_eq!(
        topic.provider,
        Some(crate::providers::opencode::ID),
        "the newest session's"
    );
    assert!(topic.updated >= started);
}

#[test]
fn a_second_start_while_one_runs_is_refused_and_starts_nothing() {
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go = Mutex::new(go_rx);
    let calls = Arc::new(AtomicU64::new(0));
    let counted = Arc::clone(&calls);
    let r = rig(
        |_| {},
        Box::new(move |_| {
            counted.fetch_add(1, Ordering::Relaxed);
            let _ = go.lock().unwrap().recv_timeout(Duration::from_secs(10));
            exited("Plain words.")
        }),
    );
    r.summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    let e = r
        .summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap_err();
    assert_eq!((e.status, e.code), (409, "already_running"));
    // Another project runs on its own.
    r.summaries
        .start(job("shed", &[crate::providers::agy::ID]))
        .unwrap();
    go_tx.send(()).unwrap();
    go_tx.send(()).unwrap();
    let mut ended = [r.wait(), r.wait()];
    ended.sort();
    assert_eq!(ended, ["garden", "shed"]);
    assert_eq!(calls.load(Ordering::Relaxed), 2);
    // Done: a re-run starts again and replaces the summary.
    go_tx.send(()).unwrap();
    r.summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    r.wait();
    let saved = r.saved.lock().unwrap();
    assert_eq!(saved.iter().filter(|(k, _)| k == "garden").count(), 2);
    assert_eq!(saved[0].1.summary.as_deref(), Some("Plain words."));
}

/// Start `job` on `r` and wait for its failure (or take the refusal).
fn failed(r: &Rig, job: Job) -> (u16, String) {
    let key = job.key.clone();
    match r.summaries.start(job) {
        Err(e) => {
            let kept = r
                .summaries
                .status(&key)
                .1
                .expect("kept as the last failure");
            assert_eq!(kept.code, e.code);
            (e.status, e.code.to_owned())
        }
        Ok(_) => {
            r.wait();
            let f = r.summaries.status(&key).1.expect("a failure");
            assert!(!f.error.is_empty());
            (0, f.code)
        }
    }
}

#[test]
fn refusals_before_the_run_have_codes_and_are_kept() {
    let r = rig(
        |c| {
            for p in crate::providers::FIRST_PARTY {
                c.summary_templates.insert(p, " ".into());
            }
        },
        Box::new(|_| exited("x")),
    );
    assert_eq!(
        failed(&r, job("garden", &[crate::providers::claude_code::ID])),
        (409, "no_template".into())
    );
    let r = rig(
        |c| {
            c.summary_templates
                .insert(crate::providers::agy::ID, "agy {nope}".into());
        },
        Box::new(|_| exited("x")),
    );
    assert_eq!(
        failed(&r, job("garden", &[crate::providers::claude_code::ID])),
        (500, "template_invalid".into())
    );
    // By default agy runs every summary, a Claude Code project's too.
    let r = rig(
        |_| {},
        Box::new(|cmd| {
            assert_eq!(cmd.program, OsStr::new("/fake/bin/agy"));
            exited("ok")
        }),
    );
    r.summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    r.wait();
    assert_eq!(
        r.saved.lock().unwrap()[0].1.provider,
        Some(crate::providers::agy::ID)
    );
    // Only opencode has a template: a Claude Code project runs with it.
    let r = rig(
        |c| {
            c.summary_templates
                .insert(crate::providers::agy::ID, String::new());
            c.summary_templates
                .insert(crate::providers::claude_code::ID, String::new());
        },
        Box::new(|cmd| {
            assert_eq!(cmd.program, OsStr::new("/fake/bin/opencode"));
            exited("ok")
        }),
    );
    r.summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    r.wait();
    assert_eq!(
        r.saved.lock().unwrap()[0].1.provider,
        Some(crate::providers::opencode::ID)
    );
}

#[test]
fn summary_provider_comes_first_and_a_provider_that_is_off_never_runs() {
    let ran = |edit: fn(&mut Config)| {
        let r = rig(edit, Box::new(|_| exited(r#"{"summary": "S"}"#)));
        r.summaries
            .start(job("garden", &[crate::providers::opencode::ID]))
            .unwrap();
        r.wait();
        let saved = r.saved.lock().unwrap();
        saved[0].1.provider
    };
    assert_eq!(ran(|_| {}), Some(crate::providers::agy::ID));
    // None set: the session's own provider.
    assert_eq!(
        ran(|c| c.summary_provider = None),
        Some(crate::providers::opencode::ID)
    );
    // The named one off: skipped, and so is the session's own when it is off.
    assert_eq!(
        ran(|c| {
            c.plugin_mut(crate::providers::agy::ID).enabled = Some(false);
            c.plugin_mut(crate::providers::opencode::ID).enabled = Some(false);
        }),
        Some(crate::providers::claude_code::ID)
    );
}

#[test]
fn a_provider_missing_from_the_configs_templates_runs_its_manifests() {
    // A plugin registered after the config was resolved has no entry: its manifest's default
    // runs, with its program.
    let r = rig(
        |c| {
            c.summary_templates.remove(&crate::providers::agy::ID);
        },
        Box::new(|cmd| {
            assert_eq!(cmd.program, OsStr::new("/fake/bin/agy"));
            exited("ok")
        }),
    );
    r.summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    r.wait();
    assert_eq!(
        r.saved.lock().unwrap()[0].1.provider,
        Some(crate::providers::agy::ID)
    );
}

#[test]
fn failures_during_the_run_have_codes_and_leave_no_dir() {
    let cases: Vec<(&str, Answer, &str)> = vec![
        (
            "exit",
            Box::new(|_| {
                Ok(Ran::Exited {
                    code: Some(2),
                    stdout: Vec::new(),
                    stderr: b"usage: bad flag\n".to_vec(),
                })
            }),
            "exit_nonzero",
        ),
        ("timeout", Box::new(|_| Ok(Ran::TimedOut)), "timeout"),
        (
            "spawn",
            Box::new(|_| Err(io::Error::from(io::ErrorKind::NotFound))),
            "binary_missing",
        ),
        (
            "eacces",
            Box::new(|_| Err(io::Error::from(io::ErrorKind::PermissionDenied))),
            "not_executable",
        ),
        (
            "other",
            Box::new(|_| Err(io::Error::other("too many open files"))),
            "start_failed",
        ),
        (
            "large",
            Box::new(|_| exited(&"x".repeat(OUTPUT_CAP))),
            "reply_too_large",
        ),
        (
            "garbage",
            Box::new(|_| exited("{\"summ")),
            "unparsable_reply",
        ),
        ("empty", Box::new(|_| exited("")), "unparsable_reply"),
        (
            "envelope",
            Box::new(|_| exited(r#"{"type":"result","is_error":true,"result":"no credit"}"#)),
            "provider_error",
        ),
    ];
    for (tag, answer, code) in cases {
        // No summary_provider: the session's own provider (Claude Code, with its JSON envelope).
        let r = rig(|c| c.summary_provider = None, answer);
        assert_eq!(
            failed(&r, job("garden", &[crate::providers::claude_code::ID])),
            (0, code.into()),
            "{tag}"
        );
        let left: Vec<_> = std::fs::read_dir(r.summary_dir().join(RUNS_DIR))
            .unwrap()
            .collect();
        assert!(left.is_empty(), "{tag}: {left:?}");
        assert!(r.saved.lock().unwrap().is_empty());
    }
    // The stderr excerpt is in the message.
    let r = rig(
        |_| {},
        Box::new(|_| {
            Ok(Ran::Exited {
                code: Some(1),
                stdout: Vec::new(),
                stderr: b"not logged in".to_vec(),
            })
        }),
    );
    r.summaries
        .start(job("g", &[crate::providers::claude_code::ID]))
        .unwrap();
    r.wait();
    let f = r.summaries.status("g").1.unwrap();
    assert_eq!(f.error, "agy exited 1: not logged in");
    // A program the resolver doesn't find.
    let r = rig(
        |c| {
            c.summary_templates
                .insert(crate::providers::agy::ID, "missing -p".into());
        },
        Box::new(|_| exited("x")),
    );
    assert_eq!(
        failed(&r, job("g", &[crate::providers::claude_code::ID])),
        (0, "binary_missing".into())
    );
    // agy runs every summary while its template is set: say how to use another.
    let f = r.summaries.status("g").1.unwrap();
    assert!(
        f.error
            .contains(r#"set plugins.agy.summary_template to """#),
        "{}",
        f.error
    );
    // The store refuses.
    let r = rig_with(
        |_| {},
        Box::new(|_| exited("ok")),
        |_, _| Err("disk full".into()),
    );
    assert_eq!(
        failed(&r, job("g", &[crate::providers::claude_code::ID])),
        (0, "store_failed".into())
    );
}

#[test]
fn a_run_whose_program_runs_is_never_given_up_and_keeps_its_dir() {
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go = Mutex::new(go_rx);
    let dir: Arc<Mutex<Option<PathBuf>>> = Arc::default();
    let seen = Arc::clone(&dir);
    let r = rig(
        |_| {},
        Box::new(move |cmd| {
            *seen.lock().unwrap() = cmd.cwd.clone();
            let _ = go.lock().unwrap().recv_timeout(Duration::from_secs(10));
            exited("Words.")
        }),
    );
    let started = r
        .summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    while dir.lock().unwrap().is_none() {
        std::thread::sleep(Duration::from_millis(5));
    }
    let run_dir = dir.lock().unwrap().clone().unwrap();
    // Far past the limit (as after a long sleep, were the clocks mixed): still running, a new
    // run is refused, and the stale sweep leaves its dir alone however old its marker.
    r.summaries.advance(Duration::from_secs(3600));
    assert_eq!(r.summaries.status("garden"), (Some(started), None));
    let e = r
        .summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap_err();
    assert_eq!(e.code, "already_running");
    remove_stale(
        &r.summary_dir(),
        Duration::ZERO,
        &r.summaries.shared.live_dirs,
    );
    assert!(run_dir.join(RUN_MARKER).is_file());
    go_tx.send(()).unwrap();
    assert_eq!(r.wait(), "garden");
    assert_eq!(r.summaries.status("garden"), (None, None));
    assert!(!run_dir.exists());
    assert!(r.summaries.shared.live_dirs.lock().unwrap().is_empty());
}

#[test]
fn a_run_stuck_outside_its_program_is_a_timeout_and_cant_store_over_a_newer_one() {
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let go = Mutex::new(go_rx);
    let answers = Arc::new(AtomicU64::new(0));
    let saves = Arc::new(AtomicU64::new(0));
    // The first run hangs in the store, after its program.
    let r = rig_with(
        |_| {},
        Box::new(move |_| {
            if answers.fetch_add(1, Ordering::Relaxed) == 0 {
                exited("Late words.")
            } else {
                exited("Fresh words.")
            }
        }),
        move |_, _| {
            if saves.fetch_add(1, Ordering::Relaxed) == 0 {
                let _ = go.lock().unwrap().recv_timeout(Duration::from_secs(10));
            }
            Ok(())
        },
    );
    r.summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    // Status calls don't wait for the store, for this project or another.
    std::thread::sleep(Duration::from_millis(100));
    assert!(r.summaries.status("garden").0.is_some());
    assert_eq!(r.summaries.status("shed"), (None, None));
    // Not yet past the limit and the margin, then past it: a timeout, and a new run may start.
    r.summaries.advance(Duration::from_secs(4) + STUCK_MARGIN);
    assert!(r.summaries.status("garden").0.is_some());
    r.summaries.advance(Duration::from_secs(2));
    let (running, failure) = r.summaries.status("garden");
    assert_eq!(running, None);
    assert_eq!(failure.unwrap().code, "timeout");
    r.summaries
        .start(job("garden", &[crate::providers::claude_code::ID]))
        .unwrap();
    // The newer run's save waits for the stuck one's, so its summary is the one kept.
    std::thread::sleep(Duration::from_millis(100));
    go_tx.send(()).unwrap();
    assert_eq!(r.wait(), "garden");
    assert_eq!(r.summaries.status("garden"), (None, None));
    std::thread::sleep(Duration::from_millis(100));
    assert!(r.done.try_recv().is_err(), "the stuck run reports nothing");
    let saved = r.saved.lock().unwrap();
    let words: Vec<_> = saved.iter().map(|(_, t)| t.summary.as_deref()).collect();
    assert_eq!(words, [Some("Late words."), Some("Fresh words.")]);
}

#[test]
fn a_new_run_clears_the_last_failure_once_it_works() {
    let fail = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let flag = Arc::clone(&fail);
    let r = rig(
        |_| {},
        Box::new(move |_| {
            if flag.load(Ordering::Relaxed) {
                Ok(Ran::TimedOut)
            } else {
                exited("fine")
            }
        }),
    );
    r.summaries
        .start(job("g", &[crate::providers::claude_code::ID]))
        .unwrap();
    r.wait();
    assert_eq!(r.summaries.status("g").1.unwrap().code, "timeout");
    fail.store(false, Ordering::Relaxed);
    r.summaries
        .start(job("g", &[crate::providers::claude_code::ID]))
        .unwrap();
    r.wait();
    assert_eq!(r.summaries.status("g"), (None, None));
}

#[test]
fn run_dirs_left_behind_are_removed_once_stale() {
    let r = rig(|_| {}, Box::new(|_| exited("ok")));
    let summary_dir = r.summary_dir();
    let runs = summary_dir.join(RUNS_DIR);
    let live = LiveDirs::default();
    let left = RunDir::create(&summary_dir, 7, &live).unwrap();
    let left_path = left.0.clone();
    std::mem::forget(left);
    live.lock().unwrap().clear();
    std::fs::write(left_path.join("prompt.txt"), "old").unwrap();
    // Not Switchyard's: a run-named dir without the marker (in its dir, or a shared summary dir's
    // own repo), another name, a link to a marked dir.
    std::fs::create_dir_all(runs.join("run-tracker")).unwrap();
    std::fs::create_dir_all(summary_dir.join("run-tracker")).unwrap();
    std::fs::write(summary_dir.join("run-tracker/.switchyard-run"), "").unwrap();
    std::fs::create_dir_all(runs.join("keep-me")).unwrap();
    std::fs::write(runs.join("keep-me").join(RUN_MARKER), "").unwrap();
    std::os::unix::fs::symlink(&left_path, runs.join("run-link")).unwrap();
    // Young: kept.
    remove_stale(&summary_dir, Duration::from_secs(60), &live);
    assert!(left_path.exists());
    // Older than twice the wait: removed; nothing else is.
    std::thread::sleep(Duration::from_millis(20));
    remove_stale(&summary_dir, Duration::ZERO, &live);
    assert!(!left_path.exists());
    for kept in [
        runs.join("run-tracker"),
        summary_dir.join("run-tracker"),
        runs.join("keep-me"),
    ] {
        assert!(kept.is_dir(), "{}", kept.display());
    }
    assert!(std::fs::symlink_metadata(runs.join("run-link")).is_ok());
}

#[test]
fn the_programs_dir_goes_first_on_path() {
    let got = path_with(
        Some(Path::new("/opt/node/bin")),
        Some("/usr/bin:/bin".into()),
    );
    assert_eq!(got, Some("/opt/node/bin:/usr/bin:/bin".into()));
    assert_eq!(
        path_with(Some(Path::new("/opt/bin")), None),
        Some("/opt/bin".into())
    );
    assert_eq!(
        path_with(Some(Path::new("/opt/bin")), Some("::/usr/bin:".into())),
        Some("/opt/bin:/usr/bin".into())
    );
    assert_eq!(path_with(Some(Path::new("/a:b")), None), None);
    assert_eq!(path_with(None, Some("/usr/bin".into())), None);
}

#[test]
fn the_config_file_is_read_for_each_run() {
    let dir = Dir::new("cfg");
    let paths = Paths {
        home: dir.0.clone(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    };
    let file = dir.0.join("config.json");
    // Missing: the defaults, with every provider's built-in template.
    let c = load_config(Some(&file), Some(&paths)).unwrap();
    for p in crate::providers::FIRST_PARTY {
        assert_eq!(c.summary_templates[&p], default_template(p));
    }
    std::fs::write(
        &file,
        r#"{"summary_templates": {"agy": ""}, "max_input_chars": 10}"#,
    )
    .unwrap();
    let c = load_config(Some(&file), Some(&paths)).unwrap();
    assert_eq!(c.summary_templates[&crate::providers::agy::ID], "");
    assert_eq!(
        c.summary_templates[&crate::providers::claude_code::ID],
        default_template(crate::providers::claude_code::ID)
    );
    assert_eq!(c.max_input_chars, 10);
    std::fs::write(&file, "{\"max_input_chars\": ").unwrap();
    assert!(load_config(Some(&file), Some(&paths)).is_err());
    assert!(load_config(Some(&file), None).is_err());
}
