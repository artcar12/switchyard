//! Finding plugins and deciding which may load (plugin design §5 Package, §10 Trust).
//!
//! First-party plugins are bundled with the app and reviewed; third-party ones live in
//! `<config dir>/plugins/<folder>/` and load only once approved. An approval is stored in the
//! store (`plugin_trust`), not the hand-edited config, with a hash of what was approved:
//! [`permission_hash`] covers the manifest's permission fields and every file in the folder, so
//! a plugin whose folder contents, write roots or `cli.program` change is not loaded until
//! approved again. Values the user sets (path settings, `program_path`, a summary template) live
//! in the config and are not hashed, so Open writing back a resolved program path never unloads
//! a plugin.
//!
//! Ids: the first-party ids are reserved. A third-party folder claiming one, or two third-party
//! folders sharing an id, is a conflict: listed, never loaded (both of a shared id).
//!
//! A plugin folder holding a symlink is refused: Deno loads modules by the path as given, so a
//! link would let a plugin import code from outside its folder.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use super::manifest::{MANIFEST_FILE, PROTOCOL, PluginManifest};
use crate::model::{Config, ProviderId, ReaderSide};
use crate::store::PluginApproval;

/// Where plugins are looked for.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginDirs {
    /// The app's bundled first-party plugins.
    pub first_party: Option<PathBuf>,
    /// The user's third-party plugins: `<config dir>/plugins`.
    pub third_party: Option<PathBuf>,
}

/// The third-party plugin folder for a config dir (`config.json`'s dir).
pub const THIRD_PARTY_DIR: &str = "plugins";

/// Where a plugin came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Origin {
    FirstParty,
    ThirdParty,
}

/// A plugin and whether it may load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Loads (when its config doesn't turn it off).
    Ready,
    /// Third-party, never approved.
    NeedsApproval,
    /// Third-party, approved, but its folder or permissions changed since.
    Changed,
    /// Turned off in the config.
    Disabled,
    /// First-party, under the rollback (`plugins.<id>.reader: "rust"`): the Rust reader serves
    /// its agent and the plugin runs beside it as a shadow, its rows compared and never shown or
    /// stored (plugin design §14 P3 to P5).
    Shadow,
    /// First-party, its agent's reader (P6 swap, SY-44.7.2): its rows are served and written to
    /// the store, with the Rust reader beside it as its shadow (unless `shadow: false`).
    /// Registered with the host, never with the registry: the agent keeps its compiled-in
    /// manifest.
    Reader,
    /// Its id is taken (a first-party id, or another third-party folder's).
    Conflict(String),
    /// Its manifest or folder can't be used.
    Invalid(String),
    /// It speaks another protocol version (from its manifest, or its `initialize` reply).
    Incompatible(String),
}

/// One plugin folder, found.
#[derive(Debug, Clone)]
pub struct Installed {
    /// The folder, canonical.
    pub dir: PathBuf,
    pub origin: Origin,
    /// The id it claims: its manifest's, else (unreadable manifest) the folder name.
    pub id: String,
    pub manifest: Option<PluginManifest>,
    /// Its permission hash now (`None` when the folder can't be hashed).
    pub hash: Option<String>,
    pub state: State,
}

impl Installed {
    pub fn ready(&self) -> bool {
        self.state == State::Ready
    }

    /// Loads into the host as a shadow (never into the registry).
    pub fn shadow(&self) -> bool {
        self.state == State::Shadow
    }

    /// Loads into the host as its agent's reader (never into the registry).
    pub fn reader(&self) -> bool {
        self.state == State::Reader
    }

    /// A first-party plugin that runs beside the Rust reader, as its shadow or as the reader.
    pub fn beside_rust(&self) -> bool {
        self.shadow() || self.reader()
    }
}

/// Whether the config puts the Rust reader back as first-party agent `id`'s reader (the
/// rollback): `plugins.<id>.reader: "rust"`, or a config from before P6 that set
/// `plugins.<id>.shadow: false` with no `reader`, which then turned the plugin off and left the
/// Rust reader reading, and still does (`reader: "plugin"` with `shadow: false` has the plugin
/// read alone).
pub fn rust_reads(cfg: &Config, id: ProviderId) -> bool {
    match cfg.plugin(id) {
        Some(p) => match p.reader {
            Some(side) => side == ReaderSide::Rust,
            None => p.shadow == Some(false),
        },
        None => false,
    }
}

