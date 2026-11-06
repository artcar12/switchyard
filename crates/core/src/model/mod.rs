//! The data model (spec §3): Session (with provider, machine, class), Topic, UserMeta, Settings,
//! Config. Every type the UI reads derives `TS`; `cargo test -p switchyard-core export_bindings`
//! writes them to `ui/src/types/generated/`.

pub mod config;
pub mod config_file;
pub mod config_migrate;
pub mod meta;
pub mod project_classes;
pub mod provider;
pub mod session;
pub mod settings;
pub mod topic;

pub use config::{
    CONFIG_FILE, Config, ConfigError, Paths, PluginConfig, ReaderSide, TagDef, app_data_dir,
    dev_app_data_dir, ensure_config_file, store_provider_path, stored_provider_path,
};
pub use config_file::{ConfigWatch, LAST_GOOD_FILE, check_config, read_config};
pub use meta::{MetaKind, UserMeta};
pub use project_classes::{
    CLASSES_LAST_GOOD_FILE, ClassesRead, ClassesWatch, ClassesWriteError, PROJECT_CLASSES_FILE,
    ProjectClasses, key_problem, migrate_into, project_classes_file, read_project_classes,
    set_project_class,
};
pub use provider::{
    PROVIDER_ID_MAX, ProviderId, parse_session_ref, session_ref, valid_provider_id,
};
pub use session::{
    Class, LiveSession, LiveStatus, OpenTarget, Outcome, Pr, ProjectSource, Session, SessionKind,
};
pub use settings::{PanelFont, Settings, Skin, TileSize};
pub use topic::{ItemSession, OpenItemKind, Topic, TopicItem};

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn sample_session() -> Session {
        Session {
            id: "sample-1".into(),
            provider: crate::providers::claude_code::ID,
            machine: "host".into(),
            account: "cli".into(),
            instance: None,
            account_id: None,
            kind: SessionKind::Cli,
            open_via: OpenTarget::Terminal,
            archivable: false,
            dormant_eligible: false,
            instance_tag: None,
            account_tag: None,
            class: Class::Personal,
            tooling: false,
            project: Some("switchyard".into()),
            project_source: ProjectSource::Cwd,
            cwd: Some("/tmp/switchyard".into()),
            branch: Some("main".into()),
            title: None,
            summary: None,
            needs_user: None,
            needs_action_text: None,
            first_prompt: None,
            last_prompt: None,
            last_reply: None,
            created: Some(1_700_000_000_000),
            last: Some(1_700_000_100_000),
            last_message: None,
            last_prompt_at: None,
            turns: 3,
            archived: false,
            dormant: false,
            outcome: Outcome::Ok,
            error_kind: None,
            api_status: None,
            resets_at: None,
            prs: vec![],
            pr_finished: None,
            parent_id: None,
            host_session_id: None,
            entrypoint: Some("cli".into()),
            pid: None,
            started: None,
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
        assert_eq!(v["title"], serde_json::Value::Null);
        assert!(v.get("status").is_none());
        let back: Session = serde_json::from_value(v).unwrap();
        assert_eq!(back, s);
    }

    #[test]
    fn live_session_is_one_flat_object_with_a_status() {
        let live = LiveSession {
            session: sample_session(),
            status: LiveStatus::Waiting,
        };
        let v = serde_json::to_value(&live).unwrap();
        assert_eq!(v["status"], "waiting");
        assert_eq!(v["id"], "sample-1");
        assert_eq!(serde_json::from_value::<LiveSession>(v).unwrap(), live);
    }

    #[test]
    fn settings_reject_unknown_and_missing_fields_and_check_bounds() {
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        assert!(Settings::default().validate().is_ok());
        v["skn"] = "starship".into();
        assert!(serde_json::from_value::<Settings>(v.clone()).is_err());
        v.as_object_mut().unwrap().remove("skn");
        v.as_object_mut().unwrap().remove("autostart");
        assert!(serde_json::from_value::<Settings>(v).is_err());
        let s = Settings {
            stale_after_s: 14,
            ..Settings::default()
        };
        assert!(s.validate().unwrap_err().contains("stale_after_s"));
        let s = Settings {
            hide_idle_after_s: 604_801,
            ..Settings::default()
        };
        assert!(s.validate().unwrap_err().contains("hide_idle_after_s"));
        for (text_size, ok) in [(99, false), (100, true), (150, true), (151, false)] {
            let s = Settings {
                text_size,
                ..Settings::default()
            };
            assert_eq!(s.validate().is_ok(), ok, "{text_size}");
            if !ok {
                assert!(s.validate().unwrap_err().contains("text_size"));
            }
        }
    }

    #[test]
    fn settings_panel_look_defaults_to_the_skins_own() {
        let d = Settings::default();
        assert_eq!(d.tile_size, TileSize::Medium);
        assert_eq!(d.text_size, 100);
        assert_eq!(d.font, PanelFont::Skin);
        let v = serde_json::to_value(&d).unwrap();
        assert_eq!(v["tile_size"], "medium");
        for (word, size) in [
            ("small", TileSize::Small),
            ("medium", TileSize::Medium),
            ("large", TileSize::Large),
        ] {
            let got: TileSize = serde_json::from_value(word.into()).unwrap();
            assert_eq!(got, size);
        }
        assert!(serde_json::from_value::<TileSize>("huge".into()).is_err());
        assert_eq!(v["font"], "skin");
        for (word, font) in [
            ("skin", PanelFont::Skin),
            ("geist", PanelFont::Geist),
            ("geist_mono", PanelFont::GeistMono),
            ("system", PanelFont::System),
            ("serif", PanelFont::Serif),
            ("mono", PanelFont::Mono),
        ] {
            let got: PanelFont = serde_json::from_value(word.into()).unwrap();
            assert_eq!(got, font);
        }
        assert!(serde_json::from_value::<PanelFont>("comic_sans".into()).is_err());
    }

    #[test]
    fn settings_animation_default_follows_platform() {
        assert_eq!(Settings::default().animations, !cfg!(target_os = "linux"));
        assert!(!Settings::default().autostart);
    }
}
