//! The plugin-served path for first-party agents (SY-44.7.1, P6 prep; plugin design §7, §14 P6).
//!
//! A first-party plugin is registered with the plugin host, never with the registry, so its agent
//! keeps its compiled-in manifest: as its agent's reader (`trust::State::Reader`, the default
//! since the P6 swap, SY-44.7.2: `plugins::paired`) or, under the rollback, as the shadow of the
//! Rust reader (`trust::State::Shadow`). With `plugins.<id>.capabilities_from_plugin` on (its
//! default while the plugin reads; under the rollback only when set true) that plugin also serves
//! the agent's capabilities that go through a call rather than through the rows:
//!
//! - prose: the session drawer's turns and a summary's (`prose`; a plugin without it falls back);
//! - resume: Open's terminal resume (`resume`, with the manifest's `cli.program`; a manifest
//!   without them leaves it to the Rust provider);
//! - summaries: the default template (`cli.program` and `summary.args`) and the reply format;
//! - native open: the deep link (`openNative`), opened only when it starts with one of the
//!   manifest's `native_open` schemes.
//!
//! The calls go to the plugin's own `serve` context (as does the shadow's prose sample), so a slow
//! one never unloads the `main` and `index` contexts the shadow compares. Archive and the instance
//! and account tags are served too where the plugin declares them (`serves`); the rows are the
//! plugin's while it reads its agent (`plugins::paired`, SY-44.7.2). The switch is host-owned: it rebuilds nothing
//! and is read per call. The Rust provider stays the fallback: with the switch off, the plugin not
//! loaded or blocked, or a call failing (logged, without session text), the answer is the Rust
//! provider's (while the plugin reads, the Rust reader beside it in the paired slot). A plugin that answers "none" (no
//! resume, no link) is an answer, not a failure: the session then can't be resumed or opened.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::host::{CallError, Ctx, Host, PluginEntry};
use super::manifest::PluginManifest;
use crate::engine::Row;
use crate::model::{Config, OpenTarget, ProviderId, Session};
use crate::providers::registry::{self, ArchiveFailure, Capability, ReplyFormat};
use crate::providers::{ProseSource, ProseTail, ProviderError, ResumeCmd, TailLimits};

/// How long `resume` and `openNative` get: Open waits on them.
pub const CALL_DEADLINE: Duration = Duration::from_secs(5);

/// How long a call waits for the serve context to load (it goes on loading on its own thread):
/// a first call after start falls back rather than wait out `INIT_DEADLINE`.
const LOAD_WAIT: Duration = Duration::from_millis(500);

/// What the plugin path serves for a plugin with manifest `m`, for `doctor` and the Plugins tab.
/// The manifest doesn't declare `prose`, so it is always listed; a plugin without it falls back.
pub fn serves(m: &PluginManifest) -> Vec<&'static str> {
    let mut out = vec!["prose"];
    for (c, what) in [
        (Capability::Resume, "resume"),
        (Capability::Summaries, "summaries"),
        (Capability::NativeOpen, "native_open"),
        (Capability::Archive, "archive"),
        (Capability::Instances, "instance tags"),
        (Capability::Accounts, "account tags"),
    ] {
        if m.has(c) {
            out.push(what);
        }
    }
    out
}

/// Whether the switch is on for `id`: as set, else on while the plugin reads its agent (the
/// registry lists it as a reader, so the host can run it, and the config doesn't roll back).
pub fn switched_on(cfg: &Config, id: ProviderId) -> bool {
    switched_on_if(cfg, id, registry::plugin_reads(id))
}

/// `switched_on`, given whether the plugin can read `id` (`plugin_can_read`: Deno found, the
/// plugin not blocked). A plugin that can't run doesn't default to serving, so no call is sent
/// to it only to fall back.
pub fn switched_on_if(cfg: &Config, id: ProviderId, plugin_can_read: bool) -> bool {
    cfg.plugin(id)
        .and_then(|p| p.capabilities_from_plugin)
        .unwrap_or_else(|| plugin_can_read && !super::trust::rust_reads(cfg, id))
}

