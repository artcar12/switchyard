//! Routing, claude-open's exit codes, the terminal resume and the config file, against a fake
//! spawner: nothing here starts an opener, a terminal, claude-open or a shell.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::find::tests::{Dir, FakeSpawner};
use super::*;
use crate::engine::{Row, SessionOwner};
use crate::model::tests::sample_session;
use crate::model::{CONFIG_FILE, LiveStatus, OpenTarget, Session, SessionKind};

const HOST_ID: &str = "local_0f3c2a8e-1b2d-4c5e-9f00-123456789abc";

fn desktop(owner: Option<SessionOwner>) -> Row {
    Row {
        session: Session {
            id: "cli-id".into(),
            kind: SessionKind::Code,
            open_via: OpenTarget::Native,
            instance: Some("Claude-personal".into()),
            host_session_id: Some(HOST_ID.into()),
            ..sample_session()
        },
        status: None,
        owner,
        record: None,
        resume: None,
        prose: None,
    }
}

fn owner(pid: Option<u32>) -> Option<SessionOwner> {
    Some(SessionOwner {
        data_dir: "/Users/u/Library/Application Support/Claude-personal".into(),
        pid,
    })
}

fn cli(argv: &[&str], cwd: &str) -> Row {
    Row {
        session: Session {
            id: "0f3c2a8e-it's".into(),
            ..sample_session()
        },
        status: None,
        owner: None,
        record: None,
        resume: Some(ResumeCmd {
            cwd: cwd.into(),
            argv: argv.iter().map(|a| (*a).to_owned()).collect(),
        }),
        prose: None,
    }
}

/// An opener over `dir`: home `dir/home`, PATH `dir/bin`, scripts in `dir/scripts`, the config
/// file `dir/data/config.json`, the sidecar `dir/claude-open` (made executable only when asked).
struct Rig {
    dir: Dir,
    opener: Opener,
    fake: std::sync::Arc<FakeSpawner>,
    logs: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

/// Lets the rig keep a handle on the fake the opener owns.
struct Shared(std::sync::Arc<FakeSpawner>);

impl Spawner for Shared {
    fn run(&self, cmd: &Cmd, wait: Duration, on_timeout: OnTimeout) -> io::Result<Ran> {
        self.0.run(cmd, wait, on_timeout)
    }
}

impl Rig {
    fn new(os: Os, answers: Vec<io::Result<Ran>>) -> Rig {
        let dir = Dir::new("open");
        fs::create_dir_all(dir.0.join("bin")).unwrap();
        let fake = std::sync::Arc::new(FakeSpawner::answering(answers));
        let env = FindEnv {
            home: dir.0.join("home"),
            path: Some(dir.0.join("bin").into_os_string()),
            shell: None,
            system_dirs: vec![dir.0.join("sys")],
        };
        let logs = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut opener = Opener::new(
            os,
            env,
            Box::new(Shared(fake.clone())),
            dir.0.join("scripts"),
        )
        .with_sidecar(Some(dir.0.join("claude-open")))
        .with_config_file(Some(dir.0.join("data").join(CONFIG_FILE)));
        let sink = logs.clone();
        opener.set_log(move |l| sink.lock().unwrap().push(l.to_owned()));
        Rig {
            dir,
            opener,
            fake,
            logs,
        }
    }

    fn cmds(&self) -> Vec<Cmd> {
        self.fake.cmds()
    }

