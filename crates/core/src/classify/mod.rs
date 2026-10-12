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
//! `migrate_to_shared` moves the flips and `work_repos` into the shared file once per machine
//! (the engine runs it as soon as the file is there and checks out, at launch or later).

use std::collections::BTreeMap;
use std::path::Path;

use crate::model::{
    Class, Config, Migrated, Pr, ProjectClasses, Session, migrate_into, migration_marker,
    read_project_classes,
};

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

/// Move the per-project flips and `work_repos` into the shared file at `file`, once per machine
/// (spec §2), keeping each project's class as it was: a project that was work (a work flip, or in
/// `work_repos` with no personal flip) and that the file doesn't already make work is added to
/// its `work` list; nothing in the file is removed (a personal flip the file makes work is left
/// as the file says, counted). `flips` are the stored ones (the caller's, read before).
///
/// Once per machine: a marker beside the shared file (`migration_marker`, shared by every build
/// and every store) records the keys moved, and while it exists this does nothing, so a dev build,
/// a rebuilt DB or a later launch never adds a key again (one the owner has since taken out stays
/// out). The marker is written first, then the file; when the file's write fails, the marker is
/// removed again (the write is atomic: nothing was added), so a later run tries again. A crash
/// between the two leaves the marker and nothing moved (the flips stay in the store).
///
/// `Ok(None)` when there was nothing to do: a marker, or no file (then it runs once there is
/// one). An error (the file has problems, a write failed) leaves no marker.
pub fn migrate_to_shared(
    file: &Path,
    work_repos: &[String],
    flips: &ClassFlips,
    now: i64,
) -> Result<Option<Migrated>, String> {
    let marker = migration_marker(file);
    if std::fs::symlink_metadata(&marker).is_ok() {
        return Ok(None);
    }
    let Some(rules) = read_project_classes(file).map_err(|p| p.join("; "))? else {
        return Ok(None);
    };
    let flipped = |class: Class| {
        flips
            .iter()
            .filter(move |(_, c)| **c == class)
            .map(|(k, _)| k.clone())
    };
    let personal: Vec<String> = flipped(Class::Personal).collect();
    let overridden = work_repos
        .iter()
        .filter(|k| flips.get(*k) == Some(&Class::Personal))
        .count();
    // The projects that were work: work flips, and `work_repos` no personal flip overrode.
    let mut work: Vec<String> = Vec::new();
    for key in work_repos
        .iter()
        .filter(|k| !flips.contains_key(*k))
        .cloned()
        .chain(flipped(Class::Work))
    {
        if !work.contains(&key) {
            work.push(key);
        }
    }
    let moved: Vec<&String> = work
        .iter()
        .filter(|k| crate::model::key_problem(k).is_none() && rules.class_of(k) != Class::Work)
        .collect();
    write_marker(&marker, &moved, now)?;
    match migrate_into(file, &work, &personal) {
        Ok((done, _)) => Ok(Some(Migrated { overridden, ..done })),
        Err(e) => {
            let kept = match std::fs::remove_file(&marker) {
                Ok(()) => String::new(),
                Err(m) => format!(
                    "; the marker {} could not be removed ({m}), so the move won't be tried again \
                     until it is",
                    marker.display()
                ),
            };
            Err(format!("{e}{kept}"))
        }
    }
}

