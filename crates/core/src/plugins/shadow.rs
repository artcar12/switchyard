//! Shadow mode (plugin design §11 P2): a plugin reader run next to the Rust provider for the same
//! agent, its rows compared with the Rust provider's and never shown or stored. Shadow runs read
//! real agent data, so the report is counts: rows on one side only, and per field how many
//! rows differ, with the first few differing values of each field reduced to their shape
//! (`reduced`), so a report says which way a field differs. No id, path or text is ever kept.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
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
    /// Per field, the first `SAMPLES` differing values, reduced (`reduced`).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub samples: BTreeMap<String, Vec<Sample>>,
}

/// How many differing values a report, or a run's counts, keeps per field.
pub const SAMPLES: usize = 3;

/// One row's differing field, each side's value reduced (`reduced`): which way it differs
/// (null on one side, a later time, a longer text), never what it says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sample {
    pub rust: Value,
    pub plugin: Value,
}

impl Sample {
    /// Each side's value of `field` of the row `id`, reduced; `cwd` is that side's row's.
    pub fn of(
        field: &str,
        id: &str,
        rust: (Option<&Value>, Option<&str>),
        plugin: (Option<&Value>, Option<&str>),
    ) -> Sample {
        let side = |(v, cwd): (Option<&Value>, Option<&str>)| {
            v.map_or(Value::Null, |v| reduced(field, v, id, cwd))
        };
        Sample {
            rust: side(rust),
            plugin: side(plugin),
        }
    }
}

/// Fields whose text is a fixed vocabulary the host or reader defines (a kind, a target, an
/// outcome), never the user's: kept as they are.
const VOCABULARY: &[&str] = &[
    "kind",
    "open_via",
    "class",
    "project_source",
    "outcome",
    "error_kind",
    "entrypoint",
    "status",
];

/// `v` (field `field` of row `id`, whose cwd is `cwd`) with nothing of the session in it: the row's
/// id is `<id>`, its cwd `<cwd>`, another path `<path>`, an option in a resume command
/// (`--resume`) stays, other text is
/// `<text N>` (N characters); numbers, booleans and null stay, as do a vocabulary field's words
/// and an object's keys (field names).
pub fn reduced(field: &str, v: &Value, id: &str, cwd: Option<&str>) -> Value {
    match v {
        Value::String(s) if s == id => Value::from("<id>"),
        Value::String(s) if cwd.is_some_and(|c| !c.is_empty() && c == s) => Value::from("<cwd>"),
        Value::String(s) if VOCABULARY.contains(&field) && s.len() <= 32 => v.clone(),
        Value::String(s)
            if field == "resume"
                && s.starts_with("--")
                && s.len() <= 32
                && s[2..]
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-') =>
        {
            v.clone()
        }
        Value::String(s) if s.starts_with('/') || s.starts_with('~') || s.contains('\\') => {
            Value::from("<path>")
        }
        Value::String(s) => Value::from(format!("<text {}>", s.chars().count())),
        Value::Array(a) => Value::Array(a.iter().map(|x| reduced(field, x, id, cwd)).collect()),
        Value::Object(o) => Value::Object(
            o.iter()
                .map(|(k, x)| (k.clone(), reduced(field, x, id, cwd)))
                .collect(),
        ),
        _ => v.clone(),
    }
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
        let cwd =
            |f: &BTreeMap<String, Value>| f.get("cwd").and_then(Value::as_str).map(str::to_owned);
        let (rc, pc) = (cwd(rf), cwd(pf));
        let mut any = false;
        for k in keys {
            if rf.get(k) != pf.get(k) {
                any = true;
                *out.fields.entry(k.clone()).or_default() += 1;
                let kept = out.samples.entry(k.clone()).or_default();
                if kept.len() < SAMPLES {
                    kept.push(Sample::of(
                        k,
                        id,
                        (rf.get(k), rc.as_deref()),
                        (pf.get(k), pc.as_deref()),
                    ));
                }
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
    use serde_json::json;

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
                samples: [
                    (
                        "title".to_owned(),
                        vec![Sample {
                            rust: json!("<text 4>"),
                            plugin: json!("<text 6>"),
                        }]
                    ),
                    (
                        "turns".to_owned(),
                        vec![Sample {
                            rust: json!(sample_session().turns),
                            plugin: json!(99),
                        }]
                    ),
                ]
                .into(),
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

    #[test]
    fn a_sample_keeps_the_shape_of_a_value_and_none_of_its_text() {
        let id = "0f0e-4c1d";
        let cwd = "/home/someone/src/secret-repo";
        let r = |field: &str, v: Value| reduced(field, &v, id, Some(cwd));
        assert_eq!(
            r(
                "resume",
                json!({"argv": ["/usr/local/bin/claude", "--resume", id], "cwd": cwd})
            ),
            json!({"argv": ["<path>", "--resume", "<id>"], "cwd": "<cwd>"})
        );
        assert_eq!(r("resume", json!(["claude"])), json!(["<text 6>"]));
        assert_eq!(r("kind", json!("code")), json!("code"));
        assert_eq!(r("first_prompt", json!("--secret")), json!("<text 8>"));
        assert_eq!(r("title", json!("code")), json!("<text 4>"));
        assert_eq!(r("branch", json!("feat/secret")), json!("<text 11>"));
        assert_eq!(
            r("last", json!(1_700_000_000_123_i64)),
            json!(1_700_000_000_123_i64)
        );
        assert_eq!(r("needs_user", json!(true)), json!(true));
        assert_eq!(r("summary", Value::Null), Value::Null);
        // At most `SAMPLES` per field, a missing value as null.
        let rows = |n: usize, t: &str| -> Vec<Session> {
            (0..n)
                .map(|i| Session {
                    id: format!("s{i}"),
                    title: Some(t.into()),
                    ..sample_session()
                })
                .collect()
        };
        let many = compare(&rows(5, "one"), &rows(5, "three"));
        assert_eq!(many.fields["title"], 5);
        assert_eq!(many.samples["title"].len(), SAMPLES);
        let text = serde_json::to_string(&many).unwrap();
        for leaked in ["one", "three", "s0", "secret"] {
            assert!(!text.contains(leaked), "{leaked} in {text}");
        }
    }
}
