//! The data model (spec §3): Session (with provider, machine, class), Topic, UserMeta, Settings,
//! Config. Every type the UI reads derives `TS`; `cargo test -p switchyard-core export_bindings`
//! writes them to `ui/src/types/generated/`.

pub mod config;
pub mod meta;
pub mod session;
pub mod settings;
pub mod topic;

pub use config::{CONFIG_FILE, Config, TagDef};
pub use meta::{MetaKind, UserMeta};
pub use session::{Class, LiveStatus, Outcome, Pr, ProjectSource, Provider, Session, SessionKind};
pub use settings::{Settings, Skin};
pub use topic::{OpenItemKind, Topic, TopicItem};

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample_session() -> Session {
        Session {
            id: "sample-1".into(),
            provider: Provider::ClaudeCode,
            machine: "host".into(),
            account: "cli".into(),
            kind: SessionKind::Cli,
            class: Class::Personal,
            project: Some("switchyard".into()),
            project_source: ProjectSource::Cwd,
            cwd: Some("/tmp/switchyard".into()),
            branch: Some("main".into()),
            title: None,
            summary: None,
            needs_user: None,
            first_prompt: None,
            last_prompt: None,
            last_reply: None,
            created: Some(1_700_000_000_000),
            last: Some(1_700_000_100_000),
            turns: 3,
            archived: false,
            dormant: false,
            outcome: Outcome::Ok,
            error_kind: None,
            api_status: None,
            resets_at: None,
            prs: vec![],
            host_session_id: None,
            entrypoint: Some("cli".into()),
            pid: None,
            started: None,
            status: Some(LiveStatus::Idle),
            status_since: None,
            waiting_for: None,
        }
    }

    #[test]
    fn session_round_trips_with_snake_case_enums() {
        let s = sample_session();
        let v = serde_json::to_value(&s).unwrap();
        assert_eq!(v["provider"], "claude_code");
        assert_eq!(v["class"], "personal");
        assert_eq!(v["status"], "idle");
        assert_eq!(v["title"], serde_json::Value::Null);
        let back: Session = serde_json::from_value(v).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn config_defaults_are_generic_and_fill_missing_keys() {
        let c: Config = serde_json::from_str(r#"{"work_repos": ["a"]}"#).unwrap();
        assert_eq!(c.work_repos, vec!["a".to_owned()]);
        assert!(c.instance_accounts.is_empty());
        assert_eq!(c.default_class, Class::Personal);
        assert_eq!(c.cli_account, "cli");
    }

    #[test]
    fn settings_animation_default_follows_platform() {
        assert_eq!(Settings::default().animations, !cfg!(target_os = "linux"));
    }
}
