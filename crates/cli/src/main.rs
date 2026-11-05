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
//!   each problem on its own line, and a warning (not a problem) when stored work flips or
//!   `work_repos` entries would make projects work that the file doesn't, read from the store of
//!   the build whose `config.json` it used (the dev build's when that is the one). Once
//!   `classes migrate --apply` has run for that build, a note says when instead. It exits 1 when
//!   either file has problems; a provider failure is reported and doesn't change the exit code.
//!   Each provider's CLI Test comes later.
//! - `switchyard classes migrate [--apply [--again]] [--data-dir DIR]`: moves the per-project
//!   flips stored by the app (the release build's data dir unless `--data-dir`; the store is read
//!   only) and `config.json`'s `work_repos` into the shared project-classes file (spec §2):
//!   without `--apply` it prints counts only; with it, it adds the missing work keys
//!   (`classify::apply_migration`) and records the run in that data dir
//!   (`classify::CLASSES_MIGRATED_FILE`). It refuses (exit 1, nothing written) when the store
//!   can't be read, `config.json` or the shared file has problems, there is no shared file, or
//!   the run is recorded already (unless `--again`; the dry run says it ran).
//! - `switchyard hold (<provider:id> | <id> | --self) [--note TEXT] [--clear] [--data-dir DIR]`:
//!   holds a session
//!   (SY-42: parked on something Switchyard can't see) in the app's store (the release build's
//!   data dir unless `--data-dir`), or clears its hold with `--clear`; the running app shows it
//!   within about 2 s (it watches the store's `data_version`). `--self` is the Claude Code session
//!   this command runs in, found through its parent processes and their live files
//!   (`claude_code::session_of_ancestor`, under `claude_dir` from that data dir's `config.json`);
//!   (`config.json` as it is, legacy keys read as the app migrates them). A session is
//!   `provider:id`; a bare id names the one session the store knows under it, and is refused
//!   when several providers have it. It must be one the store knows (indexed, or with meta). Holding is a fresh hold (it
//!   clears once the session gets a prompt after it); a note is cut to 200 characters, and
//!   without `--note` a held session keeps its note. It prints `held <id>`, `cleared <id>` or
//!   `not held <id>` (a clear with no hold, which writes nothing) and exits 0; errors go to stderr: 3 when the store is busy or locked, 4 for `--self` with no
//!   Claude Code session among the parents, 5 for an id the store doesn't know, 6 for a bare id
//!   several providers have (2 is clap's,
//!   for a usage error), 1 for a config file `--self` can't use and other store problems (no
//!   store there, one that can't be opened or is newer; one it can't open or write for want of
//!   access adds that the store is in the app's data dir, which a sandboxed command can't
//!   write). Opening the store brings it up to this build's schema, as the app does.
//!
//! - `switchyard plugin (list | approve <id> [--hash <hash>] | revoke <id> | test <dir> --fixtures <dir> |
//!   shadow <dir> --of <provider>)`: provider plugins (`plugin.rs`).
//!
//! `--once` reads with the default config (spec §3 Config file; `~/.claude`, `~/Projects`, the
//! Claude desktop data dirs): it is the oracle diff harness, which compares with ccsessiond.

mod plugin;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use switchyard_core::classify::{
    CLASSES_MIGRATED_FILE, ClassFlips, MigrationPlan, MigrationRun, apply_migration,
    migration_plan, migration_runs, record_migration_run, utc_time,
};
use switchyard_core::constants::HOLD_NOTE_MAX;
use switchyard_core::engine::{Engine, Snapshot};
use switchyard_core::model::config_migrate::{migrate_legacy, pre_plugins_file};
use switchyard_core::model::{
    CONFIG_FILE, Config, Paths, app_data_dir, dev_app_data_dir, parse_session_ref,
    project_classes_file, read_config, read_project_classes, session_ref,
};
use switchyard_core::platform::{Platform, native};
use switchyard_core::providers::agy::Agy;
use switchyard_core::providers::claude_code::{self, ClaudeCode, session_of_ancestor};
use switchyard_core::providers::opencode::Opencode;
use switchyard_core::providers::{Scan, SessionProvider};
use switchyard_core::store::{
    DB_FILE, PLUGINS_BACKUP, Store, StoreError, read_class_overrides, read_plugins_report,
};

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

    /// Read with the provider plugin in DIR in place of the built-in reader for its agent (with
    /// --once): `scripts/diff-ccsessiond.sh --reader ts` (SY-44.6). Not for everyday use.
    #[arg(long, requires = "once", value_name = "DIR", hide = true)]
    plugin_reader: Option<PathBuf>,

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
    /// The shared project-classes file (~/.config/project-classes.json).
    Classes {
        #[command(subcommand)]
        command: ClassesCommand,
    },
    /// Hold a session that waits on something Switchyard can't see, or clear its hold. The hold
    /// clears once the session gets a new prompt.
    Hold(HoldArgs),
    /// Provider plugins: list, approve, revoke, test against fixtures, shadow a Rust provider.
    Plugin {
        #[command(subcommand)]
        command: plugin::PluginCommand,
    },
}

#[derive(Debug, clap::Args)]
struct HoldArgs {
    /// The session: `provider:id`, or its id alone when only one provider has it.
    #[arg(required_unless_present = "self_", conflicts_with = "self_")]
    id: Option<String>,
    /// The Claude Code session this command runs in (found through its parent processes).
    #[arg(long = "self", id = "self_")]
    self_: bool,
    /// What the session waits on, shown on its tile (replaces the hold's note).
    #[arg(long, value_name = "TEXT", conflicts_with = "clear")]
    note: Option<String>,
    /// Clear the hold instead.
    #[arg(long)]
    clear: bool,
    /// The app data dir whose store to write (default: the release app's).
    #[arg(long, value_name = "DIR")]
    data_dir: Option<PathBuf>,
}

/// `hold`'s exit codes besides 0 and 1 (clap's usage errors are 2).
const HOLD_BUSY: u8 = 3;
const HOLD_NO_CLAUDE: u8 = 4;
const HOLD_UNKNOWN: u8 = 5;
const HOLD_AMBIGUOUS: u8 = 6;