    fn scripts(&self) -> Vec<PathBuf> {
        fs::read_dir(self.dir.0.join("scripts"))
            .map(|d| d.filter_map(Result::ok).map(|e| e.path()).collect())
            .unwrap_or_default()
    }
}

fn err(r: Result<OpenResponse, OpenError>) -> (u16, &'static str) {
    let e = r.unwrap_err();
    (e.status, e.code)
}

#[test]
fn routes_by_kind_and_os() {
    let d = desktop(owner(Some(42)));
    assert_eq!(
        route(&d, Os::Mac),
        Ok(Route::ClaudeOpen {
            data_dir: "/Users/u/Library/Application Support/Claude-personal",
            pid: Some(42),
            url: format!("claude://claude.ai/epitaxy/{HOST_ID}"),
        })
    );
    assert_eq!(
        route(&d, Os::Linux),
        Ok(Route::XdgOpen {
            url: format!("claude://claude.ai/epitaxy/{HOST_ID}")
        })
    );
    // Linux needs no owner; the Mac never opens unrouted.
    let unowned = desktop(None);
    assert!(matches!(
        route(&unowned, Os::Linux),
        Ok(Route::XdgOpen { .. })
    ));
    let e = route(&unowned, Os::Mac).unwrap_err();
    assert_eq!((e.status, e.code), (409, "not_openable"));
    let mut empty_dir = desktop(owner(None));
    empty_dir.owner.as_mut().unwrap().data_dir.clear();
    assert_eq!(route(&empty_dir, Os::Mac).unwrap_err().code, "not_openable");
    // A desktop session opens in its instance, live or not.
    let mut live = desktop(owner(None));
    live.status = Some(LiveStatus::Busy);
    assert!(matches!(
        route(&live, Os::Mac),
        Ok(Route::ClaudeOpen { pid: None, .. })
    ));
    // No usable host session id, or a Cowork session: not openable.
    for bad in [
        None,
        Some(""),
        Some("local_x?y=1"),
        Some("a b"),
        Some("x/../y"),
    ] {
        let mut r = desktop(owner(Some(1)));
        r.session.host_session_id = bad.map(str::to_owned);
        for os in [Os::Mac, Os::Linux] {
            assert_eq!(route(&r, os).unwrap_err().code, "not_openable", "{bad:?}");
        }
    }
    let mut cowork = desktop(owner(Some(1)));
    cowork.session.kind = SessionKind::Cowork;
    cowork.session.open_via = OpenTarget::None;
    let e = route(&cowork, Os::Mac).unwrap_err();
    assert_eq!(
        (e.code, e.detail.as_str()),
        (
            "not_openable",
            "only Claude Code sessions in the desktop app can be opened"
        )
    );
    // By the row's routing, not its kind.
    let mut other = cowork.clone();
    other.session.provider = crate::providers::opencode::ID;
    assert_eq!(
        route(&other, Os::Mac).unwrap_err().detail,
        "this session can't be opened"
    );
    // CLI: the resume command, on either OS; not while running, not without one.
    let c = cli(&["claude", "--resume", "x"], "/p");
    for os in [Os::Mac, Os::Linux] {
        assert!(matches!(
            route(&c, os),
            Ok(Route::Terminal {
                provider: crate::providers::claude_code::ID,
                ..
            })
        ));
    }
    let mut running = c.clone();
    running.status = Some(LiveStatus::Idle);
    let e = route(&running, Os::Mac).unwrap_err();
    assert_eq!((e.status, e.code), (409, "already_running"));
    // An unknown status with a process is running too; with none to check it isn't refused.
    running.status = Some(LiveStatus::Unknown);
    running.session.pid = Some(7);
    assert_eq!(
        route(&running, Os::Mac).unwrap_err().code,
        "already_running"
    );
    running.session.pid = None;
    assert!(route(&running, Os::Mac).is_ok());
    let mut none = c;
    none.resume = None;
    assert_eq!(route(&none, Os::Linux).unwrap_err().code, "not_openable");
}

#[test]
fn claude_open_exit_codes_map_as_ccsession() {
    assert_eq!(claude_open_error(Some(2)), (500, "claude_open_usage"));
    assert_eq!(claude_open_error(Some(3)), (409, "not_openable"));
    assert_eq!(claude_open_error(Some(4)), (403, "consent_denied"));
    assert_eq!(claude_open_error(Some(5)), (504, "launch_failed"));
    assert_eq!(claude_open_error(Some(6)), (502, "send_failed"));
    for other in [Some(1), Some(7), Some(255), None] {
        assert_eq!(claude_open_error(other), (500, "claude_open_failed"));
    }
}

fn exited(code: i32, stdout: &str, stderr: &str) -> io::Result<Ran> {
    Ok(Ran::Exited {
        code: Some(code),
        stdout: stdout.into(),
        stderr: stderr.into(),
    })
}

#[test]
fn mac_desktop_runs_claude_open_for_the_owner() {
    let out = r#"{"dataDir":"/d","delivered":true,"elapsedMs":12,"instance":"Claude-personal","launched":true,"pid":42}"#;
    let rig = Rig::new(Os::Mac, vec![exited(0, out, "")]);
    // Not there yet: 503, nothing run.
    let r = rig.opener.open(&desktop(owner(Some(42))));
    assert_eq!(err(r), (503, "claude_open_missing"));
    assert!(rig.cmds().is_empty());
    rig.dir.exe("claude-open");
    let r = rig.opener.open(&desktop(owner(Some(42)))).unwrap();
    assert_eq!(
        r,
        OpenResponse {
            ok: true,
            via: OpenVia::Desktop,
            instance: Some("Claude-personal".into()),
            launched: Some(true),
            pending: None,
        }
    );
    let ran = rig.fake.ran.lock().unwrap().clone();
    let want = Cmd::new(rig.dir.0.join("claude-open"))
        .arg("--data-dir")
        .arg("/Users/u/Library/Application Support/Claude-personal")
        .arg("--pid")
        .arg("42")
        .arg("--url")
        .arg(format!("claude://claude.ai/epitaxy/{HOST_ID}"))
        .env("CLAUDE_OPEN_DISCLAIMED", "1");
    assert_eq!(ran[0].0, want);
    assert_eq!((ran[0].1, ran[0].2), (CLAUDE_OPEN_WAIT, OnTimeout::Kill));
    // No pid (the instance isn't running): no --pid; claude-open starts it.
    rig.opener.open(&desktop(owner(None))).unwrap();
    let args = &rig.cmds()[1].args;
    assert!(!args.iter().any(|a| a == "--pid"), "{args:?}");
    assert_eq!(args.len(), 4);
}

#[test]
fn claude_open_failures_answer_with_their_status_and_detail() {
    let refusal = r#"{"code":4,"error":"Switchyard isn't allowed to control Claude."}"#;
    let rig = Rig::new(
        Os::Mac,
        vec![
            exited(4, &format!("noise\n{refusal}\n"), "ignored"),
            exited(5, "", "the account didn't start\n"),
            exited(9, "not json", ""),
            Ok(Ran::TimedOut),
            Err(io::Error::from(io::ErrorKind::PermissionDenied)),
            Ok(Ran::Exited {
                code: None,
                stdout: vec![],
                stderr: vec![],
            }),
        ],
    );
    rig.dir.exe("claude-open");
    let open = || rig.opener.open(&desktop(owner(Some(1)))).unwrap_err();
    let e = open();
    assert_eq!((e.status, e.code), (403, "consent_denied"));
    assert_eq!(e.detail, "Switchyard isn't allowed to control Claude.");
    let e = open();
    assert_eq!((e.status, e.code), (504, "launch_failed"));
    assert_eq!(e.detail, "the account didn't start");
    let e = open();
    assert_eq!((e.status, e.code), (500, "claude_open_failed"));
    assert_eq!(e.detail, "claude-open exited 9");
    let e = open();
    assert_eq!((e.status, e.code), (504, "launch_failed"));
    assert!(e.detail.contains("60 s"), "{}", e.detail);
    assert_eq!(open().code, "claude_open_missing");
    let e = open();
    assert_eq!((e.status, e.code), (500, "claude_open_failed"));
    // Each refusal is logged by its code only.
    let logs = rig.logs.lock().unwrap();
    assert!(
        logs.iter()
            .any(|l| l == "[open] refused 403 consent_denied")
    );
    assert!(logs.iter().all(|l| !l.contains("Switchyard isn't")));
}

#[test]
fn linux_desktop_uses_xdg_open() {
    let rig = Rig::new(
        Os::Linux,
        vec![Ok(Ran::code(0)), Ok(Ran::code(4)), Ok(Ran::TimedOut)],
    );
    // No xdg-open on PATH.
    assert_eq!(
        err(rig.opener.open(&desktop(None))),
        (503, "opener_missing")
    );
    let xdg = rig.dir.exe("bin/xdg-open");
    let r = rig.opener.open(&desktop(None)).unwrap();
    assert_eq!(r.via, OpenVia::Desktop);
    assert_eq!(r.instance.as_deref(), Some("Claude-personal"));
    let ran = rig.fake.ran.lock().unwrap().clone();
    assert_eq!(
        ran[0].0,
        Cmd::new(&xdg).arg(format!("claude://claude.ai/epitaxy/{HOST_ID}"))
    );
    assert_eq!((ran[0].1, ran[0].2), (OPENER_WAIT, OnTimeout::Leave));
    assert_eq!(err(rig.opener.open(&desktop(None))), (502, "send_failed"));
    // Still running after the wait: started.
    assert!(rig.opener.open(&desktop(None)).is_ok());
}

/// A word from the script's exec line, unquoted (single-quoted words only).
fn exec_words(script: &[u8]) -> Vec<Vec<u8>> {
    let text = script
        .split(|&b| b == b'\n')
        .find(|l| l.starts_with(b"exec "))
        .unwrap()
        .to_vec();
    let mut words = Vec::new();
    let mut cur = Vec::new();
    let mut quoted = false;
    let mut i = 5;
    while i < text.len() {
        let b = text[i];
        if quoted {
            if b == b'\'' {
                quoted = false;
            } else {
                cur.push(b);
            }
        } else if b == b'\'' {
            quoted = true;
        } else if b == b'\\' {
            cur.push(text[i + 1]);
            i += 1;
        } else if b == b' ' {
            words.push(std::mem::take(&mut cur));
        }
        i += 1;
    }
    words.push(cur);
    words
}

#[test]
fn mac_cli_resume_writes_the_script_and_opens_it() {
    let rig = Rig::new(Os::Mac, vec![]);
    // The agent isn't anywhere: 503, no script, nothing run.
    let row = cli(&["claude", "--resume", "0f3c2a8e-it's"], "/p/it's $HOME");
    assert_eq!(err(rig.opener.open(&row)), (503, "agent_not_found"));
    assert!(rig.scripts().is_empty() && rig.cmds().is_empty());
    let claude = rig.dir.exe("home/.local/bin/claude");
    let r = rig.opener.open(&row).unwrap();
    assert_eq!(r.via, OpenVia::Terminal);
    let scripts = rig.scripts();
    assert_eq!(scripts.len(), 1);
    let script = &scripts[0];
    assert_eq!(script.file_name().unwrap(), "resume-0f3c2a8e-it_s.command");
    assert_eq!(rig.cmds(), [Cmd::new("/usr/bin/open").arg(script)]);
    let body = fs::read(script).unwrap();
    assert!(body.starts_with(b"#!/bin/sh\n"));
    assert!(
        String::from_utf8_lossy(&body).contains("cd -- '/p/it'\\''s $HOME' ||"),
        "{}",
        String::from_utf8_lossy(&body)
    );
    let words = exec_words(&body);
    assert_eq!(
        words,
        [
            claude.as_os_str().as_encoded_bytes().to_vec(),
            b"--resume".to_vec(),
            b"0f3c2a8e-it's".to_vec()
        ]
    );
    // The found path went into the config file.
    let text = fs::read_to_string(rig.dir.0.join("data").join(CONFIG_FILE)).unwrap();
    assert_eq!(
        crate::model::stored_provider_path(
            &text,
            crate::providers::claude_code::ID,
            Path::new("/")
        ),
        Some(claude.clone())
    );
}

#[test]
fn linux_cli_resume_takes_the_first_launcher_on_path() {
    let rig = Rig::new(Os::Linux, vec![]);
    let agy = rig.dir.exe("home/.npm-global/bin/agy");
    let row = cli(&["agy", "--conversation=x"], "/w");
    let mut row = row;
    row.session.provider = crate::providers::agy::ID;
    // None of the three: 503 no_terminal, and no script.
    assert_eq!(err(rig.opener.open(&row)), (503, "no_terminal"));
    assert!(rig.scripts().is_empty());
    // A different session each time: one session isn't resumed twice in a row.
    let mut open_as = |id: &str| {
        row.session.id = id.into();
        rig.opener.open(&row).unwrap();
    };
    let gt = rig.dir.exe("bin/gnome-terminal");
    open_as("s1");
    let xte = rig.dir.exe("bin/x-terminal-emulator");
    open_as("s2");
    let xdg = rig.dir.exe("bin/xdg-terminal-exec");
    open_as("s3");
    let cmds = rig.cmds();
    let script = |c: &Cmd| PathBuf::from(c.args.last().unwrap());
    assert_eq!(cmds[0], Cmd::new(&gt).arg("--").arg(script(&cmds[0])));
    assert_eq!(cmds[1], Cmd::new(&xte).arg("-e").arg(script(&cmds[1])));
    assert_eq!(cmds[2], Cmd::new(&xdg).arg(script(&cmds[2])));
    for c in &cmds {
        let s = script(c);
        assert_eq!(s.parent().unwrap(), rig.dir.0.join("scripts"));
        assert_eq!(s.extension().unwrap(), "sh");
        let words = exec_words(&fs::read(&s).unwrap());
        assert_eq!(words[0], agy.as_os_str().as_encoded_bytes());
        assert_eq!(words[1], b"--conversation=x");
    }
}

#[test]
fn a_failed_launcher_removes_its_script() {
    let rig = Rig::new(
        Os::Mac,
        vec![
            exited(1, "", "LSOpenURLsWithRole() failed"),
            Err(io::Error::from(io::ErrorKind::NotFound)),
            Ok(Ran::TimedOut),
        ],
    );
    rig.dir.exe("bin/claude");
    let row = cli(&["claude", "--resume", "x"], "/p");
    let e = rig.opener.open(&row).unwrap_err();
    assert_eq!((e.status, e.code), (502, "terminal_failed"));
    assert_eq!(e.detail, "open exited 1: LSOpenURLsWithRole() failed");
    assert!(rig.scripts().is_empty());
    assert_eq!(err(rig.opener.open(&row)), (502, "terminal_failed"));
    assert!(rig.scripts().is_empty());
    // Still running when the wait ended: started, and the script stays for it.
    assert!(rig.opener.open(&row).is_ok());
    assert_eq!(rig.scripts().len(), 1);
}

#[test]
fn hostile_resume_words_are_refused_or_quoted() {
    let rig = Rig::new(Os::Linux, vec![]);
    rig.dir.exe("bin/x-terminal-emulator");
    rig.dir.exe("bin/claude");
    // NUL can't be carried: refused before anything runs.
    let nul = cli(&["claude", "--resume", "a\0b"], "/p");
    assert_eq!(err(rig.opener.open(&nul)), (500, "script_failed"));
    let nul_cwd = cli(&["claude", "--resume", "x"], "/p\0q");
    assert_eq!(err(rig.opener.open(&nul_cwd)), (500, "script_failed"));
    assert!(rig.cmds().is_empty() && rig.scripts().is_empty());
    // Newlines, $, backticks and quotes go through as single words.
    let id = "x'\n$(id)`id`\"";
    let row = cli(&["claude", "--resume", id], "/p\n$HOME`id`'");
    rig.opener.open(&row).unwrap();
    let body = fs::read(&rig.scripts()[0]).unwrap();
    let text = String::from_utf8_lossy(&body);
    assert!(text.contains("cd -- '/p\n$HOME`id`'\\''' ||"), "{text}");
    assert!(
        text.contains("'--resume' 'x'\\''\n$(id)`id`\"'\n"),
        "{text}"
    );
}

#[test]
fn the_agent_path_is_found_once_stored_and_reused() {
    let rig = Rig::new(Os::Mac, vec![]);
    let config = rig.dir.0.join("data").join(CONFIG_FILE);
    // An absolute executable argv[0] (a configured path) is used as it is, and not stored.
    let abs = rig.dir.exe("opt/claude");
    let got = rig
        .opener
        .agent_path(crate::providers::claude_code::ID, abs.to_str().unwrap())
        .unwrap();
    assert_eq!(got, abs);
    assert!(!config.exists());
    // A stored path wins over a search.
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    fs::write(
        &config,
        format!(
            r#"{{"provider_paths": {{"opencode": "{}"}}}}"#,
            abs.display()
        ),
    )
    .unwrap();
    let on_path = rig.dir.exe("bin/opencode");
    assert_eq!(
        rig.opener
            .agent_path(crate::providers::opencode::ID, "opencode")
            .unwrap(),
        abs
    );
    // A stale stored path: searched again, and the new one stored.
    fs::write(
        &config,
        r#"{"provider_paths": {"opencode": "/gone/opencode"}}"#,
    )
    .unwrap();
    assert_eq!(
        rig.opener
            .agent_path(crate::providers::opencode::ID, "opencode")
            .unwrap(),
        on_path
    );
    let text = fs::read_to_string(&config).unwrap();
    assert_eq!(
        crate::model::stored_provider_path(&text, crate::providers::opencode::ID, Path::new("/")),
        Some(on_path)
    );
    // Found in a known dir (nothing on PATH yet), and stored.
    let rig2 = Rig::new(Os::Mac, vec![]);
    let config2 = rig2.dir.0.join("data").join(CONFIG_FILE);
    let known = rig2.dir.exe("home/.local/bin/opencode");
    assert_eq!(
        rig2.opener
            .agent_path(crate::providers::opencode::ID, "opencode")
            .unwrap(),
        known
    );
    assert!(config2.exists());
    // A hand edit counts at once, over the path found earlier.
    let edited = rig2.dir.exe("elsewhere/opencode");
    fs::write(
        &config2,
        format!(
            r#"{{"provider_paths": {{"opencode": "{}"}}}}"#,
            edited.display()
        ),
    )
    .unwrap();
    assert_eq!(
        rig2.opener
            .agent_path(crate::providers::opencode::ID, "opencode")
            .unwrap(),
        edited
    );
    // Kept for the run: with the file gone, the path found first is used again, not searched
    // for: a search would now find the one on PATH first.
    fs::remove_file(&config2).unwrap();
    rig2.dir.exe("bin/opencode");
    assert_eq!(
        rig2.opener
            .agent_path(crate::providers::opencode::ID, "opencode")
            .unwrap(),
        known
    );
    assert!(!config2.exists(), "a kept path isn't stored again");
    // Once it is gone too, searched again.
    fs::remove_file(&known).unwrap();
    assert_eq!(
        rig2.opener
            .agent_path(crate::providers::opencode::ID, "opencode")
            .unwrap(),
        rig2.dir.0.join("bin/opencode")
    );
    // A name the search won't take.
    let e = rig2
        .opener
        .agent_path(crate::providers::agy::ID, "a;b")
        .unwrap_err();
    assert_eq!((e.status, e.code), (503, "agent_not_found"));
    assert!(rig.cmds().is_empty() && rig2.cmds().is_empty());
}

#[test]
fn a_summary_wrapper_is_found_but_never_stored_and_never_replaced_by_the_agent() {
    let rig = Rig::new(Os::Mac, vec![]);
    let config = rig.dir.0.join("data").join(CONFIG_FILE);
    let agent = rig.dir.exe("opt/claude");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let stored = format!(
        r#"{{"provider_paths": {{"claude_code": "{}"}}}}"#,
        agent.display()
    );
    fs::write(&config, &stored).unwrap();
    // The provider's own program: the stored path, as Open uses it.
    assert_eq!(
        rig.opener
            .program_path(crate::providers::claude_code::ID, "claude")
            .unwrap(),
        agent
    );
    // A wrapper: searched for itself, and nothing stored.
    let wrapper = rig.dir.exe("bin/wrap");
    assert_eq!(
        rig.opener
            .program_path(crate::providers::claude_code::ID, "wrap")
            .unwrap(),
        wrapper
    );
    assert_eq!(fs::read_to_string(&config).unwrap(), stored);
    // Another provider's program isn't that provider's stored path either.
    let e = rig
        .opener
        .program_path(crate::providers::agy::ID, "nothing-here")
        .unwrap_err();
    assert_eq!((e.status, e.code), (503, "agent_not_found"));
    // An absolute path is used as it is; a relative one with a dir isn't searched.
    assert_eq!(
        rig.opener
            .program_path(crate::providers::agy::ID, wrapper.to_str().unwrap())
            .unwrap(),
        wrapper
    );
    assert!(
        rig.opener
            .program_path(crate::providers::agy::ID, "bin/wrap")
            .is_err()
    );
    assert_eq!(fs::read_to_string(&config).unwrap(), stored);
}

#[test]
fn open_config_creates_the_file_and_opens_it_in_the_editor() {
    let rig = Rig::new(Os::Mac, vec![Ok(Ran::code(0)), exited(1, "", "no app")]);
    let config = rig.dir.0.join("data").join(CONFIG_FILE);
    rig.opener.open_config().unwrap();
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        crate::model::Config::template()
    );
    assert_eq!(
        rig.cmds(),
        [Cmd::new("/usr/bin/open").arg("-t").arg(&config)]
    );
    // An existing file is left as it is.
    fs::write(&config, "{\"cli_account\": \"me\"}").unwrap();
    let e = rig.opener.open_config().unwrap_err();
    assert_eq!((e.status, e.code), (502, "open_failed"));
    assert_eq!(e.detail, "open exited 1: no app");
    assert_eq!(
        fs::read_to_string(&config).unwrap(),
        "{\"cli_account\": \"me\"}"
    );

