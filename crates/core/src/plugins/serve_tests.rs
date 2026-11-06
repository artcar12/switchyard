//! The plugin-served path against the Rust providers (P6 prep): over every agy fixture and the
//! opencode R1 pairs, the first-party plugin's answers for each indexed session (resume, prose,
//! summary template and reply format) are the Rust provider's, neither gives a native link, and
//! the manifests agree. Real Deno; skipped without it unless `SWITCHYARD_REQUIRE_DENO=1`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::model::Paths;
use crate::plugins::conformance::{CaseKind, Fixture, case_settings, cases, stage, stage_pair};
use crate::plugins::host::{Ctx, Runtime};
use crate::plugins::shadow_run::manifest_differences;
use crate::plugins::testkit::{Tmp, deno, plugins_dir};
use crate::providers::{Scan, SessionProvider};

const LIMITS: TailLimits = crate::summaries::prompt::TURN_LIMITS;

/// These tests run one at a time, each case on the one host: on a busy machine the Deno
/// processes they would start beside the conformance tests' push `deno info` past its deadline.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn serial() -> std::sync::MutexGuard<'static, ()> {
    ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
}

/// A plugin host for a test's cases, its runtime cached under `cache`.
fn new_host(cache: &Path) -> Arc<Host> {
    Host::new(
        Runtime::find(cache.join("rt")),
        Arc::new(Fixture::default()) as Arc<dyn crate::platform::Platform>,
        Arc::new(|_: &str| {}),
    )
}

/// The plugin `name` served from `host` (registered again with this case's settings), its
/// config, over a case staged by `stage_it`.
fn rig(
    host: &Arc<Host>,
    cache: &Path,
    name: &str,
    case: &str,
    stage_it: impl FnOnce(&PluginManifest, &Path),
) -> (Served, Config, PathBuf) {
    let dir = std::fs::canonicalize(plugins_dir().join("first-party").join(name)).unwrap();
    let m = PluginManifest::read(&dir, true).unwrap();
    let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
    let staged = cache.join(case);
    std::fs::create_dir_all(&staged).unwrap();
    let staged = std::fs::canonicalize(&staged).unwrap();
    stage_it(&m, &staged);
    let settings = case_settings(&m, &staged).unwrap();
    let mut cfg = Config::defaults(&Paths {
        home: staged.clone(),
        claude_config_dir: None,
        xdg_config_home: None,
        xdg_data_home: None,
    });
    cfg.projects_root = staged.join("projects");
    cfg.agy_dir = staged.join("data");
    cfg.opencode_dir = staged.join("data");
    cfg.plugin_mut(m.id).settings = settings.clone();
    cfg.plugin_mut(m.id).capabilities_from_plugin = Some(true);
    // A program path the user set is used by both sides.
    cfg.provider_paths
        .insert(m.id, PathBuf::from(format!("/opt/bin/{name}")));
    // A fresh Worker for each case, whatever its settings.
    host.unregister(name);
    host.register(PluginEntry {
        manifest: m.clone(),
        dir,
        hash,
        settings,
    });
    // The shadow's index, as the engine runs it: served prose waits for it.
    let mut shadow = crate::plugins::claude_cases::provider(host, &m, &cfg).unwrap();
    shadow.index(Scan::Full).unwrap();
    // Loaded up front: a served call waits only `LOAD_WAIT` for it, and falls back after.
    host.load_for(name, Ctx::Serve, Duration::from_secs(120))
        .unwrap();
    let entry = host.entry(name).unwrap();
    let served = Served::new(Arc::clone(host), entry).unwrap();
    (served, cfg, staged)
}

