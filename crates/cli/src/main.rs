//! `switchyard`: the command-line side of Switchyard (spec §3 crates/cli).
//!
//! - `switchyard --once --json`: one snapshot as JSON, for the ccsessiond diff harness (spec §4).
//! - `switchyard doctor`: config and provider checks. Phase 1 stub: reports nothing configured.

use std::io::{self, Write};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use switchyard_core::engine::Snapshot;
use switchyard_core::model::Provider;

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

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Check the config file and each provider's CLI.
    Doctor,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut out = io::stdout().lock();
    exit_code(run(&cli, &mut out).and_then(|()| out.flush()))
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

fn run(cli: &Cli, out: &mut impl Write) -> io::Result<()> {
    match &cli.command {
        Some(Command::Doctor) => doctor(out),
        None if cli.once => once(cli.json, out),
        // Unreachable through the parser (arg_required_else_help), kept for completeness.
        None => Ok(()),
    }
}

/// Phase 2 replaces the empty snapshot with one engine pass (`prime()` then a refresh).
fn once(json: bool, out: &mut impl Write) -> io::Result<()> {
    let snapshot = Snapshot::empty();
    if json {
        serde_json::to_writer_pretty(&mut *out, &snapshot)?;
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

/// Phase 2 reads and validates the config file and runs `<cli> --version` for each provider.
fn doctor(out: &mut impl Write) -> io::Result<()> {
    writeln!(out, "switchyard {}", switchyard_core::VERSION)?;
    writeln!(out, "config: not configured (no config file read yet)")?;
    for p in Provider::ALL {
        writeln!(out, "provider {}: not configured", p.as_str())?;
    }
    writeln!(out, "nothing configured")
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;
    use clap::error::ErrorKind;

    use super::*;

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from(std::iter::once("switchyard").chain(args.iter().copied()))
    }

    fn output(args: &[&str]) -> String {
        let mut buf = Vec::new();
        run(&parse(args).unwrap(), &mut buf).unwrap();
        String::from_utf8(buf).unwrap()
    }

    #[test]
    fn cli_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn parses_once_json_and_doctor() {
        let c = parse(&["--once", "--json"]).unwrap();
        assert!(c.once && c.json && c.command.is_none());
        assert!(matches!(
            parse(&["doctor"]).unwrap().command,
            Some(Command::Doctor)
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
    fn once_json_prints_the_empty_snapshot() {
        let v: serde_json::Value = serde_json::from_str(&output(&["--once", "--json"])).unwrap();
        assert_eq!(v, serde_json::json!({ "live": [], "sessions": [] }));
        assert_eq!(output(&["--once"]), "0 live, 0 sessions\n");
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
        let err = once(true, &mut ClosedPipe).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::BrokenPipe);
    }

    #[test]
    fn doctor_reports_nothing_configured() {
        let text = output(&["doctor"]);
        assert!(text.ends_with("nothing configured\n"));
        for p in ["claude_code", "opencode", "agy"] {
            assert!(text.contains(&format!("provider {p}: not configured")));
        }
    }
}
