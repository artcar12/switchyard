//! `switchyard plugin`: the installed plugins and their approvals, `test` (a plugin against
//! fixture cases) and `shadow` (a plugin reader next to a Rust provider, counts only).
//!
//! - `list`: every plugin folder found (the app's bundled ones and `<data dir>/plugins`), with
//!   its state: ready, needs approval, changed since approval, turned off, a conflict, invalid or
//!   incompatible.
//! - `approve <id> [--hash <hash>]`: what approval grants and the permission hash it would
//!   approve; with `--hash` (that hash, or its first 12 characters or more), records the
//!   approval (its folder and that hash) in the store, refused when the plugin changed since it
//!   was shown. The running app picks it up on its next reload.
//! - `revoke <id>`: drops the approval.
//! - `test <dir> --fixtures <dir>`: runs the plugin against each case and prints every
//!   difference (fixtures are synthetic, so values are shown); exit 1 on any.
//! - `shadow <dir> --of <provider>`: one index scan by the plugin and one by the Rust provider
//!   for the same agent, over this machine's real data: the plugin's rows are compared and
//!   dropped, never shown or stored, and only counts are printed; exit 1 when they differ.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use switchyard_core::model::{
    CONFIG_FILE, Config, Paths, ProviderId, ReaderSide, app_data_dir, read_config,
};
use switchyard_core::plugins::host::{Host, PluginEntry, Runtime};
use switchyard_core::plugins::manifest::PluginManifest;
use switchyard_core::plugins::provider::PluginProvider;
use switchyard_core::plugins::trust::{self, State};
use switchyard_core::plugins::{active, conformance, shadow, shadow_run};
use switchyard_core::providers::{Scan, SessionProvider, registry};
use switchyard_core::store::{DB_FILE, P2_BACKUP, PluginApproval, Store, read_plugin_approvals};

