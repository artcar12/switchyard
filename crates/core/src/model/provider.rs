//! A provider's id (plugin design §6): a string matching `^[a-z][a-z0-9_]{1,31}$`. Every agent
//! is named by its id; the core holds no list of them (`providers::registry` does).
//!
//! Ids are interned: each distinct id is leaked once, so a `ProviderId` is `Copy` and compares
//! and hashes by its text. Only valid ids are interned, and they come from the registry, the
//! config file and the store, so the set stays small.
//!
//! Order is the registry's (§6): the first-party providers first, in `providers::FIRST_PARTY`
//! order, then the rest by id. Rows, maps and the summary fallback sort by it.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::fmt;
use std::sync::Mutex;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use ts_rs::TS;

/// Which coding agent a session belongs to: a provider's id (plugin design §6).
#[derive(Clone, Copy, PartialEq, Eq, Hash, TS)]
#[ts(type = "string")]
pub struct ProviderId(&'static str);

/// The longest id, in bytes.
pub const PROVIDER_ID_MAX: usize = 32;

/// Whether `s` is a valid provider id: `^[a-z][a-z0-9_]{1,31}$`.
pub const fn valid_provider_id(s: &str) -> bool {
    let b = s.as_bytes();
    if b.len() < 2 || b.len() > PROVIDER_ID_MAX || !b[0].is_ascii_lowercase() {
        return false;
    }
    let mut i = 1;
    while i < b.len() {
        let c = b[i];
        if !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_') {
            return false;
        }
        i += 1;
    }
    true
}

static INTERNED: Mutex<Option<HashSet<&'static str>>> = Mutex::new(None);

impl ProviderId {
    /// A built-in id. Panics (at compile time in a `const`) when it isn't valid.
    pub const fn from_static(s: &'static str) -> ProviderId {
        assert!(valid_provider_id(s), "invalid provider id");
        ProviderId(s)
    }

    /// `s` as an id; `None` when it isn't a valid one.
    pub fn new(s: &str) -> Option<ProviderId> {
        if !valid_provider_id(s) {
            return None;
        }
        let mut set = INTERNED.lock().unwrap_or_else(|p| p.into_inner());
        let set = set.get_or_insert_with(HashSet::new);
        if let Some(&known) = set.get(s) {
            return Some(ProviderId(known));
        }
        let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
        set.insert(leaked);
        Some(ProviderId(leaked))
    }

    /// The id as written (`claude_code`, `opencode`, `agy`, ...).
    pub const fn as_str(self) -> &'static str {
        self.0
    }

    /// Its place in registry order: first-party providers by their place in
    /// `providers::FIRST_PARTY`, every other id after them.
    fn rank(self) -> usize {
        crate::providers::FIRST_PARTY
            .iter()
            .position(|p| p.0 == self.0)
            .unwrap_or(usize::MAX)
    }
}

impl Ord for ProviderId {
    fn cmp(&self, other: &Self) -> Ordering {
        self.rank()
            .cmp(&other.rank())
            .then_with(|| self.0.cmp(other.0))
    }
}

impl PartialOrd for ProviderId {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl fmt::Debug for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl Serialize for ProviderId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for ProviderId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = std::borrow::Cow::<'de, str>::deserialize(d)?;
        ProviderId::new(&s).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "invalid provider id {s:?} (lowercase letters, digits and _, 2 to 32, starting \
                 with a letter)"
            ))
        })
    }
}

impl std::str::FromStr for ProviderId {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        ProviderId::new(s).ok_or_else(|| format!("invalid provider id {s:?}"))
    }
}

/// A session's identity (plugin design §6): its provider and its id. Written `provider:id` in the
/// store's user meta, the CLI and the UI's keys.
pub fn session_ref(provider: ProviderId, id: &str) -> String {
    format!("{provider}:{id}")
}

/// A `provider:id` session ref split into its parts; `None` for a bare id (no `:`, or the part
/// before the first `:` isn't a valid provider id).
pub fn parse_session_ref(r: &str) -> Option<(ProviderId, &str)> {
    let (p, id) = r.split_once(':')?;
    Some((ProviderId::new(p)?, id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_validated() {
        for ok in [
            "claude_code",
            "opencode",
            "agy",
            "ab",
            "a1_",
            &"a".repeat(32),
        ] {
            assert!(ProviderId::new(ok).is_some(), "{ok}");
        }
        for bad in [
            "",
            "a",
            "Agy",
            "1ab",
            "_ab",
            "a-b",
            "a b",
            "a:b",
            &"a".repeat(33),
        ] {
            assert!(ProviderId::new(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn ids_serialise_as_their_text_and_bad_ones_are_refused() {
        let p: ProviderId = serde_json::from_str("\"opencode\"").unwrap();
        assert_eq!(p.as_str(), "opencode");
        assert_eq!(serde_json::to_string(&p).unwrap(), "\"opencode\"");
        assert!(serde_json::from_str::<ProviderId>("\"Open Code\"").is_err());
        assert_eq!(ProviderId::new("agy"), ProviderId::new("agy"));
    }

    #[test]
    fn order_is_the_registry_order_then_by_id() {
        let ids = |v: &[&str]| -> Vec<ProviderId> {
            v.iter().map(|s| ProviderId::new(s).unwrap()).collect()
        };
        let mut v = ids(&["zed", "agy", "aider", "opencode", "claude_code"]);
        v.sort();
        assert_eq!(v, ids(&["claude_code", "opencode", "agy", "aider", "zed"]));
    }

    #[test]
    fn session_refs_round_trip_and_bare_ids_are_none() {
        let p = ProviderId::new("agy").unwrap();
        assert_eq!(session_ref(p, "x:y"), "agy:x:y");
        assert_eq!(parse_session_ref("agy:x:y"), Some((p, "x:y")));
        assert_eq!(parse_session_ref("0f3c-uuid"), None);
        assert_eq!(parse_session_ref("Not An Id:x"), None);
    }
}