    let rig = Rig::new(Os::Linux, vec![]);
    let config = rig.dir.0.join("data").join(CONFIG_FILE);
    assert_eq!(rig.opener.open_config().unwrap_err().code, "opener_missing");
    let xdg = rig.dir.exe("bin/xdg-open");
    rig.opener.open_config().unwrap();
    assert_eq!(rig.cmds(), [Cmd::new(&xdg).arg(&config)]);

    let none = Opener::new(
        Os::Mac,
        FindEnv::from_env("/nonexistent".into()),
        Box::new(FakeSpawner::default()),
        "/nonexistent".into(),
    );
    assert_eq!(none.open_config().unwrap_err().code, "config_failed");
}

#[test]
fn a_session_is_not_resumed_twice_in_a_row() {
    let rig = Rig::new(Os::Mac, vec![]);
    rig.dir.exe("bin/claude");
    let row = cli(&["claude", "--resume", "x"], "/p");
    rig.opener.open(&row).unwrap();
    let e = rig.opener.open(&row).unwrap_err();
    assert_eq!((e.status, e.code), (409, "already_running"));
    assert_eq!(rig.cmds().len(), 1);
    // Another session isn't held up.
    let mut other = row.clone();
    other.session.id = "y".into();
    rig.opener.open(&other).unwrap();
    // Settling: a short wait or a script gone is not enough on its own.
    let now = Instant::now();
    let script = rig.scripts().into_iter().next().unwrap();
    let r = |age: u64, script: Option<PathBuf>| Resumed {
        at: now.checked_sub(Duration::from_secs(age)).unwrap(),
        script,
    };
    assert!(!r(5, None).settled(now));
    assert!(r(RESUME_SETTLE.as_secs(), None).settled(now));
    assert!(!r(30, Some(script.clone())).settled(now), "still waiting");
    assert!(r(RESUME_START_LIMIT.as_secs(), Some(script)).settled(now));
    assert!(r(30, Some("/gone".into())).settled(now));
}