/// Every session `rust` indexes: the plugin's resume and turns are the Rust provider's.
fn same_answers(
    what: &str,
    rust: &mut dyn SessionProvider,
    served: &Served,
    cfg: &Config,
) -> usize {
    let d = rust.index(Scan::Full).unwrap();
    assert!(!d.sessions.is_empty(), "{what}");
    for s in &d.sessions {
        assert_eq!(
            served.resume(cfg, s).unwrap(),
            rust.resume_cmd(s),
            "{what}: resume"
        );
        let r = rust
            .prose_source(s)
            .map(|p| p.read_tail(LIMITS).unwrap())
            .unwrap_or_default();
        assert_eq!(
            served.prose_tail(&s.id, LIMITS).unwrap(),
            r,
            "{what}: prose"
        );
        assert_eq!(served.native_link(s).unwrap(), None, "{what}: link");
        // No `archive` in the plugin: a failure (the Rust provider answers), not "no record".
        assert!(served.archive_target(s).is_err(), "{what}: archive");
    }
    d.sessions.len()
}

fn same_manifest(served: &Served) {
    let m = &served.entry.manifest;
    assert_eq!(manifest_differences(m), Vec::<String>::new());
    let r = registry::manifest(m.id).unwrap();
    assert_eq!(
        served.summary(),
        Some((r.summary_template.to_owned(), r.summary_reply))
    );
}

#[test]
fn the_agy_plugin_answers_what_the_rust_provider_does() {
    if deno().is_none() {
        return;
    }
    let _one = serial();
    let cache = Tmp::new("serve-agy");
    let host = new_host(cache.path());
    let fixtures = plugins_dir().join("test/fixtures/agy");
    let mut seen = 0;
    for (case, _) in cases(&fixtures).unwrap() {
        if case == "argv" {
            continue;
        }
        let (served, cfg, _) = rig(&host, cache.path(), "agy", &case, |_, staged| {
            stage(&fixtures.join(&case), staged, staged).unwrap();
        });
        same_manifest(&served);
        let mut rust = crate::providers::agy::Agy::new(&cfg);
        seen += same_answers(&case, &mut rust, &served, &cfg);
    }
    host.shutdown();
    assert!(seen >= 5, "{seen}");
}

#[test]
fn the_opencode_plugin_answers_what_the_rust_provider_does() {
    if deno().is_none() {
        return;
    }
    let _one = serial();
    let cache = Tmp::new("serve-opencode");
    let host = new_host(cache.path());
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/opencode");
    let mut seen = 0;
    for (case, pair) in cases(&fixtures).unwrap() {
        assert_eq!(pair, CaseKind::Pair, "{case}");
        let (served, cfg, _) = rig(&host, cache.path(), "opencode", &case, |m, staged| {
            stage_pair(m, &fixtures, &case, staged).unwrap();
        });
        same_manifest(&served);
        let mut rust = crate::providers::opencode::Opencode::new(&cfg);
        seen += same_answers(&case, &mut rust, &served, &cfg);
    }
    host.shutdown();
    assert!(seen >= 5, "{seen}");
}

