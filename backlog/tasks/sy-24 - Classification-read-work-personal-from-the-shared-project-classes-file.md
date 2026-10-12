---
id: SY-24
title: 'Classification: read work/personal from the shared project-classes file'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 15:45'
updated_date: '2026-10-12 15:15'
labels: []
dependencies: []
type: feature
ordinal: 48000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The owner's work/personal split is now needed outside Switchyard: a Claude skill that archives finished sessions treats a work project as done once its PR is open, but a personal one only once merged. Two lists would drift, so the split moves to one hand-edited file outside every repo, ~/.config/project-classes.json: {"default": "personal", "work": ["<key>", "<prefix>*", ...]}. A key is the first path segment under ~/Projects (Switchyard's existing project rule); an entry ending in * matches by prefix. Today Switchyard holds the split in two places of its own: work_repos in config.json (empty on the owner's Mac) and the per-project flips in the class_override table (two projects). The shared file is the owner's data, so its contents never enter this repo; only the reading code and generic fixtures do.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Switchyard classifies projects from ~/.config/project-classes.json when it exists: listed keys and prefix matches are work, everything else takes the file's default; the account rule still decides only for sessions with no project
- [ ] #2 Editing the file reclassifies at the next tick without a restart, like config.json today; a malformed file keeps the last good classification and is reported by switchyard doctor
- [ ] #3 A per-project flip made in the UI writes to the shared file, so the file stays the one source; existing class_override rows and any work_repos entries are migrated into it once, and work_repos is then dropped or documented as deprecated
- [ ] #4 Without the file, behaviour is as today (work_repos, flips, default_class)
- [ ] #5 Spec §2 Classification and the config docs name the shared file; tests use generic fixture project names only
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
The file also has an optional "tooling" list: work projects that are internal tooling, each also listed in "work". Switchyard must accept the key (and the "_doc" key) rather than fail on unknown keys; whether it shows tooling as a tag or a filter is open.
<!-- SECTION:NOTES:END -->