#[derive(Debug, Subcommand)]
enum ClassesCommand {
    /// Move the app's stored per-project flips and config.json's work_repos into the shared file:
    /// counts only, unless --apply.
    Migrate {
        /// Add the missing work keys to the file (atomically; nothing is removed), and record the
        /// run in the data dir.
        #[arg(long)]
        apply: bool,
        /// Apply although an earlier --apply is recorded.
        #[arg(long, requires = "apply")]
        again: bool,
        /// The app data dir whose store and config.json to read (default: the release app's).
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let Some(paths) = Paths::from_env() else {
        eprintln!("switchyard: HOME is not set");
        return ExitCode::FAILURE;
    };
    let mut out = io::stdout().lock();
    match run(&cli, &paths, &mut out).and_then(|code| out.flush().map(|()| code)) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(code) => ExitCode::from(code),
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

/// Run the command; Ok is its exit code: 1 when it ran and found problems (doctor), `hold`'s own
/// codes.
fn run(cli: &Cli, paths: &Paths, out: &mut impl Write) -> io::Result<u8> {
    let code = |ok: bool| u8::from(!ok);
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
            doctor(&files, paths, out).map(code)
        }
        Some(Command::Classes {
            command:
                ClassesCommand::Migrate {
                    apply,
                    again,
                    data_dir,
                },
        }) => {
            let dir = data_dir.clone().unwrap_or_else(|| app_data_dir(paths));
            migrate(&dir, *apply, *again, paths, out).map(code)
        }
        Some(Command::Hold(args)) => hold(
            args,
            paths,
            &native(),
            std::os::unix::process::parent_id(),
            out,
            &mut io::stderr().lock(),
        ),
        Some(Command::Plugin { command }) => {
            plugin::run(command, paths, out, &mut io::stderr().lock())
        }
        None if cli.once => {
            let cfg = &Config::defaults(paths);
            let mut loaded = None;
            let mut engine = match &cli.plugin_reader {
                None => Engine::new(cfg, native()),
                Some(dir) => {
                    let who = "switchyard --plugin-reader";
                    let Some(l) = plugin::load(dir, cfg, who, &mut io::stderr().lock())? else {
                        return Ok(2);
                    };
                    let plugin::Loaded {
                        host,
                        mut provider,
                        cache,
                    } = l;
                    // It replaces a built-in reader that is on: anything else would print the
                    // other readers' rows as if the plugin had read them.
                    let id = provider.provider();
                    let built_in = switchyard_core::providers::registry::manifest(id)
                        .is_some_and(|m| !m.is_plugin());
                    if !built_in || !switchyard_core::providers::registry::enabled(cfg, id) {
                        host.shutdown();
                        let _ = std::fs::remove_dir_all(&cache);
                        eprintln!(
                            "{who}: {} replaces no built-in reader that is on",
                            id.as_str()
                        );
                        return Ok(2);
                    }
                    // Wait out the Worker's first load rather than fail the first live read.
                    provider.load_wait = switchyard_core::plugins::host::INIT_DEADLINE * 2;
                    loaded = Some((host, cache));
                    Engine::replacing(cfg, native(), Box::new(provider))
                }
            };
            let primed = engine.prime(Instant::now());
            let indexed = if cli.prime_only {
                Ok(false)
            } else {
                engine.index_now(Instant::now())
            };
            let errors = engine.errors();
            let snapshot = if cli.prime_only {
                primed
            } else {
                engine.snapshot()
            };
            if let Some((host, cache)) = loaded {
                host.shutdown();
                let _ = std::fs::remove_dir_all(cache);
            }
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
            once(&snapshot, cli.json, out).map(|()| 0)
        }
        // Unreachable through the parser (arg_required_else_help), kept for completeness.
        None => Ok(0),
    }
}

/// `switchyard hold` (see the module docs): `ppid` is where `--self` starts looking, the
/// command's parent. Returns the exit code.
fn hold(
    args: &HoldArgs,
    paths: &Paths,
    platform: &dyn Platform,
    ppid: u32,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    let dir = args.data_dir.clone().unwrap_or_else(|| app_data_dir(paths));
    let id = match &args.id {
        Some(id) => id.clone(),
        None => {
            // config.json's claude_dir (the defaults when there is none).
            let file = dir.join(CONFIG_FILE);
            let cfg = match read_config(&file, paths) {
                Ok(cfg) => cfg,
                Err(problems) => {
                    writeln!(
                        err,
                        "switchyard hold: can't use the config file {}: {} (switchyard doctor \
                         checks it)",
                        file.display(),
                        problems.join("; ")
                    )?;
                    return Ok(1);
                }
            };
            let sessions = cfg.claude_dir.join("sessions");
            let Some(id) = session_of_ancestor(&sessions, platform, ppid) else {
                writeln!(
                    err,
                    "switchyard hold: no running Claude Code session among this command's parent \
                     processes (no live file for them in {}); pass the session id instead",
                    sessions.display()
                )?;
                return Ok(HOLD_NO_CLAUDE);
            };
            id
        }
    };
    let db = dir.join(DB_FILE);
    if !db.is_file() {
        writeln!(
            err,
            "switchyard hold: no Switchyard store at {} (the app makes it on its first start; \
             --data-dir picks another build's)",
            db.display()
        )?;
        return Ok(1);
    }
    let store = match Store::open(&db) {
        Ok(store) => store,
        Err(e) => return hold_failed(err, &db, &e),
    };
    // An id from a live file is the session's own; one typed in must be known, and a bare one
    // must name one provider's session.
    let reference = if args.id.is_some() {
        let (provider, bare) = match parse_session_ref(&id) {
            Some((p, rest)) => (Some(p), rest),
            None => (None, id.as_str()),
        };
        let (known, unplaced) = match store.session_providers(bare) {
            Ok(k) => k,
            Err(e) => return hold_failed(err, &db, &e),
        };
        match provider {
            Some(p) if known.contains(&p) => id.clone(),
            None if known.len() == 1 => session_ref(known[0], bare),
            // A bare ref the app hasn't placed yet (its session not indexed since the upgrade).
            None if known.is_empty() && unplaced => id.clone(),
            None if known.len() > 1 => {
                let refs: Vec<String> = known.iter().map(|p| session_ref(*p, bare)).collect();
                writeln!(
                    err,
                    "switchyard hold: several providers have a session {bare}; name one: {}",
                    refs.join(", ")
                )?;
                return Ok(HOLD_AMBIGUOUS);
            }
            _ => {
                writeln!(
                    err,
                    "switchyard hold: the store at {} knows no session {id} (the app indexes a \
                     session once it sees it)",
                    db.display()
                )?;
                return Ok(HOLD_UNKNOWN);
            }
        }
    } else {
        // The Claude Code session's own.
        session_ref(claude_code::ID, &id)
    };
    let now = now_ms();
    let written = if args.clear {
        store.clear_hold(&reference, now).map(|m| m.is_some())
    } else {
        if let Some(n) = &args.note
            && n.trim().chars().count() > HOLD_NOTE_MAX
        {
            writeln!(
                err,
                "switchyard hold: the note is cut to its first {HOLD_NOTE_MAX} characters"
            )?;
        }
        store
            .set_hold(&reference, args.note.as_deref(), now)
            .map(|_| true)
    };
    match written {
        Ok(written) => {
            let done = match (args.clear, written) {
                (false, _) => "held",
                (true, true) => "cleared",
                // Not held: nothing written.
                (true, false) => "not held",
            };
            writeln!(out, "{done} {id}")?;
            Ok(0)
        }
        Err(e) => hold_failed(err, &db, &e),
    }
}