/// Claude Code over its reader and divergence cases, after the plugin's index has answered (as
/// the engine's shadow runs it): what the index shares reaches the `serve` context, so a Cowork
/// transcript is found too, and every session's turns are the Rust reader's. A transcript the index has that is gone is the plugin's error, as it is for the Rust reader's
/// `prose` (`prose_at`), so the served call falls back to `read_tail`, which reads it as no turns.
#[test]
fn the_claude_code_plugin_serves_prose_or_falls_back() {
    use crate::plugins::claude_cases as cc;
    use crate::providers::claude_code::ClaudeCode;
    if deno().is_none() {
        return;
    }
    let dir = std::fs::canonicalize(plugins_dir().join("first-party/claude_code")).unwrap();
    let m = PluginManifest::read(&dir, true).unwrap();
    let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
    let cache = Tmp::new("serve-claude");
    let (mut answered, mut fell_back, mut gone) = (0, 0, 0);
    for sub in ["reader", "divergences"] {
        let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/claude")
            .join(sub);
        for (name, kind) in cases(&fixtures).unwrap() {
            assert_eq!(kind, CaseKind::Claude, "{name}");
            let home = cache.path().join(sub).join(&name);
            std::fs::create_dir_all(&home).unwrap();
            let home = std::fs::canonicalize(&home).unwrap();
            let laid = cc::lay(&fixtures.join(format!("{name}.json")), &home, &m).unwrap();
            let (host, _) = cc::host_for(&cache.path().join("rt"), &m, &dir, &hash, &laid.settings);
            let mut shadow = cc::provider(&host, &m, &laid.cfg).unwrap();
            shadow.index(Scan::Full).unwrap();
            host.load_for("claude_code", Ctx::Serve, Duration::from_secs(120))
                .unwrap();
            let served =
                Served::new(Arc::clone(&host), host.entry("claude_code").unwrap()).unwrap();
            let mut rust = ClaudeCode::new(&laid.cfg);
            let d = rust.index(Scan::Full).unwrap();
            for s in &d.sessions {
                let src = rust.prose_source(s).unwrap();
                let r = src.read_tail(LIMITS).unwrap();
                match served.prose_tail(&s.id, LIMITS) {
                    Ok(p) => {
                        assert_eq!(p, r, "{name}: {}", s.id);
                        answered += 1;
                    }
                    // Only a session with no transcript written (a record alone) may fall back.
                    Err(e) => {
                        let none = src.search
                            && crate::providers::claude_code::find_transcript(&src.path, &s.id)
                                .is_none();
                        assert!(none, "{name}: {}: {e}", s.id);
                        fell_back += 1;
                    }
                }
            }
            for s in &d.sessions {
                let src = rust.prose_source(s).unwrap();
                if src.search || std::fs::remove_file(&src.path).is_err() {
                    continue;
                }
                // The plugin's error; the fallback reads the gone file as no turns.
                assert!(
                    served.prose_tail(&s.id, LIMITS).is_err(),
                    "{name}: {}",
                    s.id
                );
                assert_eq!(
                    src.read_tail(LIMITS).unwrap(),
                    ProseTail::default(),
                    "{name}: {}",
                    s.id
                );
                gone += 1;
            }
            host.shutdown();
        }
    }
    assert!(
        answered >= 20 && gone >= 20,
        "{answered} {fell_back} {gone}"
    );
}

/// A session the plugin can't resume (no cwd) is an answer, not a failure.
#[test]
fn no_resume_from_the_plugin_is_an_answer() {
    if deno().is_none() {
        return;
    }
    let cache = Tmp::new("serve-none");
    let fixtures = plugins_dir().join("test/fixtures/agy");
    let _one = serial();
    let host = new_host(cache.path());
    let (served, cfg, _) = rig(&host, cache.path(), "agy", "idle-final", |_, staged| {
        stage(&fixtures.join("idle-final"), staged, staged).unwrap();
    });
    let mut s = crate::model::tests::sample_session();
    s.provider = crate::providers::agy::ID;
    s.id = "0e4a43d6-3c51-4a35-9a59-5d2fbd2a8f61".into();
    s.cwd = None;
    assert_eq!(served.resume(&cfg, &s).unwrap(), None);
    s.cwd = Some("/somewhere".into());
    let r = served.resume(&cfg, &s).unwrap().unwrap();
    assert_eq!(r.argv[0], "/opt/bin/agy");
    assert_eq!(r.cwd, PathBuf::from("/somewhere"));
    host.shutdown();
}

