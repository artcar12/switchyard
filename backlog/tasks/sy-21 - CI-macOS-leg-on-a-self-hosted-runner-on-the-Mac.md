---
id: SY-21
title: 'CI: macOS leg on a self-hosted runner on the Mac'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 13:38'
labels:
  - ci
dependencies: []
ordinal: 45000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
SY-20 moved the macOS leg to manual runs to save GitHub Free minutes, so PRs stopped proving macOS. Self-hosted runners cost no minutes. Arthur asked (2026-10-08) to set one up on his Mac so the macOS leg runs on every push and PR again. The runner runs repo code on his machine as his user: acceptable for a private repo with no fork PRs, but jobs must not touch his real HOME (Claude/opencode data, ~/.cargo, the local signing key) or his default Node 18.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A runner on the Mac is registered to artcar12/switchyard with label switchyard and starts at login as a LaunchAgent
- [ ] #2 macOS leg runs on the self-hosted runner on push to main and on PRs, with every check (sidecar build and .app bundle check included)
- [ ] #3 A manual run can still choose the GitHub-hosted macos-latest runner
- [ ] #4 Jobs run with a HOME private to the runner, not the user HOME; the bundle stays unsigned as on hosted CI
- [ ] #5 A PR run of the macOS leg passes on the self-hosted runner
- [ ] #6 Workflow header and README describe the runner, its setup and the trade-offs
<!-- AC:END -->
