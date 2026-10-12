//! `switchyard`: the command-line side of Switchyard (spec §3 crates/cli).
//!
//! - `switchyard --once --json`: every session as JSON, after the full index (every transcript),
//!   what the ccsessiond diff harness (spec §4) compares against `/v1/sessions`. An index scan
//!   that doesn't finish within the engine's index timeout (a hung mount) is an error.
//!   `--prime-only` prints the engine's quick first snapshot instead (`Engine::prime`: the live
//!   sessions, every desktop record and the live sessions' transcripts, as ccsessiond's `prime`).
//! - `switchyard doctor`: checks the config file (spec §3 Config file: `config.json` in the app
//!   data dir, or `--config <file>`) and names each problem, then what each provider reads and
//!   skips, over the file's config (the defaults when it has problems or is missing). It also
//!   checks the shared project-classes file (spec §2 Classification,
//!   `~/.config/project-classes.json`): found or not, counts only (its entries are the owner's),
//!   each problem on its own line. It exits 1 when either file has problems; a provider failure
//!   is reported and doesn't change the exit code. Each provider's CLI Test comes later.
//!
//! `--once` reads with the default config (spec §3 Config file; `~/.claude`, `~/Projects`, the
//! Claude desktop data dirs): it is the oracle diff harness, which compares with ccsessiond.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use switchyard_core::engine::{Engine, Snapshot};
use switchyard_core::model::{
    CONFIG_FILE, Config, Paths, app_data_dir, dev_app_data_dir, migration_marker,
    project_classes_file, read_config, read_project_classes,
};
use switchyard_core::platform::{Platform, native};
use switchyard_core::providers::agy::Agy;
use switchyard_core::providers::claude_code::ClaudeCode;
use switchyard_core::providers::opencode::Opencode;
use switchyard_core::providers::{Scan, SessionProvider};

#[derive(Debug, Parser)]
#[command(
    name = "switchyard",
    version,
    about = "Every coding-agent session on this machine."
)]
#[command(arg_required_else_help = true, args_conflicts_with_subcommands = true)]
struct Cli {
    /// Take one snapshot, print it and exit.
    #[arg(long)]
    once: bool,

    /// Print the snapshot as JSON (with --once).
    #[arg(long, requires = "once")]
    json: bool,

    /// Print the quick first snapshot (live sessions' transcripts only), without waiting for
    /// the full index (with --once).
    #[arg(long, requires = "once")]
    prime_only: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check the config file, and what each provider reads and skips.
    Doctor {
        /// The config file to check (default: config.json in the app's data dir, and in the dev
        /// build's when there is one).
        #[arg(long, value_name = "FILE")]
        config: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let Some(paths) = Paths::from_env() else {
        eprintln!("switchyard: HOME is not set");
        return ExitCode::FAILURE;
    };
    let mut out = io::stdout().lock();
    match run(&cli, &paths, &mut out).and_then(|ok| out.flush().map(|()| ok)) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => exit_code(Err(e)),
    }
}

/// A reader that stops early (`switchyard --once --json | head -1`) closes the pipe; Rust ignores
/// SIGPIPE, so writes fail with EPIPE. That is a normal end, not an error.
fn exit_code(result: io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("switchyard: {e}");
            ExitCode::FAILURE
        }
    }
}

/// Run the command. Ok(false): it ran, and found problems (doctor).
fn run(cli: &Cli, paths: &Paths, out: &mut impl Write) -> io::Result<bool> {
    match &cli.command {
        Some(Command::Doctor { config }) => {
            let files = match config {
                Some(file) => vec![file.clone()],
                None => {
                    let dev = dev_app_data_dir(paths).join(CONFIG_FILE);
                    let dev = dev.exists().then_some(dev);
                    [Some(app_data_dir(paths).join(CONFIG_FILE)), dev]
                        .into_iter()
                        .flatten()
                        .collect()
                }
            };
            doctor(&files, paths, out)
        }
        None if cli.once => {
            let cfg = &Config::defaults(paths);
            let mut engine = Engine::new(cfg, native());
            let primed = engine.prime(Instant::now());
            let indexed = if cli.prime_only {
                Ok(false)
            } else {
                engine.index_now(Instant::now())
            };
            let errors = engine.errors();
            for e in &errors {
                eprintln!("switchyard: {e}");
            }
            if let Err(e) = indexed {
                // The engine's errors already say why (a timeout is one of them).
                let e = if errors.is_empty() {
                    e
                } else {
                    "no snapshot: the index scan didn't finish".to_owned()
                };
                return Err(io::Error::other(e));
            }
            let snapshot = if cli.prime_only {
                primed
            } else {
                engine.snapshot()
            };
            once(&snapshot, cli.json, out).map(|()| true)
        }
        // Unreachable through the parser (arg_required_else_help), kept for completeness.
        None => Ok(true),
    }
}