/// Every Claude reader case and divergence: for each indexed session the Claude plugin serves
/// what the Rust reader does: resume, prose, the deep link for a session that opens natively,
/// the record and flag an archivable session is archived through, and the instance and account
/// tags.
#[test]
fn the_claude_plugin_answers_what_the_rust_reader_does() {
    use crate::plugins::claude_cases as cc;
    use crate::providers::claude_code::{ClaudeCode, ID};
    if deno().is_none() {
        return;
    }
    let _one = serial();
    let cache = Tmp::new("serve-claude");
    let host = new_host(cache.path());
    let dir = std::fs::canonicalize(plugins_dir().join("first-party/claude_code")).unwrap();
    let m = PluginManifest::read(&dir, true).unwrap();
    let hash = crate::plugins::trust::permission_hash(&dir, &m).unwrap();
    let r = registry::manifest(ID).unwrap();
    let mut seen = [0usize; 4];
    for sub in ["reader", "divergences"] {
        let fixtures =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/claude/{sub}"));
        for (name, kind) in cases(&fixtures).unwrap() {
            assert_eq!(kind, CaseKind::Claude, "{name}");
            let home = cache.path().join(sub).join(&name);
            std::fs::create_dir_all(&home).unwrap();
            let home = std::fs::canonicalize(&home).unwrap();
            let laid = cc::lay(&fixtures.join(format!("{name}.json")), &home, &m).unwrap();
            let mut cfg = laid.cfg.clone();
            cfg.plugin_mut(ID).capabilities_from_plugin = Some(true);
            host.unregister(ID.as_str());
            host.register(PluginEntry {
                manifest: m.clone(),
                dir: dir.clone(),
                hash: hash.clone(),
                settings: laid.settings.clone(),
            });
            // Before the plugin's index answers, served prose is refused (the Rust reader answers):
            // what the index shares is how it finds a desktop transcript.
            let early = Served::new(Arc::clone(&host), host.entry(ID.as_str()).unwrap()).unwrap();
            assert!(early.prose_tail("s-any", LIMITS).is_err());
            // The shadow's index, as the engine runs it: what it shares reaches the serve context.
            let mut shadow = cc::provider(&host, &m, &laid.cfg).unwrap();
            shadow.index(Scan::Full).unwrap();
            host.load_for(ID.as_str(), Ctx::Serve, Duration::from_secs(120))
                .unwrap();
            let served = Served::new(Arc::clone(&host), host.entry(ID.as_str()).unwrap()).unwrap();
            let mut rust = ClaudeCode::new(&cfg);
            let d = rust.index(Scan::Full).unwrap();
            for s in &d.sessions {
                let what = format!("{sub}/{name} {}", s.id);
                assert_eq!(
                    served.resume(&cfg, s).unwrap(),
                    rust.resume_cmd(s),
                    "{what}: resume"
                );
                let prose = rust
                    .prose_source(s)
                    .map(|p| p.read_tail(LIMITS).unwrap())
                    .unwrap_or_default();
                assert_eq!(
                    served.prose_tail(&s.id, LIMITS).unwrap().entries,
                    prose.entries,
                    "{what}: prose"
                );
                let mut row = s.clone();
                crate::providers::registry::finish(&mut row);
                if row.open_via == OpenTarget::Native {
                    let link = row.host_session_id.as_deref().map(crate::open::deep_link);
                    assert_eq!(served.native_link(&row).unwrap(), link, "{what}: link");
                    seen[0] += 1;
                }
                if row.archivable {
                    let record = rust.record(s).map(|p| std::fs::canonicalize(p).unwrap());
                    let got = served.archive_target(&row).unwrap();
                    assert_eq!(
                        got,
                        record.map(|p| (p, "isArchived".to_owned())),
                        "{what}: archive"
                    );
                    // The host writes what the plugin named, and the Rust reader sees it.
                    if let Some((file, key)) = got.filter(|_| seen[1] == 0) {
                        super::write_flag(&file, &key, !row.archived).unwrap();
                        let again = ClaudeCode::new(&cfg).index(Scan::Full).unwrap();
                        let now = again.sessions.iter().find(|x| x.id == s.id).unwrap();
                        assert_eq!(now.archived, !row.archived, "{what}: archived");
                        super::write_flag(&file, &key, row.archived).unwrap();
                    }
                    seen[1] += 1;
                }
                let instances: Vec<String> = row.instance.iter().cloned().collect();
                let accounts: Vec<String> = row.account_id.iter().cloned().collect();
                let (i, a) = served.tags(&instances, &accounts).unwrap();
                for (v, t) in &i {
                    assert_eq!(
                        t.as_deref(),
                        Some(r.instance_tag.unwrap()(v).as_str()),
                        "{what}"
                    );
                    seen[2] += 1;
                }
                for (v, t) in &a {
                    assert_eq!(
                        t.as_deref(),
                        Some(r.account_tag.unwrap()(v).as_str()),
                        "{what}"
                    );
                    seen[3] += 1;
                }
            }
        }
    }
    host.shutdown();
    assert!(seen.iter().all(|n| *n >= 3), "{seen:?}");
}