/// The side reading first-party agent `id` by the config.
pub fn reader_side(cfg: &Config, id: ProviderId) -> ReaderSide {
    if rust_reads(cfg, id) {
        ReaderSide::Rust
    } else {
        ReaderSide::Plugin
    }
}

/// Whether the config keeps first-party agent `id`'s shadow, whichever side it is
/// (`plugins.<id>.shadow`, on unless false).
pub fn shadow_on(cfg: &Config, id: ProviderId) -> bool {
    cfg.plugin(id).and_then(|p| p.shadow) != Some(false)
}

/// The most files and bytes a plugin folder may hold (beyond them it can't be hashed, so it
/// can't be approved).
pub const FOLDER_FILES_MAX: usize = 4096;
pub const FOLDER_BYTES_MAX: u64 = 64 * 1024 * 1024;

/// Every plugin folder under `base`, sorted by path.
fn folders(base: &Path) -> Vec<PathBuf> {
    let Ok(rd) = std::fs::read_dir(base) else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = rd
        .flatten()
        .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
        .map(|e| e.path())
        .filter(|p| p.join(MANIFEST_FILE).exists())
        .collect();
    out.sort();
    out
}

/// The permission fields of a manifest, as hashed (design §10): fixed read and write roots,
/// each setting's name, type and grants, processes, open files, inputs and capabilities,
/// `cli.program`, `summary.args` and the URL schemes. (The manifest file itself is hashed with
/// the folder too; these are listed so a reader of the hash code sees what approval covers.)
fn permission_fields(m: &PluginManifest) -> serde_json::Value {
    serde_json::json!({
        "id": m.id.as_str(),
        "inputs": m.inputs,
        "capabilities": m.capabilities,
        "read": m.read,
        "write": m.write,
        "settings": m.settings.iter().map(|s| serde_json::json!({
            "name": s.name, "type": s.kind, "grants_read": s.grants_read,
            "grants_write": s.grants_write,
        })).collect::<Vec<_>>(),
        "processes": m.processes,
        "open_files": m.open_files,
        "cli_program": m.cli_program,
        "summary_args": m.summary_args,
        "schemes": m.native_open.as_ref().map(|n| &n.schemes),
    })
}

/// Names left out of the hash, at any depth: Finder's `.DS_Store` (written when the folder is
/// browsed) and a git checkout's `.git` (rewritten by `git status`). The host never loads a
/// module under one (`unhashed`).
pub const UNHASHED: &[&str] = &[".DS_Store", ".git"];

/// Whether `rel` (a path inside a plugin folder) is under a name the hash leaves out.
pub fn unhashed(rel: &Path) -> bool {
    rel.components()
        .any(|c| UNHASHED.iter().any(|u| c.as_os_str() == *u))
}

/// Every file under `dir` as (relative path, kind, contents hash), sorted; refuses symlinks,
/// special files and folders beyond the limits.
fn folder_entries(dir: &Path) -> Result<Vec<(String, char, String)>, String> {
    let mut out = Vec::new();
    let mut stack = vec![PathBuf::new()];
    let mut bytes = 0u64;
    while let Some(rel) = stack.pop() {
        let rd =
            std::fs::read_dir(dir.join(&rel)).map_err(|e| format!("{}: {e}", rel.display()))?;
        for e in rd {
            let e = e.map_err(|e| e.to_string())?;
            if UNHASHED.iter().any(|u| e.file_name() == *u) {
                continue;
            }
            let r = rel.join(e.file_name());
            let shown = r.to_string_lossy().into_owned();
            let meta = std::fs::symlink_metadata(e.path()).map_err(|e| format!("{shown}: {e}"))?;
            if meta.file_type().is_symlink() {
                return Err(format!(
                    "{shown} is a symlink; a plugin folder can't hold one"
                ));
            }
            if meta.is_dir() {
                out.push((shown, 'd', String::new()));
                stack.push(r);
            } else if meta.is_file() {
                bytes += meta.len();
                if bytes > FOLDER_BYTES_MAX {
                    return Err(format!(
                        "the folder holds more than {FOLDER_BYTES_MAX} bytes"
                    ));
                }
                let mut f = crate::providers::open_regular(&e.path())
                    .map_err(|e| format!("{shown}: {e}"))?;
                let mut h = Sha256::new();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = f.read(&mut buf).map_err(|e| format!("{shown}: {e}"))?;
                    if n == 0 {
                        break;
                    }
                    h.update(&buf[..n]);
                }
                out.push((shown, 'f', hex(&h.finalize())));
            } else {
                return Err(format!("{shown} is not a regular file or folder"));
            }
            if out.len() > FOLDER_FILES_MAX {
                return Err(format!(
                    "the folder holds more than {FOLDER_FILES_MAX} entries"
                ));
            }
        }
    }
    out.sort();
    Ok(out)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// The permission hash of the plugin in `dir` with manifest `m` (design §10), hex sha256.