#[test]
fn a_resume_is_waiting_until_its_script_is_gone_and_stalled_after_two_minutes() {
    let rig = Rig::new(Os::Mac, vec![]);
    rig.dir.exe("bin/claude");
    let row = cli(&["claude", "--resume", "x"], "/p");
    let token = rig.opener.open(&row).unwrap().pending.expect("a token");
    assert_eq!(rig.opener.open_state(&token), Ok(OpenState::Waiting));
    // Still there after RESUME_START_LIMIT: stalled.
    let age = |token: &str, d: Duration| {
        let mut pending = rig.opener.pending.lock().unwrap();
        pending.get_mut(token).unwrap().at = Instant::now().checked_sub(d).unwrap();
    };
    age(&token, RESUME_START_LIMIT);
    assert_eq!(rig.opener.open_state(&token), Ok(OpenState::Stalled));
    // The terminal ran it (the script deleted itself): started, late or not.
    let script = rig.scripts().into_iter().next().unwrap();
    fs::remove_file(&script).unwrap();
    assert_eq!(rig.opener.open_state(&token), Ok(OpenState::Started));
    // Each resume has its own token; unknown ones are 404.
    let mut other = row.clone();
    other.session.id = "y".into();
    let second = rig.opener.open(&other).unwrap().pending.unwrap();
    assert_ne!(second, token);
    assert_eq!(rig.opener.open_state(&second), Ok(OpenState::Waiting));
    let e = rig.opener.open_state("nope").unwrap_err();
    assert_eq!((e.status, e.code), (404, "not_found"));
    // Tokens older than STALE_SCRIPT are forgotten at the next resume.
    age(&token, script::STALE_SCRIPT);
    other.session.id = "z".into();
    rig.opener.open(&other).unwrap();
    assert_eq!(rig.opener.open_state(&token).unwrap_err().code, "not_found");
    assert_eq!(rig.opener.open_state(&second), Ok(OpenState::Waiting));
    // Desktop opens have no token.
    let rig = Rig::new(Os::Linux, vec![]);
    rig.dir.exe("bin/xdg-open");
    assert_eq!(rig.opener.open(&desktop(None)).unwrap().pending, None);
}

#[test]
fn a_failed_resume_can_be_retried_at_once() {
    let rig = Rig::new(Os::Mac, vec![exited(1, "", "")]);
    rig.dir.exe("bin/claude");
    let row = cli(&["claude", "--resume", "x"], "/p");
    assert_eq!(err(rig.opener.open(&row)).1, "terminal_failed");
    rig.opener.open(&row).unwrap();
}

#[test]
fn script_dirs_follow_r3() {
    let tmp = Path::new("/tmp/x");
    assert_eq!(script_dir(Os::Mac, tmp, None), tmp.join("switchyard"));
    assert_eq!(
        script_dir(Os::Linux, tmp, Some(Path::new("/run/user/1000"))),
        PathBuf::from("/run/user/1000/switchyard")
    );
    let fallback = script_dir(Os::Linux, tmp, None);
    assert!(fallback.starts_with(tmp));
    assert!(
        fallback
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("switchyard-")
    );
    assert_eq!(
        script_dir(Os::Linux, tmp, Some(Path::new("relative"))),
        fallback
    );
}
