---
id: SY-24
title: 'Classification: read work/personal from the shared project-classes file'
status: To Do
assignee:
  - '@claude'
created_date: '2026-10-08 15:45'
updated_date: '2026-10-13 13:06'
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
- [x] #1 Switchyard classifies projects from ~/.config/project-classes.json when it exists: listed keys and prefix matches are work, everything else takes the file's default; the account rule still decides only for sessions with no project
- [x] #2 Editing the file reclassifies at the next tick without a restart, like config.json today; a malformed file keeps the last good classification and is reported by switchyard doctor
- [ ] #3 A per-project flip made in the UI writes to the shared file, so the file stays the one source; existing class_override rows and any work_repos entries are migrated into it once, and work_repos is then dropped or documented as deprecated
- [x] #4 Without the file, behaviour is as today (work_repos, flips, default_class)
- [x] #5 Spec §2 Classification and the config docs name the shared file; tests use generic fixture project names only
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Read ~/.config/project-classes.json (XDG on Linux; path injected so tests never touch the real file) into classify::Rules; listed keys and prefix* entries are work, else the file's default; account rule only for sessions with no project.
2. Engine polls it every 2 s like config.json; a malformed file keeps the last good rules (last-good copy in the app data dir for cold starts) and is reported in the UI banner and switchyard doctor.
3. POST /api/override writes the file atomically, rewriting only the changed list and keeping _doc, tooling, unknown keys and layout; one-time migration (store flag) moves class_override work flips and work_repos into it; work_repos documented deprecated.
4. Spec §2/§3 and §12 defaults; tests with temp dirs and generic names; two independent reviews (load-bearing: writes the owner's file).
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
The file also has an optional "tooling" list: work projects that are internal tooling, each also listed in "work". Switchyard must accept the key (and the "_doc" key) rather than fail on unknown keys; whether it shows tooling as a tag or a filter is open.

Implemented on wave1/project-classes 11a2a5e (SY-25: 3950fbf). Defaults are in spec §12 entries marked default (change if wrong). First launch of the new build on the Mac: if config.json checks out, the one-time move appends stored work flips and work_repos entries the file doesn't already make work to its work list; nothing is removed; a store flag stops it running again. Not covered (out of scope): switchyard --once (CLI) ignores the shared file; the move runs only at launch.

Merged 57ff491 (11a2a5e, 3950fbf, 14cd4bd, feeea67, 7fbd285, 60131ea, 36199be). Four review rounds (Claude + opencode each of rounds 1 and 3, Claude rounds 2 and 4). The automatic one-off move was replaced by an explicit command, `switchyard classes migrate` (dry run counts; --apply adds; a record in the app data dir makes a later --apply refuse unless --again). Under the shared file, a UI flip writes the file and mirrors in the store (personal kept as a stored personal flip, work drops it, null leaves it), so the move can't undo a later UI choice. The store is read read-only (mode=ro, readonly_shm or immutable with a -shm re-check). Store migration 5 drops the interim app_flag table. Full gates on main: ui 171, workspace 402 tests. AC3 stays open until Arthur runs the move on his Mac (SY-12): the code is merged, his 2 stored flips are not in the file yet.

Parked 2026-10-13 (Arthur): AC3's one-time migration (switchyard classes migrate, then --apply) won't be run now. The code is on main; the real ~/.config/project-classes.json is unchanged and the class_override rows stay in the store.

Correction 2026-10-13 (Arthur): AC3's migration will be run, after SY-39 lands and a build from main is installed. Not parked.
<!-- SECTION:NOTES:END -->