pub fn permission_hash(dir: &Path, m: &PluginManifest) -> Result<String, String> {
    let mut h = Sha256::new();
    h.update(b"switchyard plugin permissions v1\n");
    h.update(permission_fields(m).to_string().as_bytes());
    h.update(b"\n");
    for (path, kind, digest) in folder_entries(dir)? {
        h.update(format!("{kind} {} {path}\n{digest}\n", path.len()).as_bytes());
    }
    Ok(hex(&h.finalize()))
}

/// Every plugin folder in `dirs`, with its manifest and hash, before ids, approvals and the
/// config are applied (see [`resolve`]).
pub fn discover(dirs: &PluginDirs) -> Vec<Installed> {
    let mut out = Vec::new();
    for (base, origin) in [
        (&dirs.first_party, Origin::FirstParty),
        (&dirs.third_party, Origin::ThirdParty),
    ] {
        let Some(base) = base else { continue };
        for dir in folders(base) {
            let dir = std::fs::canonicalize(&dir).unwrap_or(dir);
            let folder_name = dir
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let (manifest, state) = match PluginManifest::read(&dir, false) {
                Ok(m) => (Some(m), State::Ready),
                Err(e) => (None, State::Invalid(e.to_string())),
            };
            let (hash, state) = match (&manifest, state) {
                (Some(m), State::Ready) => match permission_hash(&dir, m) {
                    Ok(h) => (Some(h), State::Ready),
                    Err(e) => (None, State::Invalid(e)),
                },
                (_, s) => (None, s),
            };
            let state = match (&manifest, state) {
                (Some(m), State::Ready) if m.protocol != PROTOCOL => State::Incompatible(format!(
                    "it speaks protocol {}, this app speaks {PROTOCOL}",
                    m.protocol
                )),
                (_, s) => s,
            };
            out.push(Installed {
                id: manifest
                    .as_ref()
                    .map_or(folder_name, |m| m.id.as_str().to_owned()),
                dir,
                origin,
                manifest,
                hash,
                state,
            });
        }
    }
    out
}

