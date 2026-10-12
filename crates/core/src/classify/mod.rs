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
//! The flips and `work_repos` are not used while the file exists. The owner moves them into it
//! with `switchyard classes migrate` (`migration_plan`, `apply_migration`); `doctor` says when
//! there is something to move.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::model::{
    Class, ClassesWriteError, Config, Pr, ProjectClasses, Session, key_problem, migrate_into,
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

/// What moving the stored flips and `work_repos` into the shared file would do (spec §2,
/// `switchyard classes migrate`). It keeps each project's class as it was without the file: a
/// project was work by a work flip, or by `work_repos` unless a personal flip overrode it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MigrationPlan {
    /// The keys to add to `work`, in order (`work_repos` first, then work flips): projects that
    /// were work and that the file doesn't make work (by an entry or its default).
    pub add: Vec<String>,
    /// Of `add`, how many come from a work flip, and how many from `work_repos` alone.
    pub from_flips: usize,
    pub from_repos: usize,
    /// Personal flips the file makes work: left as the file says (it has no personal list).
    pub left: usize,
    /// `work_repos` entries a personal flip overrode: personal before, so not added.
    pub overridden: usize,
    /// Keys that can't be an exact entry (`model::key_problem`), skipped.
    pub skipped: usize,
}

/// The plan for `rules` (the shared file's), `work_repos` and the stored `flips`.
pub fn migration_plan(
    rules: &ProjectClasses,
    work_repos: &[String],
    flips: &ClassFlips,
) -> MigrationPlan {
    let mut plan = MigrationPlan::default();
    let mut seen = std::collections::BTreeSet::new();
    let work_flips = flips
        .iter()
        .filter(|(_, c)| **c == Class::Work)
        .map(|(k, _)| k);
    for key in work_repos.iter().chain(work_flips) {
        if !seen.insert(key.as_str()) {
            continue;
        }
        match flips.get(key) {
            _ if key_problem(key).is_some() => plan.skipped += 1,
            Some(Class::Personal) => plan.overridden += 1,
            _ if rules.class_of(key) == Class::Work => {}
            flip => {
                plan.add.push(key.clone());
                if flip == Some(&Class::Work) {
                    plan.from_flips += 1;
                } else {
                    plan.from_repos += 1;
                }
            }
        }
    }
    plan.left = flips
        .iter()
        .filter(|(k, c)| **c == Class::Personal && rules.class_of(k) == Class::Work)
        .count();
    plan
}

/// Add the plan's keys to the shared file at `file` (`migrate_into`: the atomic list rewrite,
/// which checks again what the file makes work). Nothing else changes, nothing is ever removed,
/// and a second run adds nothing. The plan made from the file as it was written, and how many
/// keys added.
pub fn apply_migration(
    file: &Path,
    work_repos: &[String],
    flips: &ClassFlips,
) -> Result<(MigrationPlan, Vec<String>), ClassesWriteError> {
    let rules = match crate::model::read_project_classes(file) {
        Ok(Some(rules)) => rules,
        Ok(None) => {
            return Err(ClassesWriteError::Io(format!(
                "{} is missing; nothing was written",
                file.display()
            )));
        }
        Err(p) => return Err(ClassesWriteError::Invalid(p.join("; "))),
    };
    let plan = migration_plan(&rules, work_repos, flips);
    if plan.add.is_empty() {
        return Ok((plan, Vec::new()));
    }
    let (added, _) = migrate_into(file, &plan.add)?;
    Ok((plan, added))
}

/// The record of the `switchyard classes migrate --apply` runs, in the app data dir of the build
/// whose store and `config.json` were moved (never beside the shared file: it names keys). A
/// later `--apply` refuses while it is there (unless `--again`), and `doctor` notes the run
/// instead of warning about what the file lacks.
pub const CLASSES_MIGRATED_FILE: &str = "project-classes.migrated.json";

/// One `--apply` run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MigrationRun {
    /// When it ran, ms since the epoch.
    pub at: i64,
    /// The plan's counts: keys to add, from stored work flips, from `work_repos` alone.
    pub planned: usize,
    pub from_flips: usize,
    pub from_repos: usize,
    /// The keys it added to `work`, in order.
    pub added: Vec<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct MigrationRecord {
    runs: Vec<MigrationRun>,
}

/// The runs recorded in `dir` (`CLASSES_MIGRATED_FILE`), oldest first: `Ok(None)` when it never
/// ran there, `Err` (one line) when the record is there but can't be read.
pub fn migration_runs(dir: &Path) -> Result<Option<Vec<MigrationRun>>, String> {
    let file = dir.join(CLASSES_MIGRATED_FILE);
    let text = match std::fs::read_to_string(&file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", file.display())),
    };
    // Not the parser's message: it can quote a value, and the record names the owner's keys.
    let record: MigrationRecord = serde_json::from_str(&text).map_err(|e| {
        let what = match e.classify() {
            serde_json::error::Category::Data => "doesn't hold the expected runs",
            _ => "isn't valid JSON",
        };
        format!("{}: the record {what} (line {})", file.display(), e.line())
    })?;
    Ok(Some(record.runs))
}