/// A first-party plugin serving its agent's capabilities.
pub struct Served {
    host: Arc<Host>,
    entry: Arc<PluginEntry>,
}

/// The plugin serving `id`'s capabilities: the switch is on, a Rust provider serves `id` (its
/// manifest is a compiled-in one), and the host has `id`'s plugin, not marked incompatible. `None` otherwise:
/// the Rust provider serves.
pub fn serving(cfg: &Config, id: ProviderId) -> Option<Served> {
    if !switched_on(cfg, id) || !registry::manifest(id).is_some_and(|m| !m.is_plugin()) {
        return None;
    }
    let (host, entry) = super::active::serving(id)?;
    Served::new(host, entry)
}

impl Served {
    /// `entry`'s plugin as `host` has it, unless the host has marked it incompatible. A refused
    /// load isn't checked here: its calls fail into the fallback until `ensure` loads it again.
    pub fn new(host: Arc<Host>, entry: Arc<PluginEntry>) -> Option<Served> {
        if host.incompatible(entry.manifest.id.as_str()) {
            return None;
        }
        Some(Served { host, entry })
    }

    fn id(&self) -> ProviderId {
        self.entry.manifest.id
    }

    fn call(&self, method: &str, params: Value, d: Duration) -> Result<Value, ProviderError> {
        self.call_as(false, method, params, d)
    }

    /// `call`; `shared`: with what the plugin's index last shared (`Host::call_shared`).
    fn call_as(
        &self,
        shared: bool,
        method: &str,
        params: Value,
        d: Duration,
    ) -> Result<Value, ProviderError> {
        let err =
            |e: CallError| ProviderError::Format(format!("plugin {}: {}", self.id(), kind(&e)));
        let id = self.id();
        self.host
            .load_for(id.as_str(), Ctx::Serve, LOAD_WAIT)
            .map_err(err)?;
        if shared {
            self.host
                .call_shared(id.as_str(), Ctx::Serve, method, params, d)
        } else {
            self.host.call(id.as_str(), Ctx::Serve, method, params, d)
        }
        .map_err(err)
    }

    /// Log that the Rust provider answered `what` because the plugin failed. The error says only
    /// what kind of failure it was (`kind`) or is one of this module's fixed messages, never a
    /// row's text or a path.
    fn fell_back(&self, what: &str, e: &ProviderError) {
        self.host.log(&format!(
            "[plugins] {}: {what} from the plugin failed, served by the Rust provider: {e}",
            self.id()
        ));
    }

    /// The session's newest turns, from the plugin's `prose`, within `limits`. Not before the
    /// plugin's index has answered: what it shares can be how `prose` finds a session (Claude: a
    /// desktop transcript outside the projects dir), so until then the Rust provider answers.
    pub fn prose_tail(&self, id: &str, limits: TailLimits) -> Result<ProseTail, ProviderError> {
        if !self.host.has_indexed(self.id().as_str()) {
            return Err(ProviderError::Format(format!(
                "plugin {}: its index hasn't answered yet",
                self.id()
            )));
        }
        let v = self.call_as(
            true,
            "prose",
            json!({ "id": id }),
            super::provider::PROSE_DEADLINE,
        )?;
        if v["entries"].is_null() {
            return Err(ProviderError::Format(format!(
                "plugin {}: it has no prose",
                self.id()
            )));
        }
        Ok(ProseTail::of(super::provider::prose_entries(&v), limits))
    }

    /// Whether the manifest lets it resume sessions (`resume` and a `cli.program`).
    fn resumes(&self) -> bool {
        let m = &self.entry.manifest;
        m.has(Capability::Resume) && m.cli_program.is_some()
    }