/// Apply ids, approvals and the config to what `discover` found: conflicts (design §5 Package),
/// approval and its hash (§10), and `plugins.<id>.enabled`. A third-party plugin is on once
/// approved with its current hash in its current folder, unless the config turns it off; with
/// no matching approval it is off whatever the config says. A first-party plugin is on unless
/// the config turns it off; one whose agent a Rust provider serves is a shadow.
pub fn resolve(
    mut found: Vec<Installed>,
    approvals: &[(String, PluginApproval)],
    cfg: &Config,
) -> Vec<Installed> {
    let reserved: Vec<String> = crate::providers::FIRST_PARTY
        .iter()
        .map(|p| p.as_str().to_owned())
        .chain(
            found
                .iter()
                .filter(|f| f.origin == Origin::FirstParty)
                .map(|f| f.id.clone()),
        )
        .collect();
    let mut third: BTreeMap<String, usize> = BTreeMap::new();
    for f in found.iter().filter(|f| f.origin == Origin::ThirdParty) {
        *third.entry(f.id.clone()).or_default() += 1;
    }
    let approvals: BTreeMap<&str, &PluginApproval> =
        approvals.iter().map(|(id, a)| (id.as_str(), a)).collect();
    for f in &mut found {
        if f.origin == Origin::ThirdParty {
            if reserved.contains(&f.id) {
                f.state = State::Conflict(format!(
                    "`{}` is a first-party plugin's id; rename this plugin",
                    f.id
                ));
                continue;
            }
            if third.get(&f.id).copied().unwrap_or(0) > 1 {
                f.state = State::Conflict(format!(
                    "another plugin folder also claims `{}`; remove or rename one",
                    f.id
                ));
                continue;
            }
        }
        if f.state != State::Ready {
            continue;
        }
        if f.origin == Origin::ThirdParty {
            let dir = f.dir.to_string_lossy();
            match approvals.get(f.id.as_str()) {
                None => {
                    f.state = State::NeedsApproval;
                    continue;
                }
                Some(a) if a.dir != dir || Some(&a.hash) != f.hash.as_ref() => {
                    f.state = State::Changed;
                    continue;
                }
                Some(_) => {}
            }
        }
        let pc = ProviderId::new(&f.id).and_then(|id| cfg.plugin(id));
        let off = pc.and_then(|p| p.enabled) == Some(false);
        let first_party = f.origin == Origin::FirstParty
            && crate::providers::FIRST_PARTY
                .iter()
                .any(|p| p.as_str() == f.id);
        let rollback = ProviderId::new(&f.id).is_some_and(|id| rust_reads(cfg, id));
        let shadow_off = pc.and_then(|p| p.shadow) == Some(false);
        if off || (first_party && rollback && shadow_off) {
            // Under the rollback `shadow: false` stops the plugin only; the Rust provider reads
            // `enabled`.
            f.state = State::Disabled;
        } else if first_party && rollback {
            f.state = State::Shadow;
        } else if first_party {
            // The plugin reads; `shadow: false` leaves out the Rust reader beside it.
            f.state = State::Reader;
        }
    }
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::model::Paths;

    pub(crate) struct Tmp(pub PathBuf);
    impl Tmp {
        pub(crate) fn new(tag: &str) -> Tmp {
            let base = std::env::temp_dir().join(format!("sy-trust-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&base);
            std::fs::create_dir_all(&base).unwrap();
            Tmp(std::fs::canonicalize(base).unwrap())
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(crate) fn write_plugin(dir: &Path, id: &str, extra: serde_json::Value) {
        std::fs::create_dir_all(dir).unwrap();
        let mut m = super::super::manifest::tests::sample();
        m["id"] = serde_json::Value::String(id.into());
        if let serde_json::Value::Object(o) = extra {
            for (k, v) in o {
                m[k] = v;
            }
        }
        std::fs::write(dir.join(MANIFEST_FILE), m.to_string()).unwrap();
        std::fs::write(dir.join("plugin.ts"), "export default {};\n").unwrap();
    }

    fn config() -> Config {
        Config::defaults(&Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        })
    }

    fn states(v: &[Installed]) -> Vec<(String, State)> {
        v.iter()
            .map(|i| {
                (
                    format!("{}/{}", i.dir.file_name().unwrap().to_string_lossy(), i.id),
                    i.state.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn third_party_plugins_load_only_once_approved_with_their_current_hash() {
        let t = Tmp::new("approve");
        let third = t.0.join("plugins");
        write_plugin(&third.join("ex"), "example", serde_json::json!({}));
        let dirs = PluginDirs {
            first_party: None,
            third_party: Some(third.clone()),
        };
        let found = discover(&dirs);
        let hash = found[0].hash.clone().unwrap();
        let dir = found[0].dir.to_string_lossy().into_owned();
        let cfg = config();
        assert_eq!(resolve(found, &[], &cfg)[0].state, State::NeedsApproval);
        let approval = |hash: &str| {
            vec![(
                "example".to_owned(),
                PluginApproval {
                    dir: dir.clone(),
                    hash: hash.to_owned(),
                    approved_at: 1,
                },
            )]
        };
        assert!(resolve(discover(&dirs), &approval(&hash), &cfg)[0].ready());

        // Any file changing (code included) asks again.
        std::fs::write(third.join("ex/plugin.ts"), "export default { x: 1 };\n").unwrap();
        assert_eq!(
            resolve(discover(&dirs), &approval(&hash), &cfg)[0].state,
            State::Changed
        );
        std::fs::write(third.join("ex/plugin.ts"), "export default {};\n").unwrap();
        assert!(resolve(discover(&dirs), &approval(&hash), &cfg)[0].ready());
        // A new file too.
        std::fs::write(third.join("ex/extra.ts"), "").unwrap();
        assert_eq!(
            resolve(discover(&dirs), &approval(&hash), &cfg)[0].state,
            State::Changed
        );
        std::fs::remove_file(third.join("ex/extra.ts")).unwrap();

        // Write roots and the CLI program are in the manifest, so they change the hash.
        for extra in [
            serde_json::json!({"write": ["~/somewhere"]}),
            serde_json::json!({"cli": {"program": "other-agent"}}),
        ] {
            write_plugin(&third.join("ex"), "example", extra);
            assert_eq!(
                resolve(discover(&dirs), &approval(&hash), &cfg)[0].state,
                State::Changed
            );
        }
        write_plugin(&third.join("ex"), "example", serde_json::json!({}));
        assert!(resolve(discover(&dirs), &approval(&hash), &cfg)[0].ready());

        // The user's own values don't: a program path written back, settings, a template.
        let mut cfg = config();
        let id = ProviderId::new("example").unwrap();
        cfg.plugin_mut(id).program_path = Some("/opt/bin/example-agent".into());
        cfg.plugin_mut(id).summary_template = Some("wrap example-agent run".into());
        cfg.plugin_mut(id)
            .settings
            .insert("data_dir".into(), serde_json::json!("/data"));
        assert!(resolve(discover(&dirs), &approval(&hash), &cfg)[0].ready());
        cfg.plugin_mut(id).enabled = Some(false);
        assert_eq!(
            resolve(discover(&dirs), &approval(&hash), &cfg)[0].state,
            State::Disabled
        );

        // A symlink in the folder can't be approved.
        std::os::unix::fs::symlink("/etc/hosts", third.join("ex/link.ts")).unwrap();
        assert!(matches!(
            resolve(discover(&dirs), &approval(&hash), &config())[0].state,
            State::Invalid(_)
        ));
    }

    #[test]
    fn reused_and_shared_ids_are_conflicts() {
        let t = Tmp::new("conflict");
        let (first, third) = (t.0.join("first"), t.0.join("third"));
        write_plugin(&first.join("mine"), "mine", serde_json::json!({}));
        write_plugin(&third.join("a"), "agy", serde_json::json!({}));
        write_plugin(&third.join("b"), "mine", serde_json::json!({}));
        write_plugin(&third.join("c"), "twin", serde_json::json!({}));
        write_plugin(&third.join("d"), "twin", serde_json::json!({}));
        write_plugin(&third.join("e"), "lone", serde_json::json!({}));
        let dirs = PluginDirs {
            first_party: Some(first),
            third_party: Some(third),
        };
        let got = states(&resolve(discover(&dirs), &[], &config()));
        let conflict = |s: &State| matches!(s, State::Conflict(_));
        assert_eq!(got[0], ("mine/mine".into(), State::Ready));
        assert!(conflict(&got[1].1), "{got:?}");
        assert!(conflict(&got[2].1), "{got:?}");
        assert!(conflict(&got[3].1) && conflict(&got[4].1), "{got:?}");
        assert_eq!(got[5], ("e/lone".into(), State::NeedsApproval));
    }

    #[test]
    fn a_first_party_plugin_reads_its_agent_unless_the_config_rolls_back() {
        let t = Tmp::new("shadow");
        let first = t.0.join("first");
        write_plugin(&first.join("agy"), "agy", serde_json::json!({}));
        write_plugin(&first.join("mine"), "mine", serde_json::json!({}));
        let dirs = PluginDirs {
            first_party: Some(first),
            third_party: None,
        };
        let agy = crate::providers::agy::ID;
        let mine = ProviderId::new("mine").unwrap();
        // No `reader` key (any config from before P6): the plugin reads.
        let got = states(&resolve(discover(&dirs), &[], &config()));
        assert_eq!(
            got,
            [
                ("agy/agy".into(), State::Reader),
                ("mine/mine".into(), State::Ready)
            ]
        );
        let mut cfg = config();
        cfg.plugin_mut(agy).reader = Some(ReaderSide::Plugin);
        assert_eq!(resolve(discover(&dirs), &[], &cfg)[0].state, State::Reader);
        cfg.plugin_mut(agy).enabled = Some(false);
        assert_eq!(
            resolve(discover(&dirs), &[], &cfg)[0].state,
            State::Disabled
        );
        // `shadow: false` while the plugin reads (`reader: "plugin"`) leaves out the Rust reader
        // beside it, not the plugin.
        let mut cfg = config();
        cfg.plugin_mut(agy).shadow = Some(false);
        cfg.plugin_mut(agy).reader = Some(ReaderSide::Plugin);
        assert_eq!(resolve(discover(&dirs), &[], &cfg)[0].state, State::Reader);
        assert!(!rust_reads(&cfg, agy));
        // A config from before P6 with `shadow: false` and no `reader` keeps what it meant then:
        // the plugin off, the Rust reader reading.
        cfg.plugin_mut(agy).reader = None;
        assert_eq!(
            resolve(discover(&dirs), &[], &cfg)[0].state,
            State::Disabled
        );
        assert!(rust_reads(&cfg, agy) && reader_side(&cfg, agy) == ReaderSide::Rust);
        // The rollback: the Rust reader reads, the plugin shadows it, and `shadow: false` stops
        // the plugin and leaves the Rust provider on.
        let mut cfg = config();
        cfg.plugin_mut(agy).reader = Some(ReaderSide::Rust);
        assert_eq!(resolve(discover(&dirs), &[], &cfg)[0].state, State::Shadow);
        assert!(rust_reads(&cfg, agy) && reader_side(&cfg, agy) == ReaderSide::Rust);
        cfg.plugin_mut(agy).shadow = Some(false);
        cfg.plugin_mut(mine).shadow = Some(false);
        cfg.plugin_mut(mine).reader = Some(ReaderSide::Rust);
        let got = states(&resolve(discover(&dirs), &[], &cfg));
        assert_eq!(got[0], ("agy/agy".into(), State::Disabled));
        assert_eq!(
            got[1],
            ("mine/mine".into(), State::Ready),
            "`reader` and `shadow` are for first-party agents only"
        );
        assert!(crate::providers::registry::enabled(&cfg, agy));
    }

    #[test]
    fn another_protocol_is_incompatible_and_a_bad_manifest_invalid() {
        let t = Tmp::new("proto");
        write_plugin(&t.0.join("p"), "later", serde_json::json!({"protocol": 2}));
        std::fs::create_dir_all(t.0.join("bad")).unwrap();
        std::fs::write(t.0.join("bad").join(MANIFEST_FILE), "{").unwrap();
        let dirs = PluginDirs {
            first_party: Some(t.0.clone()),
            third_party: None,
        };
        let got = resolve(discover(&dirs), &[], &config());
        assert!(matches!(got[0].state, State::Invalid(_)));
        assert_eq!(got[0].id, "bad");
        assert!(matches!(got[1].state, State::Incompatible(_)));
    }

    #[test]
    fn finder_and_git_files_dont_change_the_hash() {
        let t = Tmp::new("unhashed");
        let dir = t.0.join("p");
        write_plugin(&dir, "pp", serde_json::json!({}));
        let m = PluginManifest::read(&dir, false).unwrap();
        let before = permission_hash(&dir, &m).unwrap();
        std::fs::write(dir.join(".DS_Store"), "x").unwrap();
        std::fs::create_dir_all(dir.join(".git/objects")).unwrap();
        std::fs::write(dir.join(".git/index"), "x").unwrap();
        assert_eq!(permission_hash(&dir, &m).unwrap(), before);
        std::fs::write(dir.join("extra.ts"), "x").unwrap();
        assert_ne!(permission_hash(&dir, &m).unwrap(), before);
        assert!(unhashed(Path::new(".git/hooks/x.ts")));
        assert!(!unhashed(Path::new("lib/git.ts")));
    }
}