/// Add `run` to the record in `dir` (written whole, through a temp file and a rename). A record
/// that can't be read is started afresh.
pub fn record_migration_run(dir: &Path, run: MigrationRun) -> std::io::Result<()> {
    let mut runs = migration_runs(dir).ok().flatten().unwrap_or_default();
    runs.push(run);
    let text =
        serde_json::to_string_pretty(&MigrationRecord { runs }).map_err(std::io::Error::other)?;
    let file = dir.join(CLASSES_MIGRATED_FILE);
    let tmp = file.with_extension("json.tmp");
    std::fs::write(&tmp, text + "\n")?;
    std::fs::rename(&tmp, &file).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// `ms` (since the epoch) as a UTC date and time, `2026-10-12 14:03 UTC`.
pub fn utc_time(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02} UTC",
        rest / 3600,
        rest % 3600 / 60
    )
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
    fn times_are_utc_dates() {
        assert_eq!(utc_time(0), "1970-01-01 00:00 UTC");
        assert_eq!(utc_time(1_791_814_980_000), "2026-10-12 14:23 UTC");
        assert_eq!(utc_time(951_782_400_000), "2000-02-29 00:00 UTC");
    }

    #[test]
    fn migration_runs_are_recorded_one_after_another() {
        let dir =
            std::env::temp_dir().join(format!("switchyard-classify-record-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(migration_runs(&dir), Ok(None));
        let run = |at, added: &[&str]| MigrationRun {
            at,
            planned: added.len(),
            from_flips: 0,
            from_repos: added.len(),
            added: added.iter().map(|k| (*k).to_owned()).collect(),
        };
        record_migration_run(&dir, run(1, &["toys"])).unwrap();
        record_migration_run(&dir, run(2, &[])).unwrap();
        assert_eq!(
            migration_runs(&dir).unwrap().unwrap(),
            [run(1, &["toys"]), run(2, &[])]
        );
        // A record that can't be read is an error that quotes nothing, and the next run starts
        // it afresh.
        std::fs::write(dir.join(CLASSES_MIGRATED_FILE), "{").unwrap();
        let e = migration_runs(&dir).unwrap_err();
        assert!(e.ends_with("the record isn't valid JSON (line 1)"), "{e}");
        std::fs::write(dir.join(CLASSES_MIGRATED_FILE), "{\"runs\": [\"kite\"]}").unwrap();
        let e = migration_runs(&dir).unwrap_err();
        assert!(
            e.ends_with("the record doesn't hold the expected runs (line 1)"),
            "{e}"
        );
        assert!(!e.contains("kite"), "{e}");
        record_migration_run(&dir, run(3, &[])).unwrap();
        assert_eq!(migration_runs(&dir).unwrap().unwrap(), [run(3, &[])]);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "no temp file left"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn flips(list: &[(&str, Class)]) -> ClassFlips {
        list.iter().map(|(k, c)| ((*k).to_owned(), *c)).collect()
    }

    #[test]
    fn the_plan_keeps_each_projects_class_and_adds_only_what_the_file_lacks() {
        let rules = ProjectClasses {
            default: Class::Personal,
            work: vec!["pond".into(), "harbour-*".into()],
            tooling: vec![],
        };
        // garden: in work_repos but flipped personal, so it was personal and stays so; kite and
        // toys: flipped work; pond: flipped personal, but the file lists it (left as it says);
        // harbour-crane: the file's prefix already makes it work; a/b: not a project key.
        let repos = [
            "garden".to_owned(),
            "toys".into(),
            "pond".into(),
            "harbour-crane".into(),
            "a/b".into(),
            "toys".into(),
        ];
        let stored = flips(&[
            ("garden", Class::Personal),
            ("kite", Class::Work),
            ("pond", Class::Personal),
            ("toys", Class::Work),
        ]);
        let plan = migration_plan(&rules, &repos, &stored);
        assert_eq!(
            plan,
            MigrationPlan {
                add: vec!["toys".into(), "kite".into()],
                from_flips: 2,
                from_repos: 0,
                left: 1,
                overridden: 2,
                skipped: 1,
            }
        );
        // A work default: nothing to add, every personal flip left as the file says.
        let all_work = ProjectClasses {
            default: Class::Work,
            ..ProjectClasses::default()
        };
        let plan = migration_plan(&all_work, &repos, &stored);
        assert!(plan.add.is_empty());
        assert_eq!(plan.left, 2);
        // work_repos alone.
        let plan = migration_plan(
            &ProjectClasses::default(),
            &["toys".into()],
            &ClassFlips::new(),
        );
        assert_eq!((plan.add, plan.from_repos), (vec!["toys".to_owned()], 1));
        // A key that can't be an entry is skipped, also when a personal flip overrode it.
        let plan = migration_plan(
            &ProjectClasses::default(),
            &["a/b".into()],
            &flips(&[("a/b", Class::Personal)]),
        );
        assert_eq!((plan.skipped, plan.overridden), (1, 0));
    }
}
