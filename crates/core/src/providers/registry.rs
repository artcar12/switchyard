//! The provider registry (plugin design §5 to §9): one manifest per provider, saying what the
//! rest of the app may know about it. Nothing outside `providers` names an agent; it asks the
//! registry for the manifest of a session's provider and goes by its metadata and capabilities.
//!
//! The first-party Rust providers have static manifests shaped like a plugin's
//! `switchyard-plugin.json`; P2 (SY-44.3) adds the manifests of the plugins that may load
//! (`set_plugins`, from `plugins::active`). Registry order is `FIRST_PARTY` order, then the rest
//! by id (`ProviderId`'s `Ord`). `generation` changes whenever the plugin set does, so the engine
//! knows to build providers again.
//!
//! A provider is on unless the config turns it off (`plugins.<id>.enabled`); a first-party one
//! with no `enabled` key is on (§8). Rows of a provider that is off, or that no manifest claims,
//! are kept in the store and hidden (§9).

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use super::{FIRST_PARTY, SessionProvider, agy, claude_code, opencode};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

use crate::model::{Config, OpenTarget, ProviderId, Session};

/// What a provider can do beyond listing sessions (plugin design §7). The UI and the api key off
/// these and each row's routing fields, never off a provider id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, TS)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// Sessions resume in a terminal with the provider's CLI.
    Resume,
    /// Sessions open in the agent's own app.
    NativeOpen,
    /// Sessions can be archived.
    Archive,
    /// Rows carry the app instance holding the session.
    Instances,
    /// Rows carry the account the session belongs to.
    Accounts,
    /// Idle sessions without a process still count as present.
    Dormant,
    /// Rows carry the agent's own "needs you" wording.
    NeedsAction,
    /// The provider's CLI can run a summary template.
    Summaries,
    /// Rows carry the session that started them (`Session::parent_id`).
    Linked,
}

/// How a summary run's reply (the program's stdout) is read (plugin design §2,
/// `summaries::reply`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReplyFormat {
    /// The reply is the text.
    Text,
    /// A JSON result envelope (`{"type": "result", "result": …}`, as `claude -p --output-format
    /// json` prints) around the text; an error envelope is the provider's error.
    JsonEnvelope,
}

/// The kind of value a provider setting holds (§5 Package).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingKind {
    /// One path; `~/` expands to the home dir.
    Path,
    /// A list of paths, or null for the provider's own discovery.
    Paths,
}

/// One entry of a manifest's `settings`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SettingDef {
    pub name: &'static str,
    pub kind: SettingKind,
}

/// How a kind of source tag (instance or account) is worded (§7 `instances`, `accounts`).
/// `{source}` in `name`, `hint` and `detail` stands for the tag's value (the UI shows an account id
/// by its first 8 characters).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, TS)]
pub struct TagWording {
    /// The legend's heading for the kind ("Desktop instance: one character").
    pub title: String,
    /// When the kind shows and how its tag is made.
    pub rule: String,
    /// What one tag stands for.
    pub name: String,
    /// The same in a few words, for a tile's tooltip ("desktop instance {source}").
    pub hint: String,
    /// A sentence about one tag's sessions.
    pub detail: String,
    /// `detail` for particular values, by value.
    pub details: Vec<(String, String)>,
}

/// Archives (true) or unarchives the session a record file names.
pub type ArchiveFn = fn(&Path, bool) -> Result<(), ArchiveFailure>;

/// An archive that was refused or failed: the api's status, code and detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveFailure {
    pub status: u16,
    pub code: &'static str,
    pub detail: String,
}