fn once(snapshot: &Snapshot, json: bool, out: &mut impl Write) -> io::Result<()> {
    if json {
        serde_json::to_writer_pretty(&mut *out, snapshot)?;
        writeln!(out)
    } else {
        writeln!(
            out,
            "{} live, {} sessions",
            snapshot.live.len(),
            snapshot.sessions.len()
        )
    }
}

/// Each config file's problems, then counts only: what each provider found and what it skipped,
/// read with the first file that exists (the release app's, else the dev build's; the defaults
/// when it has problems or none does), named. False when a config file has problems.
fn doctor(files: &[PathBuf], paths: &Paths, out: &mut impl Write) -> io::Result<bool> {
    writeln!(out, "switchyard {}", switchyard_core::VERSION)?;
    let mut all_ok = true;
    let mut used: Option<(&PathBuf, Config, bool)> = None;
    for file in files {
        let (cfg, ok) = check_file(file, paths, out)?;
        all_ok &= ok;
        let there = std::fs::symlink_metadata(file).is_ok();
        if there && used.is_none() {
            used = Some((file, cfg, ok));
        }
    }
    let cfg = match used {
        Some((file, cfg, true)) => {
            writeln!(out, "providers: read with {}", file.display())?;
            cfg
        }
        Some((file, cfg, false)) => {
            writeln!(
                out,
                "providers: read with the defaults ({} has problems)",
                file.display()
            )?;
            cfg
        }
        None => {
            writeln!(out, "providers: read with the defaults (no config file)")?;
            Config::defaults(paths)
        }
    };
    all_ok &= check_classes(&project_classes_file(paths), &cfg, out)?;
    providers(&cfg, out)?;
    Ok(all_ok)
}

/// Print the shared project-classes file's check: not found (`config.json`'s rules and the
/// per-project flips classify), ok with counts, or each problem. False when it has problems.
fn check_classes(file: &Path, cfg: &Config, out: &mut impl Write) -> io::Result<bool> {
    let shown = file.display();
    match read_project_classes(file) {
        Ok(None) => {
            writeln!(
                out,
                "project classes: {shown}: not found; classifying with config.json (work_repos, \
                 default_class) and the per-project flips"
            )?;
            Ok(true)
        }
        Ok(Some(rules)) => {
            writeln!(out, "project classes: {shown}: ok ({})", rules.describe())?;
            let marker = migration_marker(file);
            if marker.exists() {
                writeln!(
                    out,
                    "  - the class flips and work_repos were moved into it once ({}); remove that \
                     file to move them again",
                    marker.display()
                )?;
            } else {
                writeln!(
                    out,
                    "  - the class flips and work_repos are not moved into it yet; the app does it \
                     once, while the file and config.json check out"
                )?;
            }
            if !cfg.work_repos.is_empty() {
                writeln!(
                    out,
                    "  - note: work_repos in config.json is deprecated and not used while this file \
                     exists"
                )?;
            }
            Ok(true)
        }
        Err(problems) => {
            let n = problems.len();
            let s = if n == 1 { "" } else { "s" };
            writeln!(
                out,
                "project classes: {shown}: {n} problem{s}; the app keeps the last classification \
                 that checked out"
            )?;
            for p in problems {
                writeln!(out, "  - {p}")?;
            }
            Ok(false)
        }
    }
}

