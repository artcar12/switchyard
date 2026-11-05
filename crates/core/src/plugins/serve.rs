//! The plugin-served path for first-party agents (SY-44.7.1, P6 prep; plugin design §7, §14 P6).
//!
//! While a Rust provider serves an agent, its first-party plugin runs beside it as a shadow
//! (`trust::State::Shadow`): registered with the plugin host, never with the registry. With
//! `plugins.<id>.capabilities_from_plugin: true` that plugin also serves the agent's
//! capabilities that go through a call rather than through the rows:
//!
//! - prose: the session drawer's turns and a summary's (`prose`; a plugin without it falls back);
//! - resume: Open's terminal resume (`resume`, with the manifest's `cli.program`; a manifest
//!   without them leaves it to the Rust provider);
//! - summaries: the default template (`cli.program` and `summary.args`) and the reply format;
//! - native open: the deep link (`openNative`), opened only when it starts with one of the
//!   manifest's `native_open` schemes.
//!
//! The calls go to the plugin's own `serve` context (as does the shadow's prose sample), so a slow
//! one never unloads the `main` and `index` contexts the shadow compares. The rows, archive and
//! the instance and account tags stay the Rust provider's until the Claude
//! plugin can serve them (SY-44.7.1 after SY-44.6). The switch is off by default and host-owned:
//! it rebuilds nothing and is read per call. The Rust provider stays the default and the
//! fallback: with the switch off, the plugin not loaded or blocked, or a call failing (logged,
//! without session text), the answer is the Rust provider's. A plugin that answers "none" (no
//! resume, no link) is an answer, not a failure: the session then can't be resumed or opened.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::host::{CallError, Ctx, Host, PluginEntry};
use super::manifest::PluginManifest;
use crate::engine::Row;
use crate::model::{Config, OpenTarget, ProviderId, Session};
use crate::providers::registry::{self, Capability, ReplyFormat};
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
    ] {
        if m.has(c) {
            out.push(what);
        }
    }
    out
}

/// Whether the config turns the switch on for `id` (whether or not a plugin can serve it).
pub fn switched_on(cfg: &Config, id: ProviderId) -> bool {
    cfg.plugin(id).and_then(|p| p.capabilities_from_plugin) == Some(true)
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
        let err =
            |e: CallError| ProviderError::Format(format!("plugin {}: {}", self.id(), kind(&e)));
        self.host
            .load_for(self.id().as_str(), Ctx::Serve, LOAD_WAIT)
            .map_err(err)?;
        self.host
            .call(self.id().as_str(), Ctx::Serve, method, params, d)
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

    /// The session's newest turns, from the plugin's `prose`, within `limits`.
    pub fn prose_tail(&self, id: &str, limits: TailLimits) -> Result<ProseTail, ProviderError> {
        let v = self.call(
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

/// The default summary template and reply format of `id`: the plugin's manifest's when it serves
/// `id` and declares `summaries`, else `None` (the registry's).
pub fn summary(cfg: &Config, id: ProviderId) -> Option<(String, ReplyFormat)> {
    serving(cfg, id)?.summary()
}

/// What `doctor` says about plugin `id`'s switch, given whether the plugin is in shadow state
/// (beside a Rust provider, so it can serve): `None` when the switch is off.
pub fn doctor_line(cfg: &Config, m: &PluginManifest, shadow: bool) -> Option<String> {
    if !switched_on(cfg, m.id) {
        return None;
    }
    if !registry::manifest(m.id).is_some_and(|r| !r.is_plugin()) {
        return Some(
            "capabilities_from_plugin is on but has no effect: no built-in provider serves this \
             agent"
                .to_owned(),
        );
    }
    Some(if shadow {
        format!(
            "capabilities_from_plugin is on: the plugin serves {} while it runs and isn't \
             blocked; the Rust provider is the fallback",
            serves(m).join(", ")
        )
    } else {
        "capabilities_from_plugin is on, but the plugin isn't in shadow state beside a Rust \
         provider: the Rust provider serves"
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
    fn the_switch_is_off_unless_set_true() {
        let agy = crate::providers::agy::ID;
        let mut cfg = config();
        assert!(!switched_on(&cfg, agy));
        cfg.plugin_mut(agy).capabilities_from_plugin = Some(false);
        assert!(!switched_on(&cfg, agy));
        assert!(doctor_line(&cfg, &agy_manifest(), true).is_none());
        cfg.plugin_mut(agy).capabilities_from_plugin = Some(true);
        assert!(switched_on(&cfg, agy));
        assert!(!switched_on(&cfg, crate::providers::opencode::ID));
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
            doctor_line(&cfg, &agy_manifest(), false)
                .unwrap()
                .contains("the Rust provider serves")
        );
        assert_eq!(serves(&agy_manifest()), ["prose", "resume", "summaries"]);
        assert!(
            doctor_line(&cfg, &agy_manifest(), true)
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