/// A store error in `hold`, printed: 3 when the store is busy or locked, else 1.
fn hold_failed(err: &mut impl Write, db: &Path, e: &StoreError) -> io::Result<u8> {
    if e.is_busy() {
        writeln!(
            err,
            "switchyard hold: the store at {} is busy (locked by another process); try again",
            db.display()
        )?;
        return Ok(HOLD_BUSY);
    }
    writeln!(
        err,
        "switchyard hold: the store at {} can't be used: {e}",
        db.display()
    )?;
    if e.is_access() {
        let dir = db.parent().unwrap_or(db);
        writeln!(
            err,
            "switchyard hold: the store is in the app's data dir, {}; a sandboxed command (an \
             agent's Bash tool) can't write there: run it outside the sandbox, or allow that dir",
            dir.display()
        )?;
    }
    Ok(1)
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
/// when it has problems or none does), named. The stored class flips are read from the same
/// build's data dir (the release app's unless that file is the dev build's). False when a config
/// file has problems.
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
    let dev = dev_app_data_dir(paths);
    let data = match &used {
        Some((file, ..)) if file.parent() == Some(dev.as_path()) => dev,
        _ => app_data_dir(paths),
    };
    let release = data == app_data_dir(paths);
    let file = used.as_ref().map(|(f, ..)| f.to_path_buf());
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
    all_ok &= check_classes(&project_classes_file(paths), &cfg, &data, release, out)?;
    plugins_moved(file.as_deref(), &data, out)?;
    providers(&cfg, out)?;
    watching(&cfg, &data, out)?;
    plugin::doctor(&cfg, &data, out)?;
    Ok(all_ok)
}

/// How the readers are indexed (SY-44.11): whether each built-in reader's folders can be watched
/// now, and what the app last wrote (its plugin readers too). A reader that can't be watched
/// indexes every 2 s instead; never a failure of doctor's.
fn watching(cfg: &Config, data: &Path, out: &mut impl Write) -> io::Result<()> {
    use switchyard_core::platform::watch::usable;
    let readers: [Box<dyn SessionProvider>; 3] = [
        Box::new(ClaudeCode::new(cfg)),
        Box::new(Opencode::new(cfg)),
        Box::new(Agy::new(cfg)),
    ];
    for p in readers {
        let name = p.provider().as_str();
        let roots = p.watch_roots().unwrap_or_default();
        let refused: Vec<String> = roots.iter().filter_map(|r| usable(r).err()).collect();
        let n = roots.len() - refused.len();
        if refused.is_empty() {
            writeln!(
                out,
                "index {name}: on change, {n} folder{} can be watched",
                if n == 1 { "" } else { "s" }
            )?;
        } else {
            writeln!(
                out,
                "index {name}: {n} of {} folders can be watched; {}",
                roots.len(),
                refused.join("; ")
            )?;
        }
    }
    let file = data.join(switchyard_core::engine::WATCH_FILE);
    let Some(status) = switchyard_core::engine::WatchStatus::read(&file) else {
        return writeln!(
            out,
            "index: no status from the app yet ({})",
            file.display()
        );
    };
    for r in &status.readers {
        let mut line = match (r.state.as_str(), &r.why) {
            ("watching", _) => format!(
                "watching {} folders, a fallback index every {} s",
                r.folders, status.fallback_secs
            ),
            (_, Some(why)) => format!("polling every {} s: {why}", status.poll_secs),
            (state, None) => state.to_owned(),
        };
        if !r.missing.is_empty() {
            line.push_str(&format!(
                "; not there yet (looked for every {} s): {}",
                status.poll_secs,
                r.missing.join(", ")
            ));
        }
        writeln!(out, "index {} in the app: {line}", r.reader)?;
    }
    Ok(())
}

/// What the move to plugins (P1) did, counts and paths only: the config file's legacy keys still
/// to move (the app moves them; read as plugin settings meanwhile), the backups kept from before,
/// and how the store's session meta was rekeyed by provider. Nothing when nothing moved.
fn plugins_moved(file: Option<&Path>, data: &Path, out: &mut impl Write) -> io::Result<()> {
    if let Some(file) = file {
        let raw = std::fs::read_to_string(file).ok();
        let map = raw.and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok());
        if let Some(serde_json::Value::Object(mut map)) = map {
            let moved = migrate_legacy(&mut map);
            if !moved.is_empty() {
                writeln!(
                    out,
                    "plugins: {} has keys from before plugins, read as plugin settings (the app \
                     moves them into the file when it next starts):",
                    file.display()
                )?;
                for m in moved {
                    writeln!(out, "  - {m}")?;
                }
            }
        }
        let kept = pre_plugins_file(file);
        if kept.exists() {
            writeln!(
                out,
                "plugins: the config file from before plugins is kept in {}",
                kept.display()
            )?;
        }
    }
    let db = data.join(DB_FILE);
    let mut kept = db.as_os_str().to_owned();
    kept.push(format!(".{PLUGINS_BACKUP}"));
    let kept = PathBuf::from(kept);
    if kept.exists() {
        writeln!(
            out,
            "plugins: the store from before plugins is kept in {}",
            kept.display()
        )?;
    }
    match read_plugins_report(&db) {
        Ok(Some(r)) => writeln!(
            out,
            "plugins: session pins, holds and notes keyed by agent: {} moved, {} copied to \
             several agents with the same session id, {} kept as they were (no indexed session \
             had the id; placed when one shows up)",
            r.moved, r.copied, r.bare
        )?,
        Ok(None) => {}
        Err(e) => writeln!(
            out,
            "plugins: the store's migration report can't be read ({e})"
        )?,
    }
    Ok(())
}