/// Print the config file's check: "ok", "not found" (the defaults) or each problem on its own
/// line. The config to go on with (the defaults when it has problems), and whether it had none.
fn check_file(file: &Path, paths: &Paths, out: &mut impl Write) -> io::Result<(Config, bool)> {
    let shown = file.display();
    if !file.exists() && std::fs::symlink_metadata(file).is_err() {
        writeln!(out, "config: {shown}: not found; using the defaults")?;
        return Ok((Config::defaults(paths), true));
    }
    match read_config(file, paths) {
        Ok(cfg) => {
            writeln!(out, "config: {shown}: ok")?;
            Ok((cfg, true))
        }
        Err(problems) => {
            let n = problems.len();
            let s = if n == 1 { "" } else { "s" };
            writeln!(
                out,
                "config: {shown}: {n} problem{s}; the checks below use the defaults"
            )?;
            for p in problems {
                writeln!(out, "  - {p}")?;
            }
            Ok((Config::defaults(paths), false))
        }
    }
}

/// Counts only: what each provider found and what it skipped.
fn providers(cfg: &Config, out: &mut impl Write) -> io::Result<()> {
    let platform = native();
    let procs = platform.process_table();
    writeln!(
        out,
        "process table: {}",
        procs.as_ref().map_or_else(
            || "unreadable".to_owned(),
            |p| format!("{} processes", p.len())
        )
    )?;
    let mut claude = ClaudeCode::new(cfg);
    let index = claude.index(Scan::Full);
    let live = claude.live(&platform, procs.as_deref().unwrap_or(&[]));
    match (&index, &live) {
        (Ok(index), Ok(live)) => {
            let st = claude.stats();
            writeln!(
                out,
                "provider claude_code: {} sessions, {} live; {} transcripts, {} desktop records",
                index.sessions.len(),
                live.len(),
                st.transcripts,
                st.desktop
            )?;
            writeln!(
                out,
                "provider claude_code: skipped {} transcript lines, {} live files, {} desktop records",
                st.bad_lines,
                st.live_failures.len(),
                st.desktop_failures.len()
            )?;
        }
        (Err(e), _) | (_, Err(e)) => writeln!(out, "provider claude_code: failed: {e}")?,
    }
    let others: [Box<dyn SessionProvider>; 2] =
        [Box::new(Opencode::new(cfg)), Box::new(Agy::new(cfg))];
    for mut p in others {
        let name = p.provider().as_str();
        let job = p.index_job(Scan::Full);
        let index = p.apply_index(job());
        let live = p.live(&platform, procs.as_deref().unwrap_or(&[]));
        match (index, live) {
            (Ok(index), Ok(live)) => writeln!(
                out,
                "provider {name}: {} sessions, {} live",
                index.sessions.len(),
                live.len()
            )?,
            (Err(e), _) | (_, Err(e)) => writeln!(out, "provider {name}: failed: {e}")?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::Arc;

    use clap::CommandFactory;
    use clap::error::ErrorKind;

    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("switchyard").chain(args.iter().copied()))
    }

    fn paths_at(home: &Path) -> Paths {
        Paths {
            home: home.to_path_buf(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        }
    }

    /// A home with nothing in it.
    fn empty_home() -> Paths {
        paths_at(&Path::new(env!("CARGO_MANIFEST_DIR")).join("no-such-home"))
    }

    fn output(args: &[&str]) -> String {
        output_with(args, &empty_home())
    }

    fn output_with(args: &[&str], paths: &Paths) -> String {
        run_with(args, paths).0
    }

    /// The output, and whether the command found no problems.
    fn run_with(args: &[&str], paths: &Paths) -> (String, bool) {
        let mut buf = Vec::new();
        let ok = run(&parse(args).unwrap(), paths, &mut buf).unwrap();
        (String::from_utf8(buf).unwrap(), ok)
    }

    /// A temp home, removed on drop.
    struct Home(std::path::PathBuf);

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A home with one CLI transcript and nothing live.
    fn home_with_a_transcript(tag: &str) -> Home {
        let dir = std::env::temp_dir().join(format!("switchyard-cli-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let projects = dir.join(".claude/projects/-p");
        std::fs::create_dir_all(&projects).unwrap();
        let line = "{\"type\": \"user\", \"timestamp\": \"2026-10-01T12:00:00.000Z\", \
                    \"message\": {\"role\": \"user\", \"content\": \"hello\"}}\n";
        std::fs::write(projects.join("s-indexed.jsonl"), line).unwrap();
        Home(dir)
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_once_json_and_doctor() {
        let c = parse(&["--once", "--json"]).unwrap();
        assert!(c.once && c.json && !c.prime_only && c.command.is_none());
        assert!(
            parse(&["--once", "--json", "--prime-only"])
                .unwrap()
                .prime_only
        );
        assert!(parse(&["--prime-only"]).is_err());
        assert!(matches!(
            parse(&["doctor"]).unwrap().command,
            Some(Command::Doctor { config: None })
        ));
        assert!(matches!(
            parse(&["doctor", "--config", "/x/c.json"]).unwrap().command,
            Some(Command::Doctor { config: Some(p) }) if p == Path::new("/x/c.json")
        ));
    }

    #[test]
    fn version_and_help_and_bad_args() {
        assert_eq!(
            parse(&["--version"]).unwrap_err().kind(),
            ErrorKind::DisplayVersion
        );
        assert_eq!(
            parse(&[]).unwrap_err().kind(),
            ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        );
        assert_eq!(
            parse(&["--json"]).unwrap_err().kind(),
            ErrorKind::MissingRequiredArgument
        );
        assert!(parse(&["--bogus"]).is_err());
        assert!(parse(&["--once", "doctor"]).is_err());
    }

    #[test]
    fn once_json_prints_the_snapshot() {
        let v: serde_json::Value = serde_json::from_str(&output(&["--once", "--json"])).unwrap();
        assert!(v["at"].as_i64().is_some_and(|at| at > 0), "{v}");
        assert_eq!(v["live"], serde_json::json!([]));
        assert_eq!(v["sessions"], serde_json::json!([]));
        assert_eq!(output(&["--once"]), "0 live, 0 sessions\n");
        assert_eq!(output(&["--once", "--prime-only"]), "0 live, 0 sessions\n");
    }

    #[test]
    fn once_waits_for_the_full_index_and_prime_only_does_not() {
        let home = home_with_a_transcript("once");
        let paths = paths_at(&home.0);
        let ids = |args: &[&str]| -> Vec<String> {
            let v: serde_json::Value = serde_json::from_str(&output_with(args, &paths)).unwrap();
            v["sessions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(ids(&["--once", "--json"]), ["s-indexed"]);
        // The prime reads only the live sessions' transcripts, and nothing is live.
        assert!(ids(&["--once", "--json", "--prime-only"]).is_empty());
    }

    #[test]
    fn broken_pipe_exits_quietly_with_success() {
        let epipe = io::Error::from(io::ErrorKind::BrokenPipe);
        assert_eq!(exit_code(Err(epipe)), ExitCode::SUCCESS);
        let other = io::Error::from(io::ErrorKind::PermissionDenied);
        assert_eq!(exit_code(Err(other)), ExitCode::FAILURE);
        // serde_json keeps the io error kind when it converts back to io::Error.
        struct ClosedPipe;
        impl Write for ClosedPipe {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let snapshot = Snapshot {
            at: 1,
            live: vec![],
            sessions: Arc::new(vec![]),
        };
        let err = once(&snapshot, true, &mut ClosedPipe).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn doctor_reports_counts_per_provider() {
        let text = output(&["doctor"]);
        assert!(text.contains("process table: "), "{text}");
        assert!(
            text.contains("provider claude_code: 0 sessions, 0 live"),
            "{text}"
        );
        assert!(
            text.contains("skipped 0 transcript lines, 0 live files, 0 desktop records"),
            "{text}"
        );
        for p in ["opencode", "agy"] {
            assert!(
                text.contains(&format!("provider {p}: 0 sessions, 0 live")),
                "{text}"
            );
        }
    }

    #[test]
    fn doctor_checks_the_shared_project_classes_file() {
        let home = home_with_a_transcript("classes");
        let paths = paths_at(&home.0);
        let file = home.0.join(".config/project-classes.json");
        let (text, ok) = run_with(&["doctor"], &paths);
        assert!(ok, "{text}");
        assert!(
            text.contains(&format!(
                "project classes: {}: not found; classifying with config.json",
                file.display()
            )),
            "{text}"
        );
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(
            &file,
            r#"{"_doc": "x", "default": "personal", "work": ["garden", "harbour-*"], "tooling": ["garden"]}"#,
        )
        .unwrap();
        let config = home.0.join("config.json");
        std::fs::write(&config, r#"{"work_repos": ["pond"]}"#).unwrap();
        let (text, ok) = run_with(&["doctor", "--config", config.to_str().unwrap()], &paths);
        assert!(ok, "{text}");
        assert!(
            text.contains(&format!(
                "project classes: {}: ok (2 work entries, 1 tooling, default personal)\n  - the \
                 class flips and work_repos are not moved into it yet; the app does it once, while \
                 the file and config.json check out\n  - note: work_repos in config.json is \
                 deprecated",
                file.display()
            )),
            "{text}"
        );
        assert!(!text.contains("harbour"), "counts only: {text}");
        let marker = home
            .0
            .join(".config/switchyard/project-classes.migrated.json");
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, "{}").unwrap();
        let (text, _) = run_with(&["doctor"], &paths);
        assert!(
            text.contains(&format!(
                "  - the class flips and work_repos were moved into it once ({})",
                marker.display()
            )),
            "{text}"
        );
        std::fs::write(&file, r#"{"default": "wrk", "work": "garden"}"#).unwrap();
        let (text, ok) = run_with(&["doctor"], &paths);
        assert!(!ok);
        assert!(
            text.contains(&format!(
                "project classes: {}: 2 problems; the app keeps the last classification that \
                 checked out\n  - `default` must be \"work\" or \"personal\"\n  - `work` must \
                 be a list of project keys\n",
                file.display()
            )),
            "{text}"
        );
        assert!(
            !text.contains("wrk") && !text.contains("garden"),
            "positions only: {text}"
        );
    }

    #[test]
    fn doctor_names_each_config_problem_and_fails() {
        let home = home_with_a_transcript("doctor");
        let paths = paths_at(&home.0);
        // Missing: the defaults, no problem.
        let (text, ok) = run_with(&["doctor"], &paths);
        assert!(ok);
        let default_file = app_data_dir(&paths).join(CONFIG_FILE);
        assert!(
            text.contains(&format!(
                "config: {}: not found; using the defaults",
                default_file.display()
            )),
            "{text}"
        );
        let file = home.0.join("config.json");
        let file_arg = file.to_str().unwrap();
        std::fs::write(&file, r#"{"work_repos": ["garden"]}"#).unwrap();
        let (text, ok) = run_with(&["doctor", "--config", file_arg], &paths);
        assert!(ok, "{text}");
        assert!(text.contains(&format!("config: {file_arg}: ok")), "{text}");
        assert!(text.contains("provider claude_code: 1 sessions"), "{text}");
        // Two problems: each on its own line, and a failing exit.
        std::fs::write(
            &file,
            r#"{"work_repo": ["garden"], "default_class": "wrk"}"#,
        )
        .unwrap();
        let (text, ok) = run_with(&["doctor", "--config", file_arg], &paths);
        assert!(!ok);
        assert!(
            text.contains(&format!(
                "config: {file_arg}: 2 problems; the checks below use the defaults\n  \
                 - unknown key `work_repo` (did you mean `work_repos`?)\n  \
                 - `default_class`: unknown variant `wrk`, expected `work` or `personal`\n"
            )),
            "{text}"
        );
        // The provider checks still run.
        assert!(text.contains("provider claude_code: 1 sessions"), "{text}");
        // A dev build's config file is checked too when it exists, and fails the run.
        let dev = dev_app_data_dir(&paths).join(CONFIG_FILE);
        std::fs::create_dir_all(dev.parent().unwrap()).unwrap();
        std::fs::write(&dev, "{").unwrap();
        let (text, ok) = run_with(&["doctor"], &paths);
        assert!(!ok);
        assert!(
            text.contains(&format!(
                "config: {}: not found; using the defaults",
                default_file.display()
            )),
            "{text}"
        );
        assert!(
            text.contains(&format!("config: {}: 1 problem;", dev.display())),
            "{text}"
        );
        assert!(
            text.contains(&format!(
                "providers: read with the defaults ({} has problems)",
                dev.display()
            )),
            "{text}"
        );
        // Only the dev file, and it checks out: the providers read with it.
        std::fs::write(&dev, r#"{"work_repos": ["garden"]}"#).unwrap();
        let (text, ok) = run_with(&["doctor"], &paths);
        assert!(ok, "{text}");
        assert!(
            text.contains(&format!("providers: read with {}", dev.display())),
            "{text}"
        );
    }
}