#[derive(Debug, clap::Subcommand)]
pub enum PluginCommand {
    /// Every plugin found, and whether it may load.
    List {
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
    /// Show what approving a plugin grants; with --hash, approve it.
    Approve {
        id: String,
        /// Approve: the permission hash shown (or its first 12 characters or more).
        #[arg(long, value_name = "HASH")]
        hash: Option<String>,
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
    /// Drop a plugin's approval.
    Revoke {
        id: String,
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
    /// Run a plugin against fixture cases and report differences.
    Test {
        dir: PathBuf,
        #[arg(long, value_name = "DIR")]
        fixtures: PathBuf,
    },
    /// Run a plugin reader next to the Rust provider for the same agent; counts only.
    Shadow {
        dir: PathBuf,
        /// The Rust provider it shadows.
        #[arg(long = "of", value_name = "PROVIDER")]
        of: String,
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
    },
}

fn state_text(s: &State) -> String {
    match s {
        State::Ready => "ready".into(),
        State::NeedsApproval => "needs approval".into(),
        State::Changed => "changed since it was approved: needs approval again".into(),
        State::Disabled => "turned off in config.json".into(),
        State::Shadow => {
            "shadow: runs beside the built-in Rust reader, which reads (reader: rust), never shown"
                .into()
        }
        State::Reader => "reader: its rows are served and written to the store".into(),
        State::Conflict(m) => format!("conflict: {m}"),
        State::Invalid(m) => format!("invalid: {m}"),
        State::Incompatible(m) => format!("incompatible: {m}"),
    }
}

struct Ctx {
    dir: PathBuf,
    cfg: Config,
}

fn context(
    data_dir: &Option<PathBuf>,
    paths: &Paths,
    err: &mut impl Write,
) -> io::Result<Option<Ctx>> {
    let dir = data_dir.clone().unwrap_or_else(|| app_data_dir(paths));
    let file = dir.join(CONFIG_FILE);
    match read_config(&file, paths) {
        Ok(cfg) => Ok(Some(Ctx { dir, cfg })),
        Err(problems) => {
            writeln!(
                err,
                "switchyard plugin: can't use the config file {}: {} (switchyard doctor checks it)",
                file.display(),
                problems.join("; ")
            )?;
            Ok(None)
        }
    }
}

fn open_store(dir: &Path, err: &mut impl Write) -> io::Result<Option<Store>> {
    let db = dir.join(DB_FILE);
    if !db.is_file() {
        writeln!(
            err,
            "switchyard plugin: no Switchyard store at {} (the app makes it on its first start)",
            db.display()
        )?;
        return Ok(None);
    }
    match Store::open(&db) {
        Ok(s) => Ok(Some(s)),
        Err(e) => {
            writeln!(err, "switchyard plugin: {}: {e}", db.display())?;
            Ok(None)
        }
    }
}

fn found(ctx: &Ctx, approvals: &[(String, PluginApproval)]) -> Vec<trust::Installed> {
    trust::resolve(
        trust::discover(&active::dirs(Some(ctx.dir.clone()))),
        approvals,
        &ctx.cfg,
    )
}

/// `doctor`'s plugin lines: the runtime, each plugin's state, and the P2 rollback backup. Reads
/// the store without migrating it.
pub fn doctor(cfg: &Config, data: &Path, out: &mut impl Write) -> io::Result<()> {
    match Runtime::find_deno() {
        Some(d) => writeln!(out, "plugin runtime: deno at {}", d.display())?,
        None => writeln!(
            out,
            "plugin runtime: no deno found (SWITCHYARD_DENO, beside the app, target/deno or \
             PATH); plugins can't run"
        )?,
    }
    let db = data.join(DB_FILE);
    let approvals = match read_plugin_approvals(&db) {
        Ok(a) => a,
        Err(e) => {
            writeln!(
                out,
                "plugins: can't read approvals from {}: {e}",
                db.display()
            )?;
            Vec::new()
        }
    };
    let dirs = active::dirs(Some(data.to_path_buf()));
    let all = trust::resolve(trust::discover(&dirs), &approvals, cfg);
    if !all.iter().any(|i| i.origin == trust::Origin::ThirdParty)
        && let Some(d) = &dirs.third_party
    {
        writeln!(
            out,
            "plugins: no third-party ones (they go in {})",
            d.display()
        )?;
    }
    // Which agents the app's plugins read, as the app last recorded it; else this shell's guess.
    let app = active::app_readers(data);
    let deno = Runtime::find_deno().is_some();
    for i in &all {
        let reads = i.reader()
            && match &app {
                Some(list) => list.contains(&i.id),
                None => deno,
            };
        writeln!(out, "plugin {}: {}", i.id, state_text(&i.state))?;
        let id = ProviderId::new(&i.id);
        if i.state == State::Disabled
            && i.origin == trust::Origin::FirstParty
            && let Some(line) = id.and_then(|id| legacy_line(cfg, id))
        {
            writeln!(out, "plugin {}: {line}", i.id)?;
        }
        if i.reader()
            && let Some(id) = id
        {
            writeln!(
                out,
                "plugin {}: {}",
                i.id,
                reader_line(reads, trust::shadow_on(cfg, id), app.is_some())
            )?;
        }
        if let Some(line) = i.manifest.as_ref().and_then(|m| {
            switchyard_core::plugins::serve::doctor_line(cfg, m, i.beside_rust(), reads)
        }) {
            writeln!(out, "plugin {}: {line}", i.id)?;
        }
        let Some(id) = id.filter(|&id| i.shadow() || (reads && trust::shadow_on(cfg, id))) else {
            continue;
        };
        // The side the app compares now: the Rust reader shadowing the plugin while the plugin
        // reads, the other way round under the rollback.
        let side = if i.reader() {
            ReaderSide::Plugin
        } else {
            ReaderSide::Rust
        };
        let file = shadow_run::counts_file(data, id);
        match shadow_run::Counts::read(&file) {
            Some(c) if c.reader() != side => writeln!(
                out,
                "plugin {} shadow: counts are from when {} read (the app starts them again when it next runs)",
                i.id,
                match c.reader() {
                    ReaderSide::Plugin => "the plugin",
                    ReaderSide::Rust => "the Rust reader",
                }
            )?,
            Some(c) if i.hash.as_deref() != Some(c.hash.as_str()) => writeln!(
                out,
                "plugin {} shadow: counts are for an earlier version of the plugin (the app starts them again when it next runs it)",
                i.id
            )?,
            Some(c) => writeln!(out, "plugin {} shadow: {}", i.id, c.summary())?,
            None => writeln!(
                out,
                "plugin {} shadow: no counts yet ({})",
                i.id,
                file.display()
            )?,
        }
        // The other arrangement's counts, kept from before the swap (or a rollback).
        let other = match side {
            ReaderSide::Plugin => ReaderSide::Rust,
            ReaderSide::Rust => ReaderSide::Plugin,
        };
        if let Some(c) = shadow_run::Counts::read(&shadow_run::aside_file(&file, other)) {
            writeln!(
                out,
                "plugin {} shadow, kept from when {}: {}",
                i.id,
                match other {
                    ReaderSide::Plugin => "the plugin read",
                    ReaderSide::Rust => "the Rust reader read",
                },
                c.summary()
            )?;
        }
    }
    let mut kept = db.as_os_str().to_owned();
    kept.push(format!(".{P2_BACKUP}"));
    let kept = PathBuf::from(kept);
    if kept.exists() {
        writeln!(
            out,
            "plugins: the store from before plugin approvals (P2) is kept in {}",
            kept.display()
        )?;
    }
    Ok(())
}

/// `doctor`'s line for a first-party plugin that reads its agent: which side reads in the app and
/// which shadows (`deno`: the app can run plugins; `shadow`: `plugins.<id>.shadow` isn't false).
/// What doctor says of a first-party plugin turned off by a `shadow: false` from before P6 (no
/// `reader` key): the Rust reader still reads its agent, and how to have the plugin read.
fn legacy_line(cfg: &Config, id: ProviderId) -> Option<&'static str> {
    let p = cfg.plugin(id)?;
    (p.enabled != Some(false) && p.reader.is_none() && p.shadow == Some(false)).then_some(
        "the built-in Rust reader reads: shadow: false is from before P6 and keeps the plugin \
         off; remove it to have the plugin read with the Rust reader as its shadow",
    )
}

fn reader_line(reads: bool, shadow: bool, from_app: bool) -> String {
    let line = match (reads, shadow, from_app) {
        (false, _, true) => {
            "the app's Rust reader reads: the plugin can't run there (no deno found, or the \
             plugin blocked), so no shadow runs"
        }
        (false, _, false) => {
            "no deno found, so the app's Rust reader reads instead and no shadow runs"
        }
        (true, true, _) => {
            "the plugin reads; the built-in Rust reader runs beside it as its shadow (the \
             rollback: plugins.<id>.reader: \"rust\")"
        }
        (true, false, _) => {
            "the plugin reads, with no Rust reader beside it (shadow: false), so nothing to fall \
             back to (the rollback: plugins.<id>.reader: \"rust\")"
        }
    };
    if reads && !from_app {
        format!("{line} (going by this shell's deno: the app hasn't recorded what it reads)")
    } else {
        line.to_owned()
    }
}

pub fn run(
    cmd: &PluginCommand,
    paths: &Paths,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    match cmd {
        PluginCommand::List { data_dir } => {
            let Some(ctx) = context(data_dir, paths, err)? else {
                return Ok(1);
            };
            // Read without migrating, so a list never upgrades the store under an older app.
            let approvals = match read_plugin_approvals(&ctx.dir.join(DB_FILE)) {
                Ok(a) => a,
                Err(e) => {
                    writeln!(err, "switchyard plugin: {e}")?;
                    return Ok(1);
                }
            };
            let all = found(&ctx, &approvals);
            if all.is_empty() {
                writeln!(
                    out,
                    "no plugins (third-party plugins go in {})",
                    ctx.dir.join(trust::THIRD_PARTY_DIR).display()
                )?;
            }
            for i in &all {
                let version = i.manifest.as_ref().map_or("?", |m| m.version.as_str());
                writeln!(out, "{} {version}: {}", i.id, state_text(&i.state))?;
                writeln!(out, "  {}", i.dir.display())?;
            }
            Ok(0)
        }
        PluginCommand::Approve {
            id,
            hash: given,
            data_dir,
        } => {
            let Some(ctx) = context(data_dir, paths, err)? else {
                return Ok(1);
            };
            let Some(store) = open_store(&ctx.dir, err)? else {
                return Ok(1);
            };
            let all = found(&ctx, &store.plugin_approvals().unwrap_or_default());
            let Some(i) = all.iter().find(|i| i.id == *id) else {
                writeln!(
                    err,
                    "switchyard plugin: no plugin {id:?} (switchyard plugin list)"
                )?;
                return Ok(1);
            };
            let (Some(m), Some(hash)) = (&i.manifest, &i.hash) else {
                writeln!(err, "switchyard plugin: {id}: {}", state_text(&i.state))?;
                return Ok(1);
            };
            if let State::Conflict(_) | State::Invalid(_) | State::Incompatible(_) = i.state {
                writeln!(err, "switchyard plugin: {id}: {}", state_text(&i.state))?;
                return Ok(1);
            }
            if i.origin == trust::Origin::FirstParty {
                writeln!(out, "{id} is bundled with the app: it needs no approval")?;
                return Ok(0);
            }
            let settings = ctx
                .cfg
                .plugin(m.id)
                .map(|p| p.settings.clone())
                .unwrap_or_default();
            writeln!(
                out,
                "{} ({}) {}, in {}",
                m.name,
                m.id,
                m.version,
                i.dir.display()
            )?;
            for g in active::grants(m, &settings) {
                writeln!(out, "  {g}")?;
            }
            writeln!(out, "permission hash: {hash}")?;
            let Some(given) = given else {
                writeln!(
                    out,
                    "not approved: to approve, run switchyard plugin approve {id} --hash {}",
                    &hash[..12]
                )?;
                return Ok(1);
            };
            if given.len() < 12 || !hash.starts_with(given.as_str()) {
                writeln!(
                    err,
                    "switchyard plugin: {id} changed since it was shown (or the hash is shorter \
                     than 12 characters); look at it again"
                )?;
                return Ok(1);
            }
            let at = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_millis() as i64);
            match store.approve_plugin(id, &i.dir.to_string_lossy(), hash, at) {
                Ok(()) => {
                    writeln!(out, "approved {id}")?;
                    Ok(0)
                }
                Err(e) => {
                    writeln!(err, "switchyard plugin: {e}")?;
                    Ok(1)
                }
            }
        }
        PluginCommand::Revoke { id, data_dir } => {
            let dir = data_dir.clone().unwrap_or_else(|| app_data_dir(paths));
            let Some(store) = open_store(&dir, err)? else {
                return Ok(1);
            };
            match store.revoke_plugin(id) {
                Ok(true) => writeln!(out, "revoked {id}")?,
                Ok(false) => writeln!(out, "{id} wasn't approved")?,
                Err(e) => {
                    writeln!(err, "switchyard plugin: {e}")?;
                    return Ok(1);
                }
            }
            Ok(0)
        }
        PluginCommand::Test { dir, fixtures } => {
            let cache =
                std::env::temp_dir().join(format!("switchyard-plugin-test-{}", std::process::id()));
            let r = conformance::run(dir, fixtures, cache.clone());
            let _ = std::fs::remove_dir_all(&cache);
            let cases = match r {
                Ok(c) => c,
                Err(e) => {
                    writeln!(err, "switchyard plugin test: {e}")?;
                    return Ok(1);
                }
            };
            let mut failed = 0;
            for c in &cases {
                if c.diffs.is_empty() {
                    writeln!(out, "ok   {}", c.name)?;
                } else {
                    failed += 1;
                    writeln!(out, "FAIL {}", c.name)?;
                    for d in &c.diffs {
                        writeln!(out, "  {d}")?;
                    }
                }
            }
            writeln!(out, "{} cases, {failed} failed", cases.len())?;
            Ok(u8::from(failed > 0))
        }
        PluginCommand::Shadow { dir, of, data_dir } => {
            let Some(ctx) = context(data_dir, paths, err)? else {
                return Ok(1);
            };
            run_shadow(dir, of, &ctx, out, err)
        }
    }
}

/// A plugin loaded from its dir outside the app's plugin set (not approved, not in any state):
/// its host, its provider and the host's runtime cache dir, which the caller removes.
pub(crate) struct Loaded {
    pub host: Arc<Host>,
    pub provider: PluginProvider,
    pub cache: PathBuf,
}

/// Load the plugin in `dir` for `plugin shadow` and `--once --plugin-reader`. None after saying
/// why on `err`, each message prefixed with `who`.
pub(crate) fn load(
    dir: &Path,
    cfg: &Config,
    who: &str,
    err: &mut impl Write,
) -> io::Result<Option<Loaded>> {
    let pdir = match std::fs::canonicalize(dir) {
        Ok(d) => d,
        Err(e) => {
            writeln!(err, "{who}: {}: {e}", dir.display())?;
            return Ok(None);
        }
    };
    let m = match PluginManifest::read(&pdir, false) {
        Ok(m) => m,
        Err(e) => {
            writeln!(err, "{who}: {e}")?;
            return Ok(None);
        }
    };
    let hash = match trust::permission_hash(&pdir, &m) {
        Ok(h) => h,
        Err(e) => {
            writeln!(err, "{who}: {e}")?;
            return Ok(None);
        }
    };
    let cache =
        std::env::temp_dir().join(format!("switchyard-plugin-shadow-{}", std::process::id()));
    let host = Host::new(
        Runtime::find(cache.clone()),
        Arc::new(switchyard_core::platform::native()),
        Arc::new(|_: &str| {}),
    );
    let settings = cfg
        .plugin(m.id)
        .map(|p| p.settings.clone())
        .unwrap_or_default();
    host.register(PluginEntry {
        manifest: m.clone(),
        dir: pdir,
        hash,
        settings,
    });
    let entry = host.entry(m.id.as_str()).expect("just registered");
    let provider = PluginProvider::new(m.id, Arc::clone(&host), entry, cfg);
    Ok(Some(Loaded {
        host,
        provider,
        cache,
    }))
}

fn run_shadow(
    dir: &Path,
    of: &str,
    ctx: &Ctx,
    out: &mut impl Write,
    err: &mut impl Write,
) -> io::Result<u8> {
    let Some(rust) = ProviderId::new(of)
        .and_then(registry::manifest)
        .filter(|m| !m.is_plugin())
    else {
        writeln!(err, "switchyard plugin shadow: {of:?} is no Rust provider")?;
        return Ok(1);
    };
    let Some(loaded) = load(dir, &ctx.cfg, "switchyard plugin shadow", err)? else {
        return Ok(1);
    };
    let Loaded {
        host,
        provider: mut plugin,
        cache,
    } = loaded;
    let mut native = rust.build(&ctx.cfg);
    let (r, p) = (native.index(Scan::Full), plugin.index(Scan::Full));
    host.shutdown();
    let _ = std::fs::remove_dir_all(&cache);
    let (r, p) = match (r, p) {
        (Ok(r), Ok(p)) => (r, p),
        (Err(e), _) => {
            // Its message may name a path or quote what it read: the kind only.
            use switchyard_core::providers::ProviderError;
            let kind = match e {
                ProviderError::Io(e) => format!("an i/o error ({:?})", e.kind()),
                ProviderError::Format(_) => "an unexpected format".to_owned(),
                ProviderError::Panicked(_) => "a panic".to_owned(),
            };
            writeln!(
                err,
                "switchyard plugin shadow: the {of} index scan failed with {kind}"
            )?;
            return Ok(1);
        }
        (_, Err(_)) => {
            // The plugin's error may quote what it read: not printed.
            writeln!(
                err,
                "switchyard plugin shadow: the plugin's index scan failed"
            )?;
            return Ok(1);
        }
    };
    let report = shadow::compare(&r.sessions, &p.sessions);
    writeln!(
        out,
        "{} rows on both sides, {} only in {of}, {} only in the plugin, {} differ",
        report.both, report.only_rust, report.only_plugin, report.differ
    )?;
    for (field, n) in &report.fields {
        writeln!(out, "  {field}: {n}")?;
    }
    if report.duplicates > 0 {
        writeln!(
            out,
            "{} rows repeat an id already seen on their side",
            report.duplicates
        )?;
    }
    Ok(u8::from(!report.clean()))
}

#[cfg(test)]
mod reader_tests {
    use super::*;

    #[test]
    fn a_shadow_false_from_before_p6_is_named_in_doctor() {
        let agy = switchyard_core::providers::agy::ID;
        let mut cfg = Config::defaults(&Paths {
            home: PathBuf::from("/nonexistent"),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        assert_eq!(legacy_line(&cfg, agy), None);
        cfg.plugin_mut(agy).shadow = Some(false);
        assert!(legacy_line(&cfg, agy).unwrap().contains("from before P6"));
        cfg.plugin_mut(agy).reader = Some(switchyard_core::model::ReaderSide::Rust);
        assert_eq!(legacy_line(&cfg, agy), None, "a rollback says so already");
        assert!(reader_line(true, true, true).contains("its shadow"));
        assert!(reader_line(true, true, false).contains("going by this shell's deno"));
        assert!(reader_line(false, true, false).contains("no deno"));
        assert!(reader_line(false, true, true).contains("can't run there"));
    }
}