    /// How to resume `s`: the plugin's `resume` arguments after its `cli.program` (or the
    /// user's `program_path` for it), in the cwd it gives, else the session's. `Ok(None)`: the
    /// plugin says it can't be resumed. An error when the manifest can't resume (`resumes`).
    pub fn resume(&self, cfg: &Config, s: &Session) -> Result<Option<ResumeCmd>, ProviderError> {
        let m = &self.entry.manifest;
        let Some(program) = m.cli_program.as_deref().filter(|_| self.resumes()) else {
            return Err(ProviderError::Format("the manifest has no resume".into()));
        };
        let v = self.call("resume", json!({ "session": s }), CALL_DEADLINE)?;
        let r = &v["resume"];
        if r.is_null() {
            return Ok(None);
        }
        let args = r["args"]
            .as_array()
            .and_then(|a| {
                a.iter()
                    .map(|x| x.as_str().map(str::to_owned))
                    .collect::<Option<Vec<_>>>()
            })
            .ok_or_else(|| ProviderError::Format("resume: args must be strings".into()))?;
        let mut argv = vec![crate::providers::program(cfg, self.id(), program)];
        argv.extend(args);
        let mut at = s.clone();
        if let Some(c) = r["cwd"].as_str() {
            at.cwd = Some(c.to_owned());
        }
        Ok(crate::providers::resume_in_cwd(&at, argv))
    }

    /// The deep link `s` opens with, from the plugin's `openNative`, when it starts with one of
    /// the manifest's schemes. `Ok(None)`: the plugin has no link for it. A link with another
    /// scheme is an error.
    pub fn native_link(&self, s: &Session) -> Result<Option<String>, ProviderError> {
        let m = &self.entry.manifest;
        if !m.has(Capability::NativeOpen) {
            return Ok(None);
        }
        let v = self.call("open_native", json!({ "session": s }), CALL_DEADLINE)?;
        match v["link"].as_str() {
            None => Ok(None),
            Some(link) if m.link_allowed(link) => Ok(Some(link.to_owned())),
            Some(_) => Err(ProviderError::Format(format!(
                "plugin {}: openNative gave a link without a declared scheme",
                self.id()
            ))),
        }
    }

    /// The record `s` is archived through, from the plugin's `archive`: the file (canonical,
    /// inside the plugin's write roots) and the key of its flag. `Ok(None)`: it has none.
    pub fn archive_target(&self, s: &Session) -> Result<Option<(PathBuf, String)>, ProviderError> {
        let v = self.call("archive", json!({ "session": s }), CALL_DEADLINE)?;
        let Some(t) = v.get("target") else {
            return Err(ProviderError::Format("it has no archive".into()));
        };
        if t.is_null() {
            return Ok(None);
        }
        let bad = |what: &str| ProviderError::Format(format!("archive: {what}"));
        let (Some(file), Some(key)) = (t["file"].as_str(), t["key"].as_str()) else {
            return Err(bad("no file and key"));
        };
        // Written into the record between quotes as is: a plain name only.
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(bad("the key isn't a plain name"));
        }
        let roots = super::roots::write_roots(
            &self.entry.manifest,
            &self.entry.settings,
            &super::roots::ProcessEnv,
        );
        let real = roots
            .check(Path::new(file))
            .map_err(|_| bad("the file isn't inside the plugin's write roots"))?;
        Ok(Some((real, key.to_owned())))
    }

    /// The tags for `instances` and `accounts`, from the plugin's `tags`: each asked value's tag
    /// (`None`: no tag); a value the plugin left out isn't in the map.
    pub fn tags(
        &self,
        instances: &[String],
        accounts: &[String],
    ) -> Result<(TagMap, TagMap), ProviderError> {
        let v = self.call(
            "tags",
            json!({ "instances": instances, "accounts": accounts }),
            CALL_DEADLINE,
        )?;
        // No `tags` method: every value keeps the Rust tag (nothing answered, so each is left
        // out), and isn't asked again.
        if v["instances"].is_null() && v["accounts"].is_null() {
            return Ok((TagMap::new(), TagMap::new()));
        }
        let map = |v: &Value, asked: &[String]| -> TagMap {
            asked
                .iter()
                .filter_map(|k| {
                    let t = v.get(k)?;
                    Some((k.clone(), t.as_str().map(str::to_owned)))
                })
                .collect()
        };
        Ok((
            map(&v["instances"], instances),
            map(&v["accounts"], accounts),
        ))
    }

    /// The default summary template (a whole line) and reply format from the manifest. `None`
    /// when it declares no `summaries` (or no template): the registry's stand.
    pub fn summary(&self) -> Option<(String, ReplyFormat)> {
        let m = &self.entry.manifest;
        let t = m.summary_template();
        (m.has(Capability::Summaries) && !t.trim().is_empty()).then_some((t, m.summary_reply))
    }
}

