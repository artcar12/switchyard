//! Shadow mode (plugin design §11 P2): a plugin reader run next to the Rust provider for the same
//! agent, its rows compared with the Rust provider's and never shown or stored. Shadow runs read
//! real agent data, so the report is counts only: rows on one side only, and per field how many
//! rows differ. No id, path or value is ever printed.

use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;
use serde_json::Value;

use crate::model::Session;

/// Fields left out of the comparison: the provider id differs by design, and the host sets these
/// itself the same way for both.
const SKIP: &[&str] = &["provider", "machine", "instance_tag", "account_tag"];

/// What a shadow run found, as counts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ShadowReport {
    /// Rows with the same id on both sides.
    pub both: usize,
    /// Rows only the Rust provider has.
    pub only_rust: usize,
    /// Rows only the plugin has.
    pub only_plugin: usize,
    /// Of the rows on both sides, those with any difference.
    pub differ: usize,
    /// Per field, how many rows on both sides differ in it.
    pub fields: BTreeMap<String, usize>,
    /// Rows reported again under an id already seen on the same side (either side).
    pub duplicates: usize,
}

impl ShadowReport {
    pub fn clean(&self) -> bool {
        self.only_rust == 0 && self.only_plugin == 0 && self.differ == 0 && self.duplicates == 0
    }
}

fn fields(s: &Session) -> BTreeMap<String, Value> {
    let mut out: BTreeMap<String, Value> = match serde_json::to_value(s) {
        Ok(Value::Object(o)) => o
            .into_iter()
            .filter(|(k, _)| !SKIP.contains(&k.as_str()))
            .collect(),
        _ => BTreeMap::new(),
    };
    // Kept out of the row's JSON form, but a reader must get it right (holds clear on it).
    out.insert("last_prompt_at".into(), serde_json::json!(s.last_prompt_at));
    out
}

/// Compare the Rust provider's rows with the plugin's, by id.
pub fn compare(rust: &[Session], plugin: &[Session]) -> ShadowReport {
    compare_with(rust, plugin, |_| None, |_| None)
}

/// `compare`, each row with one more field from its own side (`extra` of the Rust row, of the
/// plugin's), compared as a field of that name: what a capability call answers for the row, such
/// as its resume command (P6 prep). `None` leaves the field out on that side.
pub fn compare_with(
    rust: &[Session],
    plugin: &[Session],
    rust_extra: impl Fn(&Session) -> Option<(&'static str, Value)>,
    plugin_extra: impl Fn(&Session) -> Option<(&'static str, Value)>,
) -> ShadowReport {
    let by_id = |rows: &[Session],
                 extra: &dyn Fn(&Session) -> Option<(&'static str, Value)>|
     -> BTreeMap<String, BTreeMap<String, Value>> {
        rows.iter()
            .map(|s| {
                let mut f = fields(s);
                if let Some((k, v)) = extra(s) {
                    f.insert(k.to_owned(), v);
                }
                (s.id.clone(), f)
            })
            .collect()
    };
    let (rust_extra, plugin_extra) = (&rust_extra, &plugin_extra);
    let (r, p) = (by_id(rust, rust_extra), by_id(plugin, plugin_extra));
    let mut out = ShadowReport {
        duplicates: rust.len() - r.len() + plugin.len() - p.len(),
        ..ShadowReport::default()
    };
    for (id, rf) in &r {
        let Some(pf) = p.get(id) else {
            out.only_rust += 1;
            continue;
        };
        out.both += 1;
        let keys: BTreeSet<&String> = rf.keys().chain(pf.keys()).collect();
        let mut any = false;
        for k in keys {
            if rf.get(k) != pf.get(k) {
                any = true;
                *out.fields.entry(k.clone()).or_default() += 1;
            }
        }
        out.differ += usize::from(any);
    }
    out.only_plugin = p.keys().filter(|id| !r.contains_key(*id)).count();
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ProviderId;
    use crate::model::tests::sample_session;

    #[test]
    fn a_pair_built_to_differ_is_counted_by_side_and_field() {
        let rust = |id: &str, title: &str| Session {
            id: id.into(),
            title: Some(title.into()),
            ..sample_session()
        };
        let plugin = |id: &str, title: &str| Session {
            provider: ProviderId::new("shadow_ts").unwrap(),
            machine: "elsewhere".into(),
            ..rust(id, title)
        };
        let r = compare(
            &[rust("a", "same"), rust("b", "rust"), rust("c", "only rust")],
            &[
                plugin("a", "same"),
                Session {
                    turns: 99,
                    ..plugin("b", "plugin")
                },
                plugin("d", "only plugin"),
            ],
        );
        assert_eq!(
            r,
            ShadowReport {
                both: 2,
                only_rust: 1,
                only_plugin: 1,
                differ: 1,
                fields: [("title".to_owned(), 1), ("turns".to_owned(), 1)].into(),
                duplicates: 0,
            }
        );
        assert!(!r.clean());
        let text = serde_json::to_string(&r).unwrap();
        for leaked in ["same", "only rust", "only plugin", "\"a\"", "\"b\""] {
            assert!(!text.contains(leaked), "{leaked} in {text}");
        }
        assert!(compare(&[rust("a", "x")], &[plugin("a", "x")]).clean());
        let mut later = plugin("a", "x");
        later.last_prompt_at = Some(5);
        assert_eq!(
            compare(&[rust("a", "x")], &[later]).fields,
            [("last_prompt_at".to_owned(), 1)].into()
        );
        let twice = compare(&[rust("a", "x")], &[plugin("a", "x"), plugin("a", "x")]);
        assert_eq!(twice.duplicates, 1);
        assert!(!twice.clean());
    }
}
