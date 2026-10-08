//! How fast the Claude Code provider's first full index reads a large synthetic corpus: transcripts
//! shaped like real ones, where most bytes are tool results and `toolUseResult` file contents the
//! reader never uses. Ignored by default (it writes about 300 MB to the temp dir); run with
//!
//! ```sh
//! cargo test --release -p switchyard-core --test claude_index_speed -- --ignored --nocapture
//! ```

use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::time::Instant;

use serde_json::json;
use switchyard_core::model::{Config, Paths};
use switchyard_core::providers::claude_code::ClaudeCode;
use switchyard_core::providers::{Scan, SessionProvider};

const FILES: usize = 400;
const ROUNDS: usize = 30;

/// About 12 KB of source-like text, with the escapes a real file needs (quotes, newlines, tabs,
/// backslashes) and some non-ASCII.
fn file_body(seed: usize) -> String {
    let mut s = String::new();
    for i in 0..300 {
        let _ = writeln!(
            s,
            "\tlet v{i} = \"line {seed}-{i}\\n\"; // café ✓ {}",
            "x".repeat(i % 7)
        );
    }
    s
}

fn write_corpus(home: &Path) -> u64 {
    let projects = home.join("Projects");
    let dir = home.join(".claude/projects/-corpus");
    fs::create_dir_all(projects.join("garden")).unwrap();
    fs::create_dir_all(&dir).unwrap();
    let root = projects.to_str().unwrap().to_owned();
    let mut total = 0;
    for f in 0..FILES {
        let mut out = String::new();
        for r in 0..ROUNDS {
            let ts = format!("2026-10-01T12:{:02}:{:02}.000Z", r % 60, f % 60);
            let path = format!("{root}/garden/src/f{r}.rs");
            let body = file_body(f * ROUNDS + r);
            let lines = [
                json!({"type": "user", "uuid": format!("u{f}-{r}"), "timestamp": ts,
                       "cwd": format!("{root}/garden"), "gitBranch": "main", "isSidechain": false,
                       "message": {"role": "user", "content": format!("please look at f{r}")}}),
                json!({"type": "assistant", "uuid": format!("a{f}-{r}"), "timestamp": ts,
                       "cwd": format!("{root}/garden"), "isSidechain": false,
                       "message": {"role": "assistant", "model": "m", "content": [
                           {"type": "text", "text": "Reading it."},
                           {"type": "tool_use", "id": format!("toolu_{f}_{r}"), "name": "Read",
                            "input": {"file_path": path}}]},
                       "usage": {"input_tokens": 1000, "output_tokens": 50}}),
                json!({"type": "user", "uuid": format!("t{f}-{r}"), "timestamp": ts,
                       "cwd": format!("{root}/garden"), "isSidechain": false,
                       "message": {"role": "user", "content": [
                           {"type": "tool_result", "tool_use_id": format!("toolu_{f}_{r}"),
                            "content": body}]},
                       "toolUseResult": {"type": "text", "file": {"filePath": path,
                            "content": body, "numLines": 300}}}),
            ];
            for l in lines {
                out.push_str(&serde_json::to_string(&l).unwrap());
                out.push('\n');
            }
        }
        total += out.len() as u64;
        fs::write(dir.join(format!("s-{f:04}.jsonl")), out).unwrap();
    }
    total
}

#[test]
#[ignore = "writes ~300 MB; run by hand with --release"]
fn first_full_index_of_a_synthetic_corpus() {
    let home = std::env::temp_dir().join(format!("switchyard-speed-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).unwrap();
    let home = fs::canonicalize(&home).unwrap();
    let bytes = write_corpus(&home);

    let mut cfg = Config::defaults(&Paths {
        home: home.clone(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    cfg.claude_dir = home.join(".claude");
    cfg.projects_root = home.join("Projects");
    cfg.claude_data_root = home.join("Library/Application Support");
    let mut best = f64::MAX;
    for _ in 0..5 {
        let mut p = ClaudeCode::new(&cfg);
        let t = Instant::now();
        let delta = p.index(Scan::Changed).unwrap();
        let s = t.elapsed().as_secs_f64();
        best = best.min(s);
        assert_eq!(delta.sessions.len(), FILES);
        assert_eq!(delta.sessions[0].turns as usize, ROUNDS);
        assert_eq!(delta.sessions[0].project.as_deref(), Some("garden"));
    }
    println!(
        "{:.1} MB in {FILES} transcripts: best of 5 full indexes {best:.3} s ({:.0} MB/s)",
        bytes as f64 / 1e6,
        bytes as f64 / 1e6 / best
    );
    let _ = fs::remove_dir_all(&home);
}