/// A provider's manifest (plugin design §5 Package): its metadata, capabilities and defaults.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub id: ProviderId,
    /// Shown wherever the agent is named ("Claude Code").
    pub name: &'static str,
    /// The agent tag on tiles ("CC").
    pub tag: &'static str,
    /// The agent's colour, `#rrggbb`.
    pub color: &'static str,
    pub capabilities: &'static [Capability],
    /// The program `resume` and default summaries run (`cli.program`).
    pub cli_program: &'static str,
    /// The app sessions open in, with `native_open` ("Claude"), for the UI's wording.
    pub app_name: Option<&'static str>,
    /// The summary template used while the config sets none (a whole command line); empty: none.
    pub summary_template: &'static str,
    pub summary_reply: ReplyFormat,
    /// Folders under a repo that hold worktrees of it, folded into the repo for the project rule
    /// (§8 `worktree_dirs`).
    pub worktree_dirs: &'static [&'static str],
    /// Process names the provider matches in the process table (§5 `processes`).
    pub processes: &'static [&'static str],
    pub settings: &'static [SettingDef],
    /// Labels for row fields the UI shows without interpreting (§6 `ext`), by field.
    pub ext_labels: &'static [(&'static str, &'static str)],
    /// The instance tag for an instance name (§7 `instances`).
    pub instance_tag: Option<fn(&str) -> String>,
    /// The account tag for an account id (§7 `accounts`).
    pub account_tag: Option<fn(&str) -> String>,
    pub instance_wording: Option<fn() -> TagWording>,
    pub account_wording: Option<fn() -> TagWording>,
    /// Archives (true) or unarchives a session through its record file (§7 `archive`).
    pub archive: Option<ArchiveFn>,
    /// How the provider is built.
    pub builder: Build,
}

/// How a manifest's provider is built.
#[derive(Debug, Clone, Copy)]
pub enum Build {
    /// A Rust provider, from the resolved config.
    Native(fn(&Config) -> Box<dyn SessionProvider>),
    /// A plugin run by the plugin host (`plugins::provider`).
    Plugin,
}

impl Manifest {
    pub fn has(&self, c: Capability) -> bool {
        self.capabilities.contains(&c)
    }

    /// The provider, built from the resolved config.
    pub fn build(&self, cfg: &Config) -> Box<dyn SessionProvider> {
        match self.builder {
            Build::Native(f) => f(cfg),
            Build::Plugin => crate::plugins::provider::build(self.id, cfg),
        }
    }

    pub fn is_plugin(&self) -> bool {
        matches!(self.builder, Build::Plugin)
    }
}

/// The plugins' manifests, by id, each with the key it was set with (its permission hash).
static PLUGINS: RwLock<Vec<(&'static Manifest, String)>> = RwLock::new(Vec::new());
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Set the plugins the registry has (`plugins::active`): those that may load, each with a key
/// that changes when it must be built again (its permission hash). A plugin whose key is
/// unchanged keeps its manifest. Bumps `generation` when anything changed.
pub fn set_plugins(list: Vec<(Manifest, String)>) {
    let mut cur = PLUGINS.write().unwrap_or_else(PoisonError::into_inner);
    let mut next: Vec<(&'static Manifest, String)> = Vec::new();
    for (m, key) in list {
        if FIRST_PARTY.contains(&m.id) || next.iter().any(|(n, _)| n.id == m.id) {
            continue;
        }
        match cur.iter().find(|(c, k)| c.id == m.id && *k == key) {
            Some(kept) => next.push(kept.clone()),
            // Manifests are leaked: a plugin set changes only on an approval or a folder change.
            None => next.push((Box::leak(Box::new(m)), key)),
        }
    }
    next.sort_by_key(|(m, _)| m.id);
    let same = next.len() == cur.len()
        && next
            .iter()
            .zip(cur.iter())
            .all(|((a, ka), (b, kb))| std::ptr::eq(*a, *b) && ka == kb);
    if !same {
        *cur = next;
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
}

/// The first-party agents whose plugin is their reader (P6 swap, SY-44.7.2), each with its
/// plugin's permission hash: set by `plugins::active::load`, read when the engine builds a
/// first-party provider (`plugins::paired::build`). Their manifests stay the compiled-in ones.
static READERS: RwLock<Vec<(ProviderId, String)>> = RwLock::new(Vec::new());

/// Set the first-party agents whose plugin reads them (`plugins::active`). Bumps `generation`
/// when the set or a plugin's hash changed, so the engine builds those providers again.
pub fn set_readers(mut list: Vec<(ProviderId, String)>) {
    list.retain(|(id, _)| FIRST_PARTY.contains(id));
    list.sort();
    list.dedup_by(|a, b| a.0 == b.0);
    let mut cur = READERS.write().unwrap_or_else(PoisonError::into_inner);
    if *cur != list {
        *cur = list;
        GENERATION.fetch_add(1, Ordering::SeqCst);
    }
}

/// The first-party agents whose plugin reads them, with the plugin's hash.
pub fn readers() -> Vec<(ProviderId, String)> {
    READERS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Whether first-party agent `id`'s plugin reads it (`set_readers`).
pub fn plugin_reads(id: ProviderId) -> bool {
    READERS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|(r, _)| *r == id)
}

/// Changes whenever the plugin set does.
pub fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// The plugins in the registry, by id, with their keys.
pub fn plugin_keys() -> Vec<(ProviderId, String)> {
    PLUGINS
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .map(|(m, k)| (m.id, k.clone()))
        .collect()
}

/// Every manifest the registry has, in registry order.
pub fn manifests() -> Vec<&'static Manifest> {
    let plugins = PLUGINS.read().unwrap_or_else(PoisonError::into_inner);
    MANIFESTS
        .iter()
        .chain(plugins.iter().map(|(m, _)| *m))
        .collect()
}

/// The manifest of provider `id`; `None` when no provider claims it.
pub fn manifest(id: ProviderId) -> Option<&'static Manifest> {
    MANIFESTS.iter().find(|m| m.id == id).or_else(|| {
        PLUGINS
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|(m, _)| m.id == id)
            .map(|(m, _)| *m)
    })
}