/// What kind of failure `e` is, for the fallback log: never the plugin's exception message or a
/// crash's text, which can quote a transcript line or a path.
fn kind(e: &CallError) -> String {
    match e {
        CallError::NoRuntime(_) => "no plugin runtime".into(),
        CallError::Backoff { .. } => "waiting out a backoff".into(),
        CallError::Incompatible(_) => "incompatible".into(),
        CallError::Refused(_) => "refused".into(),
        CallError::Timeout(what) => format!("timed out ({what})"),
        CallError::Crashed(_) => "crashed".into(),
        CallError::Unloaded(_) => "unloaded during the call".into(),
        CallError::Loading => "still loading".into(),
        CallError::Rpc { code, .. } => format!("answered with an error (code {code})"),
    }
}

/// `src`'s newest turns within `limits`: the plugin's when it serves `src`'s provider, else (or
/// when its call fails) the Rust provider's (`ProseSource::read_tail`).
pub fn prose_tail(
    cfg: &Config,
    src: &ProseSource,
    limits: TailLimits,
) -> Result<ProseTail, ProviderError> {
    if let Some(p) = serving(cfg, src.provider) {
        match p.prose_tail(&src.id, limits) {
            Ok(t) => return Ok(t),
            Err(e) => p.fell_back("prose", &e),
        }
    }
    src.read_tail(limits)
}

/// The resume command Open runs for `row`: the plugin's when it serves the row's provider, else
/// (or when its call fails) the row's own (`Row::resume`, the Rust provider's).
pub fn resume(cfg: &Config, row: &Row) -> Option<ResumeCmd> {
    if let Some(p) = serving(cfg, row.session.provider).filter(Served::resumes) {
        match p.resume(cfg, &row.session) {
            Ok(r) => return r,
            Err(e) => p.fell_back("resume", &e),
        }
    }
    row.resume.clone()
}

/// The plugin's deep link for `row`, when a plugin serves its provider, the row opens natively
/// and the manifest has `native_open`: `Some(Ok(link))`, or `Some(Err(()))` when the plugin has
/// no link for it. `None`: the Rust route (also when the call fails or gives a link with another
/// scheme).
pub fn native_link(cfg: &Config, row: &Row) -> Option<Result<String, ()>> {
    if row.session.open_via != OpenTarget::Native {
        return None;
    }
    let p = serving(cfg, row.session.provider)?;
    match p.native_link(&row.session) {
        Ok(Some(link)) => Some(Ok(link)),
        Ok(None) if p.entry.manifest.has(Capability::NativeOpen) => Some(Err(())),
        Ok(None) => None,
        Err(e) => {
            p.fell_back("native open", &e);
            None
        }
    }
}

/// Archive (or unarchive) `row` through the record the plugin names, when a plugin serves its
/// provider and declares `archive`: `Some(result)`, written by the host (`set_flag`), as the Rust
/// archive is. `None`: the Rust route (also when the call fails or gives a target the host
/// refuses). A plugin naming no record is a 409, as for a session with none.
pub fn archive(cfg: &Config, row: &Row, archived: bool) -> Option<Result<(), ArchiveFailure>> {
    let p = serving(cfg, row.session.provider)?;
    if !p.entry.manifest.has(Capability::Archive) {
        return None;
    }
    match p.archive_target(&row.session) {
        Ok(Some((file, key))) => Some(write_flag(&file, &key, archived)),
        // The row is archivable because the Rust provider found its record: the plugin finding
        // none is a disagreement, so the Rust provider answers.
        Ok(None) if row.record.is_some() => {
            p.fell_back(
                "archive",
                &ProviderError::Format("it names no record where the Rust provider has one".into()),
            );
            None
        }
        Ok(None) => Some(Err(ArchiveFailure {
            status: 409,
            code: "not_desktop",
            detail: "the agent's plugin names no record for this session".into(),
        })),
        Err(e) => {
            p.fell_back("archive", &e);
            None
        }
    }
}

