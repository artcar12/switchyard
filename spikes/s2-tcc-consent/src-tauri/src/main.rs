// Spike S2: spawn session-tiles' claude-open as a Tauri externalBin and log what happens.
//
// Batch mode (no window): `switchyard-s2 --s2 [--log FILE] OP...`, or S2_ARGS="OP..." (for `tauri dev`).
// Ops, run in order, one JSON line each (stdout + appended to --log / S2_LOG):
//   info                    own pid, exe, parent, responsible process (private libsystem call)
//   probe                   AEDeterminePermissionToAutomateTarget(askUserIfNeeded = false) per Claude main pid
//   usage                   sidecar with no args (exit 2): proves the spawn works without touching Claude
//   resolve ID              claude-open --session ID --resolve-only          (env CLAUDE_OPEN_DISCLAIMED=1)
//   resolve-dir DIR         claude-open --data-dir DIR --resolve-only        (env CLAUDE_OPEN_DISCLAIMED=1)
//   resolve-fallback ID     claude-open --session ID --resolve-only          (no env: exercises the disclaim re-spawn)
//   open ID                 claude-open --session ID                          (env CLAUDE_OPEN_DISCLAIMED=1)
//   open-fallback ID        claude-open --session ID                          (no env: claude-open disclaims itself)
// Only `open` / `open-fallback` send Apple Events (and so can raise the Automation prompt).
// No args: a small window with the same ops behind buttons.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use serde_json::{json, Value};
use std::ffi::{c_void, CStr};
use std::io::Write;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Manager};
use tauri_plugin_shell::ShellExt;

const BUILD_TAG: &str = match option_env!("S2_BUILD_TAG") {
    Some(s) => s,
    None => "untagged",
};
const DISCLAIM_ENV: &str = "CLAUDE_OPEN_DISCLAIMED";

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

fn pid_path(pid: i32) -> Option<String> {
    let mut buf = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    let n = unsafe { libc::proc_pidpath(pid, buf.as_mut_ptr() as *mut c_void, buf.len() as u32) };
    (n > 0).then(|| String::from_utf8_lossy(&buf[..n as usize]).into_owned())
}

fn parent_pid(pid: i32) -> Option<i32> {
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    let n = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDTBSDINFO, 0, &mut info as *mut _ as *mut c_void, size) };
    (n == size).then_some(info.pbi_ppid as i32)
}

/// pid macOS holds responsible for `pid` (whose TCC grants apply). Private libsystem symbol.
fn responsible_pid(pid: i32) -> Option<i32> {
    let name = CStr::from_bytes_with_nul(b"responsibility_get_pid_responsible_for_pid\0").unwrap();
    let sym = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if sym.is_null() {
        return None;
    }
    let f: extern "C" fn(i32) -> i32 = unsafe { std::mem::transmute(sym) };
    Some(f(pid))
}

#[repr(C)]
struct AEDesc {
    descriptor_type: u32,
    data_handle: *mut c_void,
}
#[link(name = "CoreServices", kind = "framework")]
extern "C" {
    fn AECreateDesc(type_code: u32, data: *const c_void, size: isize, result: *mut AEDesc) -> i16;
    fn AEDisposeDesc(desc: *mut AEDesc) -> i16;
    fn AEDeterminePermissionToAutomateTarget(target: *const AEDesc, class: u32, id: u32, ask: u8) -> i32;
}
const fn four(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}

/// Consent state for sending GURL to `pid`, without ever asking the user.
fn consent_state(pid: i32) -> (i32, &'static str) {
    let mut desc = AEDesc { descriptor_type: 0, data_handle: std::ptr::null_mut() };
    let err = unsafe { AECreateDesc(four(b"kpid"), &pid as *const i32 as *const c_void, 4, &mut desc) };
    if err != 0 {
        return (err as i32, "AECreateDesc failed");
    }
    let status = unsafe { AEDeterminePermissionToAutomateTarget(&desc, four(b"GURL"), four(b"GURL"), 0) };
    unsafe { AEDisposeDesc(&mut desc) };
    let meaning = match status {
        0 => "allowed",
        -1743 => "denied (errAEEventNotPermitted)",
        -1744 => "not determined: would prompt (errAEEventWouldRequireUserConsent)",
        -600 => "process not found",
        _ => "other",
    };
    (status, meaning)
}

/// Claude desktop main processes: pid and --user-data-dir (absent = default "Claude").
fn claude_mains() -> Vec<(i32, String)> {
    let out = std::process::Command::new("/bin/ps").args(["-axo", "pid=,args="]).output();
    let text = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    text.lines()
        .filter_map(|l| {
            let l = l.trim_start();
            let (pid, args) = l.split_once(' ')?;
            let exe = "/Claude.app/Contents/MacOS/Claude";
            let i = args.find(exe)?;
            let rest = &args[i + exe.len()..];
            if !(rest.is_empty() || rest.starts_with(' ')) {
                return None;
            }
            let dir = rest
                .split_once("--user-data-dir=")
                .map(|(_, d)| d.split(" --").next().unwrap_or(d).trim().to_string())
                .unwrap_or_else(|| "(default) Claude".into());
            Some((pid.parse().ok()?, dir))
        })
        .collect()
}