/// Whether provider `id` is on in `cfg`: a provider no manifest claims is off; a first-party one
/// is on unless `plugins.<id>.enabled` is false.
pub fn enabled(cfg: &Config, id: ProviderId) -> bool {
    manifest(id).is_some() && cfg.plugin(id).and_then(|p| p.enabled).unwrap_or(true)
}

/// The manifests of the providers on in `cfg`, in registry order.
pub fn enabled_manifests(cfg: &Config) -> impl Iterator<Item = &'static Manifest> + '_ {
    manifests().into_iter().filter(|m| enabled(cfg, m.id))
}

/// The ids of the providers on in `cfg`, in registry order.
pub fn enabled_ids(cfg: &Config) -> Vec<ProviderId> {
    enabled_manifests(cfg).map(|m| m.id).collect()
}

/// The providers on in `cfg`, built, in registry order.
pub fn build_enabled(cfg: &Config) -> Vec<Box<dyn SessionProvider>> {
    enabled_manifests(cfg).map(|m| m.build(cfg)).collect()
}

/// The process names of the providers on in `cfg` (§5 `processes`), each once.
pub fn processes(cfg: &Config) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for m in enabled_manifests(cfg) {
        for p in m.processes {
            if !out.contains(p) {
                out.push(p);
            }
        }
    }
    out
}

/// The default `worktree_dirs` (§8): the union of the enabled manifests', each once.
pub fn default_worktree_dirs(cfg: &Config) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in enabled_manifests(cfg) {
        for d in m.worktree_dirs {
            if !out.iter().any(|o| o == d) {
                out.push((*d).to_owned());
            }
        }
    }
    out
}

/// The host's part of a row (plugin design §6): its routing checked against its provider's
/// capabilities (a provider no manifest claims has none), and its instance and account tags made
/// by its provider. The engine calls it on every row it takes in.
pub fn finish(s: &mut Session) {
    let m = manifest(s.provider);
    let has = |c: Capability| m.is_some_and(|m| m.has(c));
    let allowed = match s.open_via {
        // A plugin's native link has no call to open it before its agent is ported (the
        // opener builds Claude's deep links only), so its rows open in a terminal or not at all.
        OpenTarget::Native => has(Capability::NativeOpen) && !m.is_some_and(Manifest::is_plugin),
        OpenTarget::Terminal => has(Capability::Resume),
        OpenTarget::None => true,
    };
    if !allowed {
        s.open_via = OpenTarget::None;
    }
    s.archivable &= has(Capability::Archive) && m.is_some_and(|m| m.archive.is_some());
    s.dormant_eligible &= has(Capability::Dormant);
    if !has(Capability::Linked) {
        s.parent_id = None;
    }
    // A Rust provider makes the tag from the value; a plugin's row carries its own (§7).
    let tag = |cap: Capability,
               f: Option<fn(&str) -> String>,
               value: Option<&str>,
               own: Option<String>| {
        if !has(cap) {
            return None;
        }
        match f {
            Some(f) => value.map(f),
            None => own.filter(|_| m.is_some_and(Manifest::is_plugin)),
        }
    };
    s.instance_tag = tag(
        Capability::Instances,
        m.and_then(|m| m.instance_tag),
        s.instance.as_deref(),
        s.instance_tag.take(),
    );
    s.account_tag = tag(
        Capability::Accounts,
        m.and_then(|m| m.account_tag),
        s.account_id.as_deref(),
        s.account_tag.take(),
    );
}

