//! Work/personal classification (spec §2 Classification), phase 2.
//!
//! Project first: a repo in `Config::work_repos` is work, any other repo is personal, whichever
//! account ran it. Only a session with no project falls back to its account
//! (`Config::account_class`, else `Config::default_class`). One override: a per-project flip,
//! either way. Nothing else: no class source, no ticket extraction, no probe dropping.
//!
//! The providers stamp each session with `base_class`; the engine sets the final class with
//! `class_of`, from its current config (reloaded when the config file changes) and the flips
//! stored per machine (`Store::class_overrides`).

use std::collections::BTreeMap;

use crate::model::{Class, Config, Session};

/// The per-project flips, by project key (the project name, as `api::project_key`).
pub type ClassFlips = BTreeMap<String, Class>;

/// The class before the per-project flip (which the engine applies from the user's overrides).
pub fn base_class(cfg: &Config, project: Option<&str>, account: &str) -> Class {
    match project {
        Some(p) if cfg.work_repos.iter().any(|w| w == p) => Class::Work,
        Some(_) => Class::Personal,
        None => cfg
            .account_class
            .get(account)
            .copied()
            .unwrap_or(cfg.default_class),
    }
}

/// A session's class: its project's flip if one is set, else `base_class`.
pub fn class_of(cfg: &Config, flips: &ClassFlips, session: &Session) -> Class {
    let project = session.project.as_deref().filter(|p| !p.is_empty());
    project
        .and_then(|p| flips.get(p))
        .copied()
        .unwrap_or_else(|| base_class(cfg, project, &session.account))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Paths;

    #[test]
    fn project_first_then_account() {
        let mut cfg = Config::defaults(&Paths {
            home: "/h".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        cfg.work_repos = vec!["garden".into()];
        cfg.account_class.insert("work".into(), Class::Work);
        assert_eq!(base_class(&cfg, Some("garden"), "cli"), Class::Work);
        assert_eq!(base_class(&cfg, Some("toys"), "work"), Class::Personal);
        assert_eq!(base_class(&cfg, None, "work"), Class::Work);
        assert_eq!(base_class(&cfg, None, "cli"), Class::Personal);
    }

    #[test]
    fn a_flip_wins_over_the_base_rule_either_way() {
        let mut cfg = Config::defaults(&Paths {
            home: "/h".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        });
        cfg.work_repos = vec!["garden".into()];
        let mut s = crate::model::tests::sample_session();
        let flips = ClassFlips::from([
            ("garden".to_owned(), Class::Personal),
            ("toys".to_owned(), Class::Work),
        ]);
        s.project = Some("garden".into());
        assert_eq!(class_of(&cfg, &ClassFlips::new(), &s), Class::Work);
        assert_eq!(class_of(&cfg, &flips, &s), Class::Personal);
        s.project = Some("toys".into());
        assert_eq!(class_of(&cfg, &flips, &s), Class::Work);
        s.project = Some("other".into());
        assert_eq!(class_of(&cfg, &flips, &s), Class::Personal);
        // No project: the account rule, never a flip.
        s.project = None;
        assert_eq!(class_of(&cfg, &flips, &s), Class::Personal);
    }
}