/// Write the migration marker (atomically, its dir made when missing): when, and the keys moved.
fn write_marker(marker: &Path, moved: &[&String], now: i64) -> Result<(), String> {
    let body = serde_json::json!({
        "_doc": "Switchyard moved its per-project class flips and work_repos into \
                 project-classes.json once; while this file exists it never does again. \
                 Remove it to move them again.",
        "at": now,
        "work": moved,
    });
    let fail = |e: &dyn std::fmt::Display| format!("marker {}: {e}", marker.display());
    let dir = marker.parent().ok_or_else(|| fail(&"no parent dir"))?;
    std::fs::create_dir_all(dir).map_err(|e| fail(&e))?;
    let text = serde_json::to_string_pretty(&body).map_err(|e| fail(&e))? + "\n";
    let tmp = marker.with_extension(format!("json.tmp-{}", std::process::id()));
    std::fs::write(&tmp, text)
        .and_then(|()| std::fs::rename(&tmp, marker))
        .map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            fail(&e)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Paths, migration_marker};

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

    /// A temp dir standing in for `~/.config`, removed on drop.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new(tag: &str) -> Dir {
            let dir = std::env::temp_dir()
                .join(format!("switchyard-migrate-{}-{tag}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Dir(dir)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn flips(list: &[(&str, Class)]) -> ClassFlips {
        list.iter().map(|(k, c)| ((*k).to_owned(), *c)).collect()
    }

    #[test]
    fn the_move_keeps_each_projects_class_and_happens_once_per_machine() {
        let dir = Dir::new("once");
        let file = dir.0.join("project-classes.json");
        let marker = migration_marker(&file);
        assert_eq!(
            marker,
            dir.0.join("switchyard/project-classes.migrated.json")
        );
        let repos = ["garden".to_owned(), "toys".into(), "pond".into()];
        // garden: in work_repos but flipped personal, so it was personal; kite: flipped work.
        let stored = flips(&[
            ("garden", Class::Personal),
            ("kite", Class::Work),
            ("meadow", Class::Personal),
        ]);
        // No file: nothing, and no marker (a later run with a file does it).
        assert_eq!(migrate_to_shared(&file, &repos, &stored, 10), Ok(None));
        assert!(!marker.exists());
        // A file with problems: an error, no marker, the file untouched.
        std::fs::write(&file, "{\"work\": 1}").unwrap();
        assert!(migrate_to_shared(&file, &repos, &stored, 11).is_err());
        assert!(!marker.exists());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "{\"work\": 1}");
        let text =
            "{\n  \"_doc\": \"x\",\n  \"work\": [\"pond\", \"meadow\"],\n  \"tooling\": []\n}\n";
        std::fs::write(&file, text).unwrap();
        let done = migrate_to_shared(&file, &repos, &stored, 12).unwrap();
        assert_eq!(
            done,
            Some(Migrated {
                added: 2,
                left: 1,
                overridden: 1,
                skipped: 0
            }),
            "toys and kite added; meadow left as the file says; garden's flip overrode work_repos"
        );
        let moved = text.replace(
            "[\"pond\", \"meadow\"]",
            "[\"pond\", \"meadow\", \"toys\", \"kite\"]",
        );
        assert_eq!(std::fs::read_to_string(&file).unwrap(), moved);
        let rules = ProjectClasses::parse(&moved).unwrap();
        assert_eq!(rules.class_of("garden"), Class::Personal, "its old class");
        let mark: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&marker).unwrap()).unwrap();
        assert_eq!(
            (mark["at"].clone(), mark["work"].clone()),
            (12.into(), serde_json::json!(["toys", "kite"]))
        );
        // The owner takes kite out by hand. A dev build (its own store), a rebuilt DB (no flips
        // at all) or a later launch: none adds anything again.
        let edited = text.replace("[\"pond\", \"meadow\"]", "[\"pond\", \"meadow\", \"toys\"]");
        std::fs::write(&file, &edited).unwrap();
        let dev = flips(&[("kite", Class::Work), ("swing", Class::Work)]);
        for (n, f) in [(13, &dev), (14, &ClassFlips::new()), (15, &stored)] {
            assert_eq!(migrate_to_shared(&file, &repos, f, n), Ok(None));
        }
        assert_eq!(std::fs::read_to_string(&file).unwrap(), edited);
    }

    #[test]
    fn a_failed_write_takes_the_marker_back_so_the_move_is_tried_again() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = Dir::new("failed");
        let file = dir.0.join("project-classes.json");
        let marker = migration_marker(&file);
        std::fs::write(&file, r#"{"work": []}"#).unwrap();
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        // The file's dir is read-only: no temp file beside it, so the rewrite fails.
        let mode = |m| std::fs::set_permissions(&dir.0, std::fs::Permissions::from_mode(m));
        mode(0o555).unwrap();
        let stored = flips(&[("kite", Class::Work)]);
        let r = migrate_to_shared(&file, &[], &stored, 20);
        mode(0o755).unwrap();
        assert!(r.is_err(), "{r:?}");
        assert!(!marker.exists(), "no marker: nothing was moved");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"work": []}"#);
        let r = migrate_to_shared(&file, &[], &stored, 21).unwrap();
        assert_eq!(r.map(|m| m.added), Some(1));
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            r#"{"work": ["kite"]}"#
        );
        assert!(marker.exists());
    }
}
