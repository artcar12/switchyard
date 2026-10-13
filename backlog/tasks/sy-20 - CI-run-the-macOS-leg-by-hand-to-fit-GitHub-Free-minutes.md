---
id: SY-20
title: 'CI: run the macOS leg by hand to fit GitHub Free minutes'
status: To Do
assignee:
  - '@claude'
created_date: '2026-10-08 13:23'
updated_date: '2026-10-13 13:01'
labels:
  - ci
dependencies: []
ordinal: 44000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
GitHub Actions on the artcar12 account stopped starting jobs (failed payment / spending limit); the owner will not pay per build. The 2,000 free minutes a month are shared by all private repos. Last 30 days: ai_vis ~400 min Linux, HomeOrganizerApp ~150 Linux, switchyard 222 Linux + 100 macOS over 69 runs. macOS minutes likely count ~10x against the allowance (third-party sources; GitHub docs only say macOS costs more, overage $0.062/min vs $0.006 Linux; owner can confirm at github.com/settings/billing), so switchyard macOS alone is ~1,000+ of the 2,000. The repo stays private. Keep every check; change only when the macOS leg runs and skip runs that cannot affect the build.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Ubuntu job still runs on push to main and on pull_request to main with fmt, clippy, UI build and tests, cargo build/test, generated-types check and the release build
- [ ] #2 macOS leg (all checks, including the claude-open sidecar build and the unsigned .app bundle check) runs only on workflow_dispatch
- [x] #3 Workflow header says why macOS is manual and what a PR no longer proves
- [ ] #4 Pushes and PRs that touch only docs/, backlog/, spikes/, README.md, CLAUDE.md or LICENSE do not start CI
- [x] #5 Workflow YAML validated (actionlint or equivalent)
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Split triggers: Ubuntu on push/PR to main as now; macOS only on workflow_dispatch via a dynamic matrix (fromJSON on github.event_name), so every step stays shared and unchanged.
2. paths-ignore on push and pull_request for docs/, backlog/, spikes/, README.md, CLAUDE.md, LICENSE (not **.md: crates/core/tests fixtures README is read by the scrub test).
3. Concurrency key gains github.event_name so a push to main cannot cancel a manual macOS run on main.
4. Header comment, README checks section and spec §4/§12 say macOS is manual and what a PR no longer proves.
5. actionlint; fresh-context review; branch, PR, no merge.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Options weighed:
- A (chosen): macOS leg on workflow_dispatch only, Ubuntu per push/PR, docs-only paths-ignore. Free, keeps every check; cost is no per-PR macOS proof. Mitigated by local Mac builds (dev machine is a Mac) and a manual run before releases.
- B: self-hosted runner on the Mac for the macOS leg. Free and keeps per-PR macOS, but needs the Mac on and awake and a registered runner, and runs repo code on the owner machine (acceptable: private repo, no fork PRs). Left as an option for the owner; not installed.
- C: macOS on a schedule (e.g. weekly). Rejected: runs even with no changes, and cron on a quiet repo still spends macOS minutes.
- D: macOS on release tags. Not added: the repo has no tags and no tag-based release flow; workflow_dispatch covers "before a release". Easy to add later (push: tags: [v*] plus the event in the matrix condition).
- E: macOS only when macOS-relevant paths change. Rejected: cfg(target_os=macos) code lives across crates/core and app, so a path filter would miss real macOS changes and give false confidence.
- F: drop push-to-main runs after a PR. Rejected: most work is pushed straight to main, and main pushes save the rust cache that PRs reuse.
Measured (last 30 days, 69 runs, all push): 35 of 69 head commits touched only docs/backlog/spikes/README/CLAUDE.md, so paths-ignore would have skipped about half the Linux runs too.

Review (fresh context): no AC defects. Applied: rust-cache save-if also on workflow_dispatch, since macOS runs only by hand and would otherwise always start cold (caches unused 7 days are evicted anyway). Noted, not changed: a branch cut before this merges has no workflow_dispatch trigger, so `gh workflow run CI --ref <old-branch>` returns 422 until rebased. If the repo goes public (free macOS minutes) or gets required status checks, revisit: a required macos-latest check would never report on PRs, and paths-ignore would leave docs-only PRs waiting on a required ubuntu check.

PR artcar12/switchyard#1 run 37784476890 (pull_request): matrix produced only ubuntu-24.04 (no macOS job), but the job was not started: "recent account payments have failed or your spending limit needs to be increased". AC1 (Ubuntu checks pass), AC2 (macOS on dispatch) and AC4 (docs-only skip) stay open until minutes reset and this is on main; dispatch needs the trigger on the default branch. AC3 checked by reading the header; AC5 by actionlint 1.7.7 (clean).

Parked 2026-10-13 (Arthur): the GitHub Actions quota/billing won't be fixed this cycle, so the Ubuntu leg stays red. When the quota rotates, spend it carefully: AC4's path filters first, cancel superseded runs (concurrency), and no Linux runs that duplicate the self-hosted Mac leg's work without reason.
<!-- SECTION:NOTES:END -->