/// `set_flag` with its errors as the Rust provider's archive gives them.
fn write_flag(file: &Path, key: &str, archived: bool) -> Result<(), ArchiveFailure> {
    crate::providers::claude_code::archive_flag(file, key, archived)
}

/// Each asked value's tag from a plugin (`None`: no tag).
pub type TagMap = HashMap<String, Option<String>>;

/// What a plugin answered for each value asked: its tag (`Some(None)`: no tag), or `None`: it
/// left the value out, so the Rust tag stands.
type Known = HashMap<String, Option<Option<String>>>;

/// The tags plugins gave, by provider, and when a failed ask may be tried again.
#[derive(Default)]
struct Tags {
    /// The plugin's code and settings the answers are for (`stamp`): a change starts over.
    stamp: String,
    instances: Known,
    accounts: Known,
    asking: bool,
    retry_at: Option<Instant>,
}

static TAGS: Mutex<Option<HashMap<ProviderId, Tags>>> = Mutex::new(None);

/// Bumped when the plugins' tags change (an answer, or a plugin's answers dropped), so the
/// engine tags its index rows again (`tags_generation`).
static TAGS_GEN: AtomicU64 = AtomicU64::new(0);

/// How long a failed tags call keeps the Rust tags before it is asked again.
const TAGS_RETRY: Duration = Duration::from_secs(30);

/// Changes whenever a plugin's tags may have: the engine retags its index rows when it does.
pub fn tags_generation() -> u64 {
    TAGS_GEN.load(Ordering::SeqCst)
}

fn stamp(e: &PluginEntry) -> String {
    format!(
        "{}\n{}",
        e.hash,
        serde_json::to_string(&e.settings).unwrap_or_default()
    )
}

