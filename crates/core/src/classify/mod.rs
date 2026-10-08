//! Work/personal classification (spec §2 Classification), phase 2.
//!
//! Project first: a repo in `Config::work_repos` is work, any other repo is personal, whichever
//! account ran it. Only a session with no project falls back to its account
//! (`Config::account_class`, else `Config::default_class`). One override: a per-project flip,
//! either way. Nothing else: no class source, no ticket extraction, no probe dropping.

use crate::model::{Class, Config};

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
}
