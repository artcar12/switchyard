//! Work/personal classification (spec §2 Classification).
//!
//! Project first. When the shared project-classes file exists (`model::project_classes`,
//! `~/.config/project-classes.json`), it alone classifies projects: a key its `work` (or
//! `tooling`) list matches is work, every other key takes its `default`. Without the file, as
//! before: a repo in `Config::work_repos` (deprecated: migrated into the file) is work, any other
//! repo is personal, and a per-project flip (`Store::class_overrides`) wins either way. Either
//! way, only a session with no project falls back to its account (`Config::account_class`, else
//! `Config::default_class`). Nothing else: no class source, no ticket extraction, no probe
//! dropping.
//!
//! The providers stamp each session with `base_class`; the engine sets the final class with
//! `Rules::class_of`, from its current config (reloaded when the config file changes), the
//! shared file's rules (reloaded when it changes) and the flips stored per machine.
//!
//! `migrate_to_shared` moves the flips and `work_repos` into the shared file once (the app runs
//! it at launch).

use std::collections::BTreeMap;
use std::path::Path;

use crate::model::{Class, Config, Migrated, Pr, ProjectClasses, Session, migrate_into};
use crate::store::Store;

/// The per-project flips, by project key (the project name, as `api::project_key`).
pub type ClassFlips = BTreeMap<String, Class>;

/// The legacy rule, before the per-project flip: `work_repos`, else the account rule for a
/// session with no project.
pub fn base_class(cfg: &Config, project: Option<&str>, account: &str) -> Class {
    match project {
        Some(p) if cfg.work_repos.iter().any(|w| w == p) => Class::Work,
        Some(_) => Class::Personal,
        None => account_class(cfg, account),
    }
}

/// The class of a session with no project: its account's, else `default_class`.
fn account_class(cfg: &Config, account: &str) -> Class {
    cfg.account_class
        .get(account)
        .copied()
        .unwrap_or(cfg.default_class)
}

/// What classifies a session: the config, the shared file's rules (`None`: no file) and the
/// per-project flips (which apply only without the file).
#[derive(Clone, Copy)]
pub struct Rules<'a> {
    pub config: &'a Config,
    pub shared: Option<&'a ProjectClasses>,
    pub flips: &'a ClassFlips,
}

impl Rules<'_> {
    /// A session's class (see the module docs).
    pub fn class_of(&self, session: &Session) -> Class {
        let project = session.project.as_deref().filter(|p| !p.is_empty());
        match (project, self.shared) {
            (Some(p), Some(shared)) => shared.class_of(p),
            (Some(p), None) => self
                .flips
                .get(p)
                .copied()
                .unwrap_or_else(|| base_class(self.config, Some(p), &session.account)),
            (None, _) => account_class(self.config, &session.account),
        }
    }

    /// The session's project is tooling: listed in the shared file's `tooling` list (never
    /// without the file, nor for a session with no project).
    pub fn tooling_of(&self, session: &Session) -> bool {
        let project = session.project.as_deref().filter(|p| !p.is_empty());
        match (project, self.shared) {
            (Some(p), Some(shared)) => shared.is_tooling(p),
            _ => false,
        }
    }

    /// Set the session's class, tooling mark and PR verdict from these rules. True when any of
    /// them changed.
    pub fn apply(&self, session: &mut Session) -> bool {
        let (class, tooling) = (self.class_of(session), self.tooling_of(session));
        let finished = pr_finished(class, tooling, &session.prs);
        let changed =
            (session.class, session.tooling, session.pr_finished) != (class, tooling, finished);
        session.class = class;
        session.tooling = tooling;
        session.pr_finished = finished;
        changed
    }

    /// Whether `apply` would change the session.
    pub fn differs(&self, session: &Session) -> bool {
        let (class, tooling) = (self.class_of(session), self.tooling_of(session));
        (session.class, session.tooling, session.pr_finished)
            != (class, tooling, pr_finished(class, tooling, &session.prs))
    }

    /// Project `key`'s flip as it applies: none while the shared file classifies.
    pub fn flip(&self, key: &str) -> Option<Class> {
        match self.shared {
            Some(_) => None,
            None => self.flips.get(key).copied(),
        }
    }
}

/// Whether work with these PRs is finished (spec §2 Classification): a work project's once a PR
/// is open or merged; a tooling or personal project's only once its PRs are merged (an open one
/// means still open). Closed and unknown-state PRs don't count. `None` when no PR is open or
/// merged.
pub fn pr_finished<'a>(
    class: Class,
    tooling: bool,
    prs: impl IntoIterator<Item = &'a Pr>,
) -> Option<bool> {
    let merged_only = tooling || class == Class::Personal;
    let (mut open, mut merged) = (false, false);
    for pr in prs {
        open |= pr.is_open();
        merged |= pr.is_merged();
    }
    match (open, merged) {
        (false, false) => None,
        (true, _) if merged_only => Some(false),
        _ => Some(true),
    }
}