/// Put the serving plugins' instance and account tags on `sessions` (after `registry::finish`,
/// which gave them the Rust provider's). Never waits on a plugin: tags come from what the plugins
/// answered before; a value not asked yet keeps the Rust tag while it is asked on a thread of
/// its own, and the engine retags its rows when the answer comes (`tags_generation`).
pub fn retag<'a>(cfg: &Config, sessions: impl IntoIterator<Item = &'a mut Session>) {
    let mut served: HashMap<ProviderId, Option<Served>> = HashMap::new();
    let mut stamps: HashMap<ProviderId, String> = HashMap::new();
    let mut ask: HashMap<ProviderId, (Vec<String>, Vec<String>)> = HashMap::new();
    let mut all = TAGS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let all = all.get_or_insert_with(HashMap::new);
    for s in sessions {
        let id = s.provider;
        let Some(p) = served.entry(id).or_insert_with(|| serving(cfg, id)) else {
            continue;
        };
        let m = &p.entry.manifest;
        let t = all.entry(id).or_default();
        let now = stamps.entry(id).or_insert_with(|| stamp(&p.entry));
        if t.stamp != *now {
            // A new plugin build or settings: its earlier answers may not hold.
            *t = Tags {
                stamp: now.clone(),
                ..Tags::default()
            };
            TAGS_GEN.fetch_add(1, Ordering::SeqCst);
        }
        let want = ask.entry(id).or_default();
        let put = |cap: Capability,
                   value: Option<&String>,
                   tag: &mut Option<String>,
                   known: &Known,
                   want: &mut Vec<String>| {
            let Some(v) = value.filter(|_| m.has(cap) && tag.is_some()) else {
                return;
            };
            match known.get(v) {
                Some(Some(t)) => tag.clone_from(t),
                Some(None) => {}
                None if !want.contains(v) => want.push(v.clone()),
                None => {}
            }
        };
        put(
            Capability::Instances,
            s.instance.as_ref(),
            &mut s.instance_tag,
            &t.instances,
            &mut want.0,
        );
        put(
            Capability::Accounts,
            s.account_id.as_ref(),
            &mut s.account_tag,
            &t.accounts,
            &mut want.1,
        );
    }
    for (id, (instances, accounts)) in ask {
        let t = all.entry(id).or_default();
        let waiting = t.retry_at.is_some_and(|at| Instant::now() < at);
        if (instances.is_empty() && accounts.is_empty()) || t.asking || waiting {
            continue;
        }
        let Some(Some(p)) = served.remove(&id) else {
            continue;
        };
        t.asking = true;
        let asked = t.stamp.clone();
        let spawned = std::thread::Builder::new()
            .name("plugin-tags".into())
            .spawn(move || {
                let got = p.tags(&instances, &accounts);
                let failed = {
                    let mut all = TAGS
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let t = all.get_or_insert_with(HashMap::new).entry(id).or_default();
                    if t.stamp != asked {
                        // Asked of a build or settings since replaced (`retag` started over).
                        return;
                    }
                    t.asking = false;
                    match got {
                        Ok((i, a)) => {
                            for v in instances {
                                let tag = i.get(&v).cloned();
                                t.instances.insert(v, tag);
                            }
                            for v in accounts {
                                let tag = a.get(&v).cloned();
                                t.accounts.insert(v, tag);
                            }
                            t.retry_at = None;
                            TAGS_GEN.fetch_add(1, Ordering::SeqCst);
                            None
                        }
                        Err(e) => {
                            t.retry_at = Some(Instant::now() + TAGS_RETRY);
                            Some(e)
                        }
                    }
                };
                if let Some(e) = failed {
                    p.fell_back("tags", &e);
                }
            });
        if spawned.is_err() {
            t.asking = false;
        }
    }
}

/// The default summary template and reply format of `id`: the plugin's manifest's when it serves
/// `id` and declares `summaries`, else `None` (the registry's).
pub fn summary(cfg: &Config, id: ProviderId) -> Option<(String, ReplyFormat)> {
    serving(cfg, id)?.summary()
}