/// A Rust provider's instance and account tags for `s` again, as `finish` makes them, over the
/// ones a plugin serving its capabilities gave (`plugins::serve::retag`). A row of a plugin
/// provider, or of no provider, keeps its own.
pub fn rust_tags(s: &mut Session) {
    let Some(m) = manifest(s.provider).filter(|m| !m.is_plugin()) else {
        return;
    };
    s.instance_tag = m
        .instance_tag
        .filter(|_| m.has(Capability::Instances))
        .and_then(|f| s.instance.as_deref().map(f));
    s.account_tag = m
        .account_tag
        .filter(|_| m.has(Capability::Accounts))
        .and_then(|f| s.account_id.as_deref().map(f));
}

/// A provider's name for the UI and messages: its manifest's, else its id.
pub fn name_of(id: ProviderId) -> &'static str {
    manifest(id).map_or(id.as_str(), |m| m.name)
}

static MANIFESTS: [Manifest; 3] = [claude_code::MANIFEST, opencode::MANIFEST, agy::MANIFEST];

const _: () = {
    // The manifests are in `FIRST_PARTY` order.
    let mut i = 0;
    while i < FIRST_PARTY.len() {
        let (a, b) = (
            MANIFESTS[i].id.as_str().as_bytes(),
            FIRST_PARTY[i].as_str().as_bytes(),
        );
        assert!(a.len() == b.len());
        let mut j = 0;
        while j < a.len() {
            assert!(a[j] == b[j]);
            j += 1;
        }
        i += 1;
    }
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Paths;

    fn config() -> Config {
        Config::defaults(&Paths {
            home: "/home/u".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        })
    }

    #[test]
    fn manifests_are_in_registry_order_and_build_their_own_provider() {
        let ids: Vec<ProviderId> = manifests().iter().map(|m| m.id).collect();
        assert_eq!(ids, FIRST_PARTY.to_vec());
        let cfg = config();
        for m in manifests() {
            assert_eq!(m.build(&cfg).provider(), m.id);
            assert!(!m.name.is_empty() && !m.tag.is_empty() && m.color.starts_with('#'));
        }
    }

    #[test]
    fn first_party_providers_are_on_without_an_enabled_key_and_off_when_set_false() {
        let mut cfg = config();
        assert_eq!(enabled_ids(&cfg), FIRST_PARTY.to_vec());
        cfg.plugin_mut(opencode::ID).enabled = Some(false);
        assert_eq!(enabled_ids(&cfg), vec![claude_code::ID, agy::ID]);
        assert!(!enabled(&cfg, ProviderId::new("nobody").unwrap()));
        assert!(!processes(&cfg).contains(&"opencode"));
        assert!(processes(&config()).contains(&"opencode"));
    }

    #[test]
    fn finish_keeps_a_parent_only_for_a_provider_with_linked() {
        let row = |provider| Session {
            provider,
            parent_id: Some("parent-1".into()),
            ..crate::model::tests::sample_session()
        };
        let mut s = row(claude_code::ID);
        finish(&mut s);
        assert_eq!(s.parent_id.as_deref(), Some("parent-1"));
        for p in [opencode::ID, agy::ID, ProviderId::new("nobody").unwrap()] {
            let mut s = row(p);
            finish(&mut s);
            assert_eq!(s.parent_id, None, "{p}");
        }
    }

    /// `rust_tags` gives back what `finish` made, over tags a plugin set; a row of a provider
    /// with no Rust manifest keeps its own.
    #[test]
    fn rust_tags_are_finish_s_tags() {
        let mut s = Session {
            provider: claude_code::ID,
            instance: Some("Claude-work".into()),
            account_id: Some("acct-1".into()),
            ..crate::model::tests::sample_session()
        };
        finish(&mut s);
        let made = (s.instance_tag.clone(), s.account_tag.clone());
        assert!(made.0.is_some() && made.1.is_some());
        s.instance_tag = Some("plugin".into());
        s.account_tag = None;
        rust_tags(&mut s);
        assert_eq!((s.instance_tag, s.account_tag), made);
        let mut other = Session {
            provider: ProviderId::new("nobody").unwrap(),
            instance_tag: Some("own".into()),
            ..crate::model::tests::sample_session()
        };
        rust_tags(&mut other);
        assert_eq!(other.instance_tag.as_deref(), Some("own"));
    }
}