fn info() -> Value {
    let me = std::process::id() as i32;
    let ppid = parent_pid(me);
    let resp = responsible_pid(me);
    let sidecar = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.join("claude-open")));
    json!({
        "pid": me, "exe": pid_path(me),
        "ppid": ppid, "parentExe": ppid.and_then(pid_path),
        "responsiblePid": resp, "responsibleExe": resp.and_then(pid_path),
        "sidecar": sidecar.as_ref().map(|p| p.display().to_string()),
        "sidecarExists": sidecar.map(|p| p.exists()),
        "termProgram": std::env::var("TERM_PROGRAM").ok(),
        "cfBundleIdentifierEnv": std::env::var("__CFBundleIdentifier").ok(),
    })
}

fn probe() -> Value {
    let rows: Vec<Value> = claude_mains()
        .into_iter()
        .map(|(pid, dir)| {
            let (status, meaning) = consent_state(pid);
            json!({"claudePid": pid, "dataDir": dir, "status": status, "meaning": meaning})
        })
        .collect();
    json!({ "targets": rows })
}

async fn sidecar(app: &AppHandle, args: &[&str], disclaimed_env: bool) -> Value {
    let cmd = match app.shell().sidecar("claude-open") {
        Ok(c) => c,
        Err(e) => return json!({"spawnError": e.to_string()}),
    };
    let mut cmd = cmd.args(args);
    if disclaimed_env {
        cmd = cmd.env(DISCLAIM_ENV, "1");
    }
    let started = Instant::now();
    match cmd.output().await {
        Ok(out) => {
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            json!({
                "argv": args, "envDisclaimed": disclaimed_env,
                "exit": out.status.code(), "elapsedMs": started.elapsed().as_millis() as u64,
                "json": serde_json::from_str::<Value>(&stdout).unwrap_or(Value::Null),
                "stdout": stdout, "stderr": String::from_utf8_lossy(&out.stderr).trim(),
            })
        }
        Err(e) => json!({"argv": args, "envDisclaimed": disclaimed_env, "spawnError": e.to_string()}),
    }
}

/// Runs ops in order; returns one JSON value per op (and any parse error).
async fn run_ops(app: &AppHandle, tokens: Vec<String>, log: Option<String>) -> (Vec<Value>, i32) {
    let mut results = Vec::new();
    let mut worst = 0;
    let mut it = tokens.into_iter();
    while let Some(op) = it.next() {
        let mut arg = || it.next().unwrap_or_default();
        let body = match op.as_str() {
            "info" => info(),
            "probe" => probe(),
            "usage" => sidecar(app, &[], true).await,
            "resolve" => sidecar(app, &["--session", &arg(), "--resolve-only"], true).await,
            "resolve-dir" => sidecar(app, &["--data-dir", &arg(), "--resolve-only"], true).await,
            "resolve-fallback" => sidecar(app, &["--session", &arg(), "--resolve-only"], false).await,
            "open" => sidecar(app, &["--session", &arg()], true).await,
            "open-fallback" => sidecar(app, &["--session", &arg()], false).await,
            other => json!({"error": format!("unknown op {other}")}),
        };
        if let Some(code) = body.get("exit").and_then(Value::as_i64) {
            if code != 0 && op != "usage" {
                worst = code as i32;
            }
        }
        let line = json!({"t": now_ms() as u64, "build": BUILD_TAG, "op": op, "result": body});
        println!("{line}");
        if let Some(path) = &log {
            if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
                let _ = writeln!(f, "{line}");
            }
        }
        results.push(line);
    }
    (results, worst)
}

#[tauri::command]
async fn s2(app: AppHandle, ops: String) -> Vec<Value> {
    let log = std::env::var("S2_LOG").ok();
    run_ops(&app, ops.split_whitespace().map(String::from).collect(), log).await.0
}

/// (ops, log path) when run in batch mode.
fn batch() -> Option<(Vec<String>, Option<String>)> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut ops: Vec<String> = match args.iter().position(|a| a == "--s2") {
        Some(i) => args[i + 1..].to_vec(),
        None => std::env::var("S2_ARGS").ok()?.split_whitespace().map(String::from).collect(),
    };
    let mut log = std::env::var("S2_LOG").ok();
    if let Some(i) = ops.iter().position(|a| a == "--log") {
        log = ops.get(i + 1).cloned();
        ops.drain(i..(i + 2).min(ops.len()));
    }
    Some((ops, log))
}

fn main() {
    // Whatever launched us must not decide the sidecar's mode; each op sets it explicitly.
    let inherited = std::env::var(DISCLAIM_ENV).ok();
    std::env::remove_var(DISCLAIM_ENV);
    let batch = batch();
    tauri::Builder::default()
        .plugin(tauri_plugin_shell::init())
        .invoke_handler(tauri::generate_handler![s2])
        .setup(move |app| {
            let handle = app.handle().clone();
            match batch.clone() {
                Some((ops, log)) => {
                    if let Some(v) = &inherited {
                        eprintln!("note: launched with {DISCLAIM_ENV}={v}; removed");
                    }
                    tauri::async_runtime::spawn(async move {
                        let (_, code) = run_ops(&handle, ops, log).await;
                        handle.exit(code);
                    });
                }
                None => {
                    tauri::WebviewWindowBuilder::new(app, "main", tauri::WebviewUrl::default())
                        .title(format!("Switchyard S2 ({BUILD_TAG})"))
                        .inner_size(640.0, 420.0)
                        .build()?;
                    if let Some(w) = app.get_webview_window("main") {
                        let _ = w.set_focus();
                    }
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