/// What `doctor` says about plugin `id`'s switch, given whether the plugin runs beside a Rust
/// reader (as its agent's reader or its shadow, so it can serve) and whether it can read its
/// agent (`switched_on_if`).
pub fn doctor_line(
    cfg: &Config,
    m: &PluginManifest,
    beside_rust: bool,
    plugin_can_read: bool,
) -> Option<String> {
    if !switched_on_if(cfg, m.id, plugin_can_read) {
        let set = cfg.plugin(m.id).and_then(|p| p.capabilities_from_plugin) == Some(false);
        return (beside_rust && registry::manifest(m.id).is_some_and(|r| !r.is_plugin())).then(
            || {
                format!(
                    "capabilities_from_plugin is off{}: the Rust reader serves prose, resume, \
                     summaries, native open, archive and tags",
                    if set {
                        ""
                    } else if super::trust::rust_reads(cfg, m.id) {
                        " (the default under reader: rust)"
                    } else {
                        " (the default while the plugin can't run)"
                    }
                )
            },
        );
    }
    if !registry::manifest(m.id).is_some_and(|r| !r.is_plugin()) {
        return Some(
            "capabilities_from_plugin is on but has no effect: no built-in provider serves this \
             agent"
                .to_owned(),
        );
    }
    Some(if beside_rust {
        format!(
            "capabilities_from_plugin is on: the plugin serves {} while it runs and isn't \
             blocked; the Rust reader is the fallback",
            serves(m).join(", ")
        )
    } else {
        "capabilities_from_plugin is on, but the plugin doesn't run beside a Rust reader: the \
         Rust provider serves"
            .to_owned()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Paths;

    fn agy_manifest() -> PluginManifest {
        let dir = crate::plugins::testkit::plugins_dir().join("first-party/agy");
        PluginManifest::read(&dir, true).unwrap()
    }

    fn config() -> Config {
        Config::defaults(&Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        })
    }

    #[test]
    fn the_switch_is_on_while_the_plugin_reads_unless_set_false() {
        use crate::model::ReaderSide;
        let agy = crate::providers::agy::ID;
        let mut cfg = config();
        // A config from before P6 (no key): on, as the plugin reads.
        assert!(switched_on_if(&cfg, agy, true));
        assert!(switched_on_if(&cfg, crate::providers::opencode::ID, true));
        // A plugin that can't run (no Deno, blocked) doesn't default on; set true it is on.
        assert!(!switched_on_if(&cfg, agy, false));
        assert!(
            doctor_line(&cfg, &agy_manifest(), true, false)
                .unwrap()
                .contains("(the default while the plugin can't run)")
        );
        cfg.plugin_mut(agy).capabilities_from_plugin = Some(false);
        assert!(!switched_on_if(&cfg, agy, true));
        assert!(
            doctor_line(&cfg, &agy_manifest(), true, true)
                .unwrap()
                .starts_with("capabilities_from_plugin is off: the Rust reader serves")
        );
        assert!(doctor_line(&cfg, &agy_manifest(), false, true).is_none());
        cfg.plugin_mut(agy).capabilities_from_plugin = Some(true);
        assert!(switched_on_if(&cfg, agy, true));
        // The rollback turns the default off; set true it stays on.
        cfg.plugin_mut(agy).reader = Some(ReaderSide::Rust);
        assert!(switched_on_if(&cfg, agy, true));
        cfg.plugin_mut(agy).capabilities_from_plugin = None;
        assert!(!switched_on_if(&cfg, agy, true));
        assert!(
            doctor_line(&cfg, &agy_manifest(), true, true)
                .unwrap()
                .contains("(the default under reader: rust)")
        );
    }

    #[test]
    fn a_failure_is_logged_by_kind_without_the_plugin_s_text() {
        let quoted = "\"a transcript line\" is not valid JSON at /home/someone/x.jsonl";
        for e in [
            CallError::Rpc {
                code: -32000,
                message: quoted.into(),
            },
            CallError::Crashed(quoted.into()),
            CallError::Backoff {
                left: Duration::from_secs(1),
                last: quoted.into(),
            },
            CallError::NoRuntime(quoted.into()),
        ] {
            let k = kind(&e);
            assert!(!k.contains("transcript") && !k.contains("/home"), "{k}");
        }
        assert_eq!(
            kind(&CallError::Rpc {
                code: -32000,
                message: quoted.into()
            }),
            "answered with an error (code -32000)"
        );
    }

    #[test]
    fn with_no_plugin_loaded_the_rust_provider_serves() {
        let agy = crate::providers::agy::ID;
        let mut cfg = config();
        cfg.plugin_mut(agy).capabilities_from_plugin = Some(true);
        // No `active::load` in this process's unit tests: nothing serves.
        assert!(serving(&cfg, agy).is_none());
        assert!(summary(&cfg, agy).is_none());
        assert!(
            doctor_line(&cfg, &agy_manifest(), false, false)
                .unwrap()
                .contains("doesn't run beside a Rust reader: the Rust provider serves")
        );
        assert_eq!(serves(&agy_manifest()), ["prose", "resume", "summaries"]);
        assert!(
            doctor_line(&cfg, &agy_manifest(), true, false)
                .unwrap()
                .contains("serves prose, resume, summaries while")
        );
        // A plugin the registry builds (no Rust provider) is never "served" by this path.
        let other = ProviderId::new("someone").unwrap();
        cfg.plugin_mut(other).capabilities_from_plugin = Some(true);
        assert!(serving(&cfg, other).is_none());
    }
}

#[cfg(test)]
#[path = "serve_tests.rs"]
mod parity;