/// Print the shared project-classes file's check: not found (`config.json`'s rules and the
/// per-project flips classify), ok with counts, or each problem. The flips and the migration
/// record are read from `data` (the release app's data dir when `release`). False when it has
/// problems.
fn check_classes(
    file: &Path,
    cfg: &Config,
    data: &Path,
    release: bool,
    out: &mut impl Write,
) -> io::Result<bool> {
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
            // A warning, not a problem: the file decides; the old rules are only unmoved. Once
            // the owner has moved them, a note instead (what is left was left on purpose).
            if let Some(when) = last_run(data) {
                writeln!(
                    out,
                    "  - note: `switchyard classes migrate --apply` ran on {when} (for {})",
                    data.display()
                )?;
                deprecated_note(cfg, out)?;
                return Ok(true);
            }
            let db = data.join(DB_FILE);
            let flips = if db.exists() {
                match read_class_overrides(&db) {
                    Ok(f) => f,
                    Err(e) => {
                        writeln!(
                            out,
                            "  - warning: the app's stored class flips can't be read ({e})"
                        )?;
                        ClassFlips::new()
                    }
                }
            } else {
                ClassFlips::new()
            };
            let plan = migration_plan(&rules, &cfg.work_repos, &flips);
            if !plan.add.is_empty() {
                let arg = if release {
                    String::new()
                } else {
                    format!(" --data-dir {}", data.display())
                };
                writeln!(
                    out,
                    "  - warning: {} stored work flips and {} work_repos entries were work but \
                     this file makes them personal (flips read from {}); `switchyard classes \
                     migrate{arg}` shows the move, `--apply` adds them",
                    plan.from_flips,
                    plan.from_repos,
                    db.display()
                )?;
            }
            deprecated_note(cfg, out)?;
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

/// Doctor's note that `work_repos` is set but not used while the shared file exists.
fn deprecated_note(cfg: &Config, out: &mut impl Write) -> io::Result<()> {
    if cfg.work_repos.is_empty() {
        return Ok(());
    }
    writeln!(
        out,
        "  - note: work_repos in config.json is deprecated and not used while this file exists"
    )
}

/// When `classes migrate --apply` last ran for the data dir `dir`, as a UTC time; `None` when it
/// never did. A record that can't be read counts as a run at an unknown time.
fn last_run(dir: &Path) -> Option<String> {
    match migration_runs(dir) {
        Ok(None) => None,
        Ok(Some(runs)) => Some(
            runs.last()
                .map_or_else(|| "an unknown date".to_owned(), |run| utc_time(run.at)),
        ),
        Err(e) => Some(format!("an unknown date (its record can't be read: {e})")),
    }
}

/// `switchyard classes migrate`: the plan for the store and `config.json` in `dir` and the shared
/// file, as counts; with `apply`, the missing work keys added and the run recorded in `dir`
/// (refused when a run is recorded there already, unless `again`). False when it refused.
fn migrate(
    dir: &Path,
    apply: bool,
    again: bool,
    paths: &Paths,
    out: &mut impl Write,
) -> io::Result<bool> {
    let file = project_classes_file(paths);
    let ran = last_run(dir);
    if let (Some(when), true, false) = (&ran, apply, again) {
        let why = format!(
            "it already ran on {when} (recorded in {}); run with --again to apply once more",
            dir.join(CLASSES_MIGRATED_FILE).display()
        );
        return refuse(out, why);
    }
    let rules = match read_project_classes(&file) {
        Ok(Some(rules)) => rules,
        Ok(None) => return refuse(out, format!("{} not found", file.display())),
        Err(p) => {
            let why = format!("{} has problems: {}", file.display(), p.join("; "));
            return refuse(out, why);
        }
    };
    let config = dir.join(CONFIG_FILE);
    let cfg = match read_config(&config, paths) {
        Ok(cfg) => cfg,
        Err(p) => {
            // Counts only: config problems can quote its entries.
            let (n, s) = (p.len(), if p.len() == 1 { "" } else { "s" });
            let why = format!(
                "{} has {n} problem{s} (`switchyard doctor --config {}` names them)",
                config.display(),
                config.display()
            );
            return refuse(out, why);
        }
    };
    let db = dir.join(DB_FILE);
    let flips = match read_class_overrides(&db) {
        Ok(flips) => flips,
        Err(e) => {
            return refuse(
                out,
                format!("the store {} can't be read: {e}", db.display()),
            );
        }
    };
    let plan = migration_plan(&rules, &cfg.work_repos, &flips);
    writeln!(out, "project classes: {}", file.display())?;
    writeln!(out, "  from {}", dir.display())?;
    print_plan(&plan, out)?;
    if !apply {
        if let Some(when) = ran {
            writeln!(out, "the move already ran on {when}; --apply needs --again")?;
        } else if !plan.add.is_empty() {
            writeln!(out, "run again with --apply to add them")?;
        }
        return Ok(true);
    }
    let (plan, added) = match apply_migration(&file, &cfg.work_repos, &flips) {
        Ok(done) => done,
        Err(e) => return refuse(out, e.to_string()),
    };
    writeln!(out, "added {} work keys", added.len())?;
    let run = MigrationRun {
        at: now_ms(),
        planned: plan.add.len(),
        from_flips: plan.from_flips,
        from_repos: plan.from_repos,
        added,
    };
    if let Err(e) = record_migration_run(dir, run) {
        writeln!(
            out,
            "classes migrate: the run couldn't be recorded in {}: {e}; a later --apply won't know \
             it ran",
            dir.join(CLASSES_MIGRATED_FILE).display()
        )?;
        return Ok(false);
    }
    Ok(true)
}

/// Print why `classes migrate` refused, saying once that nothing was written. Always false.
fn refuse(out: &mut impl Write, why: String) -> io::Result<bool> {
    if why.ends_with("nothing was written") {
        writeln!(out, "classes migrate: {why}")?;
    } else {
        writeln!(out, "classes migrate: {why}; nothing was written")?;
    }
    Ok(false)
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

/// The plan as counts (the keys are the owner's).
fn print_plan(plan: &MigrationPlan, out: &mut impl Write) -> io::Result<()> {
    writeln!(
        out,
        "  {} work keys to add: {} from stored work flips, {} from work_repos",
        plan.add.len(),
        plan.from_flips,
        plan.from_repos
    )?;
    writeln!(
        out,
        "  {} personal flips the file makes work (left as the file says)",
        plan.left
    )?;
    writeln!(
        out,
        "  {} work_repos entries a personal flip made personal (not added)",
        plan.overridden
    )?;
    writeln!(
        out,
        "  {} keys skipped (not valid project keys)",
        plan.skipped
    )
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
    use switchyard_core::model::{Class, MetaKind};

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
        let ok = run(&parse(args).unwrap(), paths, &mut buf).unwrap() == 0;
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
        let c = parse(&["--once", "--json", "--plugin-reader", "dir"]).unwrap();
        assert_eq!(c.plugin_reader.as_deref(), Some(Path::new("dir")));
        assert!(parse(&["--plugin-reader", "dir"]).is_err());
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
    fn parses_hold() {
        let hold = |args: &[&str]| match parse(args).map(|c| c.command) {
            Ok(Some(Command::Hold(h))) => Some(h),
            _ => None,
        };
        let h = hold(&["hold", "s1"]).unwrap();
        assert_eq!(h.id.as_deref(), Some("s1"));
        assert!(!h.self_ && !h.clear && h.note.is_none() && h.data_dir.is_none());
        let h = hold(&["hold", "--self", "--note", "a reply", "--data-dir", "/d"]).unwrap();
        assert!(h.self_ && h.id.is_none());
        assert_eq!(h.note.as_deref(), Some("a reply"));
        assert_eq!(h.data_dir.as_deref(), Some(Path::new("/d")));
        assert!(hold(&["hold", "--self", "--clear"]).unwrap().clear);
        // An id or --self, not both; no note with --clear. A usage error exits 2 (clap's), a code
        // none of hold's own share.
        for bad in [
            &["hold"][..],
            &["hold", "s1", "--self"],
            &["hold", "s1", "--clear", "--note", "x"],
        ] {
            assert_eq!(parse(bad).unwrap_err().exit_code(), 2, "{bad:?}");
        }
        assert_eq!((HOLD_BUSY, HOLD_NO_CLAUDE, HOLD_UNKNOWN), (3, 4, 5));
    }

    /// `hold` in `paths`'s home with `args`, the parents in `procs` from `ppid`: stdout, stderr
    /// and the exit code.
    fn hold_with(args: &[&str], paths: &Paths, procs: &Procs, ppid: u32) -> (String, String, u8) {
        let Some(Command::Hold(h)) = parse(args).unwrap().command else {
            panic!("not hold: {args:?}")
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let code = hold(&h, paths, procs, ppid, &mut out, &mut err).unwrap();
        let text = |b: Vec<u8>| String::from_utf8(b).unwrap();
        (text(out), text(err), code)
    }

    /// What a successful `hold` gives: `line` on stdout, nothing on stderr, exit 0.
    fn done(line: &str) -> (String, String, u8) {
        (format!("{line}\n"), String::new(), 0)
    }

    /// A process table: each running pid's parent.
    struct Procs(std::collections::HashMap<u32, u32>);

    impl Platform for Procs {
        fn is_alive(&self, pid: u32) -> bool {
            self.0.contains_key(&pid)
        }
        fn start_time(&self, _pid: u32) -> Option<switchyard_core::platform::ProcStart> {
            None
        }
        fn process_table(&self) -> Option<Vec<switchyard_core::platform::ProcInfo>> {
            None
        }
        fn parent_pid(&self, pid: u32) -> Option<u32> {
            self.0.get(&pid).copied()
        }
        fn arguments(&self, _pid: u32) -> Option<Vec<String>> {
            None
        }
        fn exe(&self, _pid: u32) -> Option<switchyard_core::platform::ProcPath> {
            None
        }
        fn cwd(&self, _pid: u32) -> Option<switchyard_core::platform::ProcPath> {
            None
        }
        fn open_files(&self, _pid: u32) -> Option<Vec<PathBuf>> {
            None
        }
    }

    #[test]
    fn hold_sets_and_clears_a_known_sessions_hold() {
        let home = home_with_a_transcript("hold");
        let paths = paths_at(&home.0);
        let data = home.0.join("data");
        let dir = data.to_str().unwrap();
        let none = Procs(Default::default());
        // No store there: refused, none made.
        let (out, text, code) = hold_with(&["hold", "s1", "--data-dir", dir], &paths, &none, 9);
        assert_eq!((out.as_str(), code), ("", 1), "{text}");
        assert!(text.contains("no Switchyard store at"), "{text}");
        assert!(!data.join(DB_FILE).exists());
        let store = Store::open(&data.join(DB_FILE)).unwrap();
        // An id the store doesn't know.
        let (out, text, code) = hold_with(&["hold", "s-nope", "--data-dir", dir], &paths, &none, 9);
        assert_eq!((out.as_str(), code), ("", HOLD_UNKNOWN), "{text}");
        assert!(text.contains("knows no session s-nope"), "{text}");
        assert_eq!(
            store.meta(MetaKind::Session, "s-nope").unwrap(),
            None,
            "nothing written"
        );
        // A known one (it has meta): held with a note, then cleared.
        store
            .update_meta(MetaKind::Session, "s1", 1, |m| m.pinned = true)
            .unwrap();
        let args = ["hold", "s1", "--note", "the review", "--data-dir", dir];
        assert_eq!(hold_with(&args, &paths, &none, 9), done("held s1"));
        let m = store.meta(MetaKind::Session, "s1").unwrap().unwrap();
        assert!(m.held_at.is_some() && m.pinned);
        assert_eq!(m.hold_note.as_deref(), Some("the review"));
        let clear = ["hold", "s1", "--clear", "--data-dir", dir];
        assert_eq!(hold_with(&clear, &paths, &none, 9), done("cleared s1"));
        let m = store.meta(MetaKind::Session, "s1").unwrap().unwrap();
        assert_eq!((m.held_at, m.hold_note.as_deref()), (None, None));
        // Cleared again: not held, nothing written.
        assert_eq!(hold_with(&clear, &paths, &none, 9), done("not held s1"));
        assert_eq!(store.meta(MetaKind::Session, "s1").unwrap().unwrap(), m);
        // A note past its maximum is cut, and says so.
        let long = "n".repeat(HOLD_NOTE_MAX + 1);
        let args = ["hold", "s1", "--note", long.as_str(), "--data-dir", dir];
        let (out, text, code) = hold_with(&args, &paths, &none, 9);
        assert_eq!((out.as_str(), code), ("held s1\n", 0));
        assert!(text.contains("cut to its first 200 characters"), "{text}");
        let m = store.meta(MetaKind::Session, "s1").unwrap().unwrap();
        assert_eq!(m.hold_note.unwrap().len(), HOLD_NOTE_MAX);
        // Through `run`, as main calls it.
        let (text, ok) = run_with(&["hold", "s1", "--data-dir", dir], &paths);
        assert!(ok && text == "held s1\n", "{text}");
    }

    #[test]
    fn hold_self_finds_the_claude_session_among_the_parents() {
        let home = home_with_a_transcript("hold-self");
        let paths = paths_at(&home.0);
        let data = home.0.join("data");
        let dir = data.to_str().unwrap();
        let store = Store::open(&data.join(DB_FILE)).unwrap();
        // switchyard (ppid 300) <- zsh (300) <- claude (200) <- terminal (100) <- launchd (1).
        let procs = Procs([(300, 200), (200, 100), (100, 1), (1, 0)].into());
        let args = [
            "hold",
            "--self",
            "--note",
            "waiting on a person",
            "--data-dir",
            dir,
        ];
        let (out, text, code) = hold_with(&args, &paths, &procs, 300);
        assert_eq!((out.as_str(), code), ("", HOLD_NO_CLAUDE), "{text}");
        assert!(
            text.contains("no running Claude Code session among"),
            "{text}"
        );
        let sessions = home.0.join(".claude/sessions");
        std::fs::create_dir_all(&sessions).unwrap();
        std::fs::write(
            sessions.join("200.json"),
            r#"{"pid": 200, "sessionId": "s-live-new", "status": "busy"}"#,
        )
        .unwrap();
        // The live file's id, though the index doesn't have it yet.
        assert_eq!(
            hold_with(&args, &paths, &procs, 300),
            done("held s-live-new")
        );
        let m = store
            .meta(MetaKind::Session, "claude_code:s-live-new")
            .unwrap()
            .unwrap();
        assert_eq!(m.hold_note.as_deref(), Some("waiting on a person"));
        // Its process gone: no Claude ancestor any more.
        let gone = Procs([(300, 200), (100, 1)].into());
        let clear = ["hold", "--self", "--clear", "--data-dir", dir];
        assert_eq!(hold_with(&clear, &paths, &gone, 300).2, HOLD_NO_CLAUDE);
        assert_eq!(
            hold_with(&clear, &paths, &procs, 300),
            done("cleared s-live-new")
        );
        // claude_dir comes from the data dir's config.json.
        let other = home.0.join("other-claude");
        std::fs::create_dir_all(other.join("sessions")).unwrap();
        std::fs::rename(sessions.join("200.json"), other.join("sessions/200.json")).unwrap();
        assert_eq!(hold_with(&args, &paths, &procs, 300).2, HOLD_NO_CLAUDE);
        // A config.json it can't use: a config error, not "no Claude session".
        std::fs::write(data.join(CONFIG_FILE), "{ not json").unwrap();
        let (out, text, code) = hold_with(&args, &paths, &procs, 300);
        assert_eq!((out.as_str(), code), ("", 1), "{text}");
        assert!(text.contains("can't use the config file"), "{text}");
        // A legacy config.json (from before plugins): read as migrated, never written.
        let config = serde_json::json!({ "claude_dir": other }).to_string();
        std::fs::write(data.join(CONFIG_FILE), &config).unwrap();
        assert_eq!(hold_with(&args, &paths, &procs, 300).2, 0);
        assert_eq!(
            std::fs::read_to_string(data.join(CONFIG_FILE)).unwrap(),
            config
        );
        assert!(!data.join("config.json.pre-plugins").exists());
    }

    #[test]
    fn hold_takes_provider_and_id_and_refuses_a_bare_id_several_providers_have() {
        let home = home_with_a_transcript("hold-refs");
        let paths = paths_at(&home.0);
        let data = home.0.join("data");
        let dir = data.to_str().unwrap();
        let none = Procs(Default::default());
        let store = Store::open(&data.join(DB_FILE)).unwrap();
        for r in ["opencode:s2", "agy:s2", "agy:s3"] {
            store
                .update_meta(MetaKind::Session, r, 1, |m| m.pinned = true)
                .unwrap();
        }
        let (out, text, code) = hold_with(&["hold", "s2", "--data-dir", dir], &paths, &none, 9);
        assert_eq!((out.as_str(), code), ("", HOLD_AMBIGUOUS), "{text}");
        assert!(text.contains("opencode:s2, agy:s2"), "{text}");
        let args = ["hold", "agy:s2", "--data-dir", dir];
        assert_eq!(hold_with(&args, &paths, &none, 9), done("held agy:s2"));
        let held = |r: &str| store.meta(MetaKind::Session, r).unwrap().unwrap().held_at;
        assert!(held("agy:s2").is_some());
        assert_eq!(held("opencode:s2"), None);
        // Bare, with one provider: that one's.
        let args = ["hold", "s3", "--data-dir", dir];
        assert_eq!(hold_with(&args, &paths, &none, 9), done("held s3"));
        assert!(held("agy:s3").is_some());
        // A provider that doesn't have it.
        let args = ["hold", "claude_code:s3", "--data-dir", dir];
        assert_eq!(hold_with(&args, &paths, &none, 9).2, HOLD_UNKNOWN);
    }

    #[test]
    fn hold_names_the_data_dir_when_the_store_cant_be_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let home = home_with_a_transcript("hold-readonly");
        let paths = paths_at(&home.0);
        let data = home.0.join("data");
        let db = data.join(DB_FILE);
        Store::open(&db)
            .unwrap()
            .update_meta(MetaKind::Session, "s1", 1, |m| m.done = true)
            .unwrap();
        let mode = |p: &Path, m: u32| {
            std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap()
        };
        // As a sandbox that doesn't allow the data dir: nothing there can be written.
        for f in std::fs::read_dir(&data).unwrap() {
            mode(&f.unwrap().path(), 0o444);
        }
        mode(&data, 0o555);
        let args = ["hold", "s1", "--data-dir", data.to_str().unwrap()];
        let (out, text, code) = hold_with(&args, &paths, &Procs(Default::default()), 9);
        mode(&data, 0o755);
        for f in std::fs::read_dir(&data).unwrap() {
            mode(&f.unwrap().path(), 0o644);
        }
        assert_eq!((out.as_str(), code), ("", 1), "{text}");
        assert!(text.contains("can't be used"), "{text}");
        assert!(
            text.contains(&format!(
                "the store is in the app's data dir, {}",
                data.display()
            )),
            "{text}"
        );
        assert!(text.contains("outside the sandbox"), "{text}");
    }

    #[test]
    fn hold_reports_a_locked_store() {
        let home = home_with_a_transcript("hold-busy");
        let paths = paths_at(&home.0);
        let data = home.0.join("data");
        let db = data.join(DB_FILE);
        let store = Store::open(&db).unwrap();
        store
            .update_meta(MetaKind::Session, "s1", 1, |m| m.done = true)
            .unwrap();
        let lock = rusqlite::Connection::open(&db).unwrap();
        lock.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let args = ["hold", "s1", "--data-dir", data.to_str().unwrap()];
        let (out, text, code) = hold_with(&args, &paths, &Procs(Default::default()), 9);
        assert_eq!((out.as_str(), code), ("", HOLD_BUSY), "{text}");
        assert!(text.contains("is busy"), "{text}");
        lock.execute_batch("ROLLBACK").unwrap();
        assert_eq!(
            store
                .meta(MetaKind::Session, "s1")
                .unwrap()
                .unwrap()
                .held_at,
            None
        );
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
        assert!(text.contains("plugin runtime: "), "{text}");
        assert!(
            text.contains("plugins: no third-party ones (they go in "),
            "{text}"
        );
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
                "project classes: {}: ok (2 work entries, 1 tooling, default personal)\n  - \
                 warning: 0 stored work flips and 1 work_repos entries were work but this file \
                 makes them personal (flips read from {}); `switchyard classes migrate` shows \
                 the move, `--apply` adds them\n  - note: work_repos in config.json is deprecated",
                file.display(),
                app_data_dir(&paths).join(DB_FILE).display()
            )),
            "{text}"
        );
        assert!(
            !text.contains("harbour") && !text.contains("pond"),
            "counts only: {text}"
        );
        // Once the file makes it work: no warning.
        std::fs::write(&config, r#"{"work_repos": ["garden"]}"#).unwrap();
        let (text, ok) = run_with(&["doctor", "--config", config.to_str().unwrap()], &paths);
        assert!(ok && !text.contains("warning"), "{text}");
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

    /// A home with a shared file, and an app data dir holding `config.json` and a store with
    /// `flips`.
    fn home_for_migrate(
        tag: &str,
        classes: &str,
        config: &str,
        flips: &[(&str, Class)],
    ) -> (Home, Paths, PathBuf) {
        let home = home_with_a_transcript(tag);
        let paths = paths_at(&home.0);
        let file = home.0.join(".config/project-classes.json");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, classes).unwrap();
        let data = home.0.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join(CONFIG_FILE), config).unwrap();
        let store = Store::open(&data.join(DB_FILE)).unwrap();
        for (i, (k, c)) in (0..).zip(flips) {
            store.set_class_override(k, Some(*c), i).unwrap();
        }
        (home, paths, data)
    }

    #[test]
    fn classes_migrate_shows_counts_then_applies_once_keeping_each_class() {
        let classes = "{\n  \"_doc\": \"kept\",\n  \"work\": [\"pond\"],\n  \"tooling\": []\n}\n";
        // garden: in work_repos but flipped personal, so it stays personal; toys: work_repos;
        // kite: flipped work; pond: flipped personal, but the file lists it; kit*: not a key.
        let (home, paths, data) = home_for_migrate(
            "migrate",
            classes,
            r#"{"work_repos": ["garden", "toys"]}"#,
            &[
                ("garden", Class::Personal),
                ("kit*", Class::Work),
                ("kite", Class::Work),
                ("pond", Class::Personal),
            ],
        );
        let file = home.0.join(".config/project-classes.json");
        let dir = data.to_str().unwrap();
        let (text, ok) = run_with(&["classes", "migrate", "--data-dir", dir], &paths);
        assert!(ok, "{text}");
        assert!(
            text.contains(
                "  2 work keys to add: 1 from stored work flips, 1 from work_repos\n  1 personal \
                 flips the file makes work (left as the file says)\n  1 work_repos entries a \
                 personal flip made personal (not added)\n  1 keys skipped (not valid project \
                 keys)\nrun again with --apply"
            ),
            "{text}"
        );
        for key in ["garden", "toys", "kite", "pond"] {
            assert!(!text.contains(key), "counts only: {text}");
        }
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            classes,
            "a dry run"
        );
        let apply = ["classes", "migrate", "--apply", "--data-dir", dir];
        let (text, ok) = run_with(&apply, &paths);
        assert!(ok && text.contains("added 2 work keys"), "{text}");
        let after = classes.replace("[\"pond\"]", "[\"pond\", \"toys\", \"kite\"]");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
        // The run is recorded in the data dir, never beside the shared file.
        let runs = migration_runs(&data).unwrap().unwrap();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].added, ["toys", "kite"]);
        assert_eq!(
            (runs[0].planned, runs[0].from_flips, runs[0].from_repos),
            (2, 1, 1)
        );
        assert!(!file.with_file_name(CLASSES_MIGRATED_FILE).exists());
        let when = utc_time(runs[0].at);
        // The owner flips kite back to personal in the file; a second --apply would re-add it,
        // so it is refused, and the dry run says it ran.
        std::fs::write(&file, classes).unwrap();
        let (text, ok) = run_with(&apply, &paths);
        assert!(!ok, "{text}");
        assert!(
            text.contains(&format!("it already ran on {when}"))
                && text.contains("--again")
                && text.ends_with("; nothing was written\n"),
            "{text}"
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), classes);
        let (text, ok) = run_with(&["classes", "migrate", "--data-dir", dir], &paths);
        assert!(ok, "{text}");
        assert!(
            text.contains(&format!(
                "the move already ran on {when}; --apply needs --again"
            )),
            "{text}"
        );
        // --again applies (and is recorded too); --again needs --apply.
        let again = [
            "classes",
            "migrate",
            "--apply",
            "--again",
            "--data-dir",
            dir,
        ];
        let (text, ok) = run_with(&again, &paths);
        assert!(ok && text.contains("added 2 work keys"), "{text}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), after);
        let (text, ok) = run_with(&again, &paths);
        assert!(ok && text.contains("added 0 work keys"), "{text}");
        assert_eq!(migration_runs(&data).unwrap().unwrap().len(), 3);
        assert!(parse(&["classes", "migrate", "--again"]).is_err());
    }

    #[test]
    fn a_refusal_says_once_that_nothing_was_written() {
        let mut buf = Vec::new();
        assert!(!refuse(&mut buf, "x is gone; nothing was written".into()).unwrap());
        assert!(!refuse(&mut buf, "x is broken".into()).unwrap());
        assert_eq!(
            String::from_utf8(buf).unwrap(),
            "classes migrate: x is gone; nothing was written\n\
             classes migrate: x is broken; nothing was written\n"
        );
    }

    #[test]
    fn doctor_reports_what_moved_to_plugins() {
        let (_home, paths, _) = home_for_migrate("doctor-plugins", r#"{"work": []}"#, "{}", &[]);
        let data = app_data_dir(&paths);
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join(CONFIG_FILE), r#"{"agy_dir": "/nowhere/agy"}"#).unwrap();
        let (text, _) = run_with(&["doctor"], &paths);
        let config = data.join(CONFIG_FILE);
        assert!(
            text.contains(&format!(
                "plugins: {} has keys from before plugins, read as plugin settings (the app moves \
                 them into the file when it next starts):\n  - agy_dir → plugins.agy.settings.data_dir\n",
                config.display()
            )),
            "{text}"
        );
        assert!(!text.contains("is kept in"), "{text}");
        // The backups, once taken, are named.
        std::fs::write(data.join("config.json.pre-plugins"), "{}").unwrap();
        std::fs::write(data.join(format!("{DB_FILE}.pre-plugins")), "").unwrap();
        let (text, _) = run_with(&["doctor"], &paths);
        for kept in [
            "config.json.pre-plugins".to_owned(),
            format!("{DB_FILE}.pre-plugins"),
        ] {
            assert!(
                text.contains(&format!(
                    "before plugins is kept in {}\n",
                    data.join(&kept).display()
                )),
                "{text}"
            );
        }
        // A new store has no report.
        assert!(!text.contains("keyed by agent"), "{text}");
    }

    #[test]
    fn doctor_reads_the_store_of_the_build_whose_config_it_used() {
        let classes = r#"{"work": []}"#;
        let (home, paths, _) = home_for_migrate("doctor-dev", classes, "{}", &[]);
        let dev = dev_app_data_dir(&paths);
        std::fs::create_dir_all(&dev).unwrap();
        std::fs::write(dev.join(CONFIG_FILE), r#"{"work_repos": ["pond"]}"#).unwrap();
        Store::open(&dev.join(DB_FILE))
            .unwrap()
            .set_class_override("kite", Some(Class::Work), 1)
            .unwrap();
        let (text, ok) = run_with(&["doctor"], &paths);
        assert!(ok, "{text}");
        assert!(
            text.contains(&format!(
                "warning: 1 stored work flips and 1 work_repos entries were work but this file \
                 makes them personal (flips read from {}); `switchyard classes migrate \
                 --data-dir {}` shows the move",
                dev.join(DB_FILE).display(),
                dev.display()
            )),
            "{text}"
        );
        assert!(!text.contains("kite") && !text.contains("pond"), "{text}");
        // Once the move ran for that build: a note, no warning.
        let dir = dev.to_str().unwrap();
        let (text, ok) = run_with(
            &["classes", "migrate", "--apply", "--data-dir", dir],
            &paths,
        );
        assert!(ok, "{text}");
        std::fs::write(home.0.join(".config/project-classes.json"), classes).unwrap();
        let when = utc_time(migration_runs(&dev).unwrap().unwrap()[0].at);
        let (text, ok) = run_with(&["doctor"], &paths);
        assert!(ok, "{text}");
        assert!(!text.contains("warning"), "{text}");
        assert!(
            text.contains(&format!(
                "  - note: `switchyard classes migrate --apply` ran on {when} (for {})\n",
                dev.display()
            )),
            "{text}"
        );
    }

    #[test]
    fn classes_migrate_refuses_without_a_readable_store_or_a_good_file() {
        let classes = r#"{"work": []}"#;
        let (home, paths, data) =
            home_for_migrate("refuse", classes, r#"{"work_repos": ["toys"]}"#, &[]);
        let file = home.0.join(".config/project-classes.json");
        let dir = data.to_str().unwrap();
        let apply = ["classes", "migrate", "--apply", "--data-dir", dir];
        // The store can't be read: no DB there, then one that isn't a DB.
        std::fs::remove_file(data.join(DB_FILE)).unwrap();
        let (text, ok) = run_with(&apply, &paths);
        assert!(!ok && text.contains("can't be read"), "{text}");
        assert!(!data.join(DB_FILE).exists(), "no store made");
        std::fs::write(data.join(DB_FILE), "not a database").unwrap();
        let (text, ok) = run_with(&apply, &paths);
        assert!(!ok && text.contains("can't be read"), "{text}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), classes);
        // config.json, or the file, has problems; the file is missing.
        Store::open(&{
            std::fs::remove_file(data.join(DB_FILE)).unwrap();
            data.join(DB_FILE)
        })
        .unwrap();
        std::fs::write(
            data.join(CONFIG_FILE),
            r#"{"work_repos": "pond", "default_class": "secret"}"#,
        )
        .unwrap();
        let (text, ok) = run_with(&apply, &paths);
        assert!(
            !ok && text.contains("config.json has 2 problems (`switchyard doctor --config "),
            "{text}"
        );
        assert!(
            !text.contains("pond") && !text.contains("secret"),
            "counts only: {text}"
        );
        std::fs::write(data.join(CONFIG_FILE), "{}").unwrap();
        std::fs::write(&file, r#"{"work": "toys"}"#).unwrap();
        let (text, ok) = run_with(&apply, &paths);
        assert!(
            !ok && text.contains("has problems: `work` must be a list"),
            "{text}"
        );
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"work": "toys"}"#
        );
        std::fs::remove_file(&file).unwrap();
        let (text, ok) = run_with(&apply, &paths);
        assert!(
            !ok && text.contains("not found; nothing was written"),
            "{text}"
        );
        assert!(!file.exists());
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