/// The store flag set once the flips and `work_repos` are in the shared file.
pub const MIGRATED_FLAG: &str = "project_classes_migrated";

/// Move the stored per-project flips and `work_repos` into the shared file at `file`, once per
/// store (spec §2): work flips and `work_repos` the file doesn't already make work are added to
/// its `work` list; nothing in the file is removed (a personal flip the file makes work is left as
/// the file says). The store's flips stay, unused while the file exists, so the app without the
/// file classifies as before. `Ok(None)` when there was nothing to do: done before, or no file
/// (then it runs at a later launch that finds one). An error (the file has problems, the store
/// can't be read) leaves the flag unset, so a later launch tries again.
pub fn migrate_to_shared(
    store: &Store,
    file: &Path,
    work_repos: &[String],
    now: i64,
) -> Result<Option<Migrated>, String> {
    if store
        .flag(MIGRATED_FLAG)
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Ok(None);
    }
    if std::fs::symlink_metadata(file).is_err() {
        return Ok(None);
    }
    let flips = store.class_overrides().map_err(|e| e.to_string())?;
    let of = |class: Class| {
        flips
            .iter()
            .filter(move |(_, c)| **c == class)
            .map(|(k, _)| k)
    };
    let work: Vec<String> = work_repos.iter().chain(of(Class::Work)).cloned().collect();
    let personal: Vec<String> = of(Class::Personal).cloned().collect();
    let done = migrate_into(file, &work, &personal).map_err(|e| e.to_string())?;
    store
        .set_flag(MIGRATED_FLAG, &now.to_string())
        .map_err(|e| e.to_string())?;
    Ok(Some(done))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Paths;

    fn cfg() -> Config {
        Config::defaults(&Paths {
            home: "/h".into(),
            claude_config_dir: None,
            xdg_config_home: None,
            xdg_data_home: None,
        })
    }

    #[test]
    fn project_first_then_account() {
        let mut cfg = cfg();
        cfg.work_repos = vec!["garden".into()];
        cfg.account_class.insert("work".into(), Class::Work);
        assert_eq!(base_class(&cfg, Some("garden"), "cli"), Class::Work);
        assert_eq!(base_class(&cfg, Some("toys"), "work"), Class::Personal);
        assert_eq!(base_class(&cfg, None, "work"), Class::Work);
        assert_eq!(base_class(&cfg, None, "cli"), Class::Personal);
    }

    #[test]
    fn a_flip_wins_over_the_base_rule_either_way() {
        let mut cfg = cfg();
        cfg.work_repos = vec!["garden".into()];
        let mut s = crate::model::tests::sample_session();
        let flips = ClassFlips::from([
            ("garden".to_owned(), Class::Personal),
            ("toys".to_owned(), Class::Work),
        ]);
        let none = ClassFlips::new();
        let rules = |flips| Rules {
            config: &cfg,
            shared: None,
            flips,
        };
        s.project = Some("garden".into());
        assert_eq!(rules(&none).class_of(&s), Class::Work);
        assert_eq!(rules(&flips).class_of(&s), Class::Personal);
        s.project = Some("toys".into());
        assert_eq!(rules(&flips).class_of(&s), Class::Work);
        s.project = Some("other".into());
        assert_eq!(rules(&flips).class_of(&s), Class::Personal);
        // No project: the account rule, never a flip.
        s.project = None;
        assert_eq!(rules(&flips).class_of(&s), Class::Personal);
        assert_eq!(rules(&flips).flip("toys"), Some(Class::Work));
    }

    #[test]
    fn the_shared_file_decides_projects_and_the_account_rule_the_rest() {
        let mut cfg = cfg();
        cfg.work_repos = vec!["garden".into()];
        cfg.account_class.insert("work".into(), Class::Work);
        let shared = ProjectClasses {
            default: Class::Personal,
            work: vec!["lighthouse".into(), "harbour-*".into()],
            tooling: vec![],
        };
        let flips = ClassFlips::from([("toys".to_owned(), Class::Work)]);
        let rules = Rules {
            config: &cfg,
            shared: Some(&shared),
            flips: &flips,
        };
        let mut s = crate::model::tests::sample_session();
        let class = |rules: &Rules, p: Option<&str>| {
            let mut s = crate::model::tests::sample_session();
            s.project = p.map(str::to_owned);
            rules.class_of(&s)
        };
        assert_eq!(class(&rules, Some("lighthouse")), Class::Work);
        assert_eq!(class(&rules, Some("harbour-crane")), Class::Work);
        // work_repos and the flips no longer count while the file exists.
        assert_eq!(class(&rules, Some("garden")), Class::Personal);
        assert_eq!(class(&rules, Some("toys")), Class::Personal);
        assert_eq!(rules.flip("toys"), None);
        // The file's default, for projects only.
        let work_default = ProjectClasses {
            default: Class::Work,
            ..shared.clone()
        };
        let rules = Rules {
            shared: Some(&work_default),
            ..rules
        };
        s.project = Some("meadow".into());
        assert_eq!(rules.class_of(&s), Class::Work);
        s.project = None;
        s.account = "cli".into();
        assert_eq!(rules.class_of(&s), Class::Personal, "the account rule");
        s.account = "work".into();
        assert_eq!(rules.class_of(&s), Class::Work);
    }

    fn pr(state: &str) -> Pr {
        Pr {
            number: Some(1),
            url: None,
            repo: None,
            state: Some(state.into()),
            branch: None,
        }
    }

    #[test]
    fn work_is_finished_with_its_pr_open_tooling_and_personal_only_merged() {
        let (open, merged, closed) = (pr("OPEN"), pr("merged"), pr("closed"));
        let kinds = [
            ("work", Class::Work, false),
            ("tooling", Class::Work, true),
            ("personal", Class::Personal, false),
        ];
        for (kind, class, tooling) in kinds {
            let v = |prs: &[&Pr]| pr_finished(class, tooling, prs.iter().copied());
            let merged_only = kind != "work";
            assert_eq!(v(&[]), None, "{kind}: no PR");
            assert_eq!(v(&[&closed]), None, "{kind}: closed doesn't count");
            assert_eq!(v(&[&merged]), Some(true), "{kind}: merged");
            assert_eq!(v(&[&open]), Some(!merged_only), "{kind}: open");
            assert_eq!(
                v(&[&merged, &open]),
                Some(!merged_only),
                "{kind}: one still open"
            );
        }
    }

    #[test]
    fn apply_marks_tooling_and_the_verdict_from_the_shared_file() {
        let cfg = cfg();
        let shared = ProjectClasses {
            default: Class::Personal,
            work: vec!["lighthouse".into()],
            tooling: vec!["toolbox".into()],
        };
        let flips = ClassFlips::new();
        let rules = Rules {
            config: &cfg,
            shared: Some(&shared),
            flips: &flips,
        };
        let mut s = crate::model::tests::sample_session();
        s.prs = vec![pr("open")];
        let mut verdict = |p: &str| {
            s.project = Some(p.into());
            rules.apply(&mut s);
            assert!(!rules.differs(&s) && !rules.apply(&mut s.clone()));
            (s.class, s.tooling, s.pr_finished)
        };
        assert_eq!(verdict("lighthouse"), (Class::Work, false, Some(true)));
        assert_eq!(verdict("garden"), (Class::Personal, false, Some(false)));
        assert_eq!(verdict("toolbox"), (Class::Work, true, Some(false)));
        // Without the file nothing is tooling.
        let rules = Rules {
            shared: None,
            ..rules
        };
        s.project = Some("toolbox".into());
        assert!(rules.apply(&mut s));
        assert_eq!((s.class, s.tooling), (Class::Personal, false));
    }

    #[test]
    fn the_flips_and_work_repos_move_into_the_file_once() {
        let dir = std::env::temp_dir().join(format!("switchyard-migrate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("project-classes.json");
        let store = Store::open_in_memory().unwrap();
        store
            .set_class_override("garden", Some(Class::Work), 1)
            .unwrap();
        store
            .set_class_override("pond", Some(Class::Personal), 2)
            .unwrap();
        let repos = ["toys".to_owned()];
        // No file: nothing, and no flag (a later launch with a file does it).
        assert_eq!(migrate_to_shared(&store, &file, &repos, 10), Ok(None));
        assert_eq!(store.flag(MIGRATED_FLAG).unwrap(), None);
        // A file with problems: an error, no flag, the file untouched.
        std::fs::write(&file, "{\"work\": 1}").unwrap();
        assert!(migrate_to_shared(&store, &file, &repos, 11).is_err());
        assert_eq!(store.flag(MIGRATED_FLAG).unwrap(), None);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"work\": 1}");
        let text = "{\n  \"_doc\": \"x\",\n  \"work\": [\"pond\"],\n  \"tooling\": []\n}\n";
        std::fs::write(&file, text).unwrap();
        let done = migrate_to_shared(&store, &file, &repos, 12).unwrap();
        assert_eq!(done, Some(Migrated { added: 2, left: 1 }));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            text.replace("[\"pond\"]", "[\"pond\", \"toys\", \"garden\"]")
        );
        assert_eq!(store.flag(MIGRATED_FLAG).unwrap().as_deref(), Some("12"));
        // Once: a later launch leaves the file as the owner keeps it, and the flips stay stored.
        std::fs::write(&file, text).unwrap();
        assert_eq!(migrate_to_shared(&store, &file, &repos, 13), Ok(None));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        assert_eq!(store.class_overrides().unwrap().len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
