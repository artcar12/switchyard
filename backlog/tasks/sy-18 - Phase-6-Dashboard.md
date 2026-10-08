---
id: SY-18
title: 'Phase 6: Dashboard'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 08:38'
updated_date: '2026-10-08 08:38'
labels:
  - phase-6
dependencies: []
references:
  - docs/switchyard-spec.md
priority: high
ordinal: 38000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spec §2 Dashboard row and §5 phase 6: the dashboard (copied from claude-dash, stripped in phase 1) needs real data behind it: search, projects and history, Needs-you, the session drawer, the two settings tabs, the config file with live reload, and classification with the per-project flip. Today the project, search and facet routes answer with empty bodies. Arthur's phase 6 check (click through each screen on Mac and Linux, light and dark) is batched in SY-12.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Golden tests per /api route pass in CI on both OSes
- [ ] #2 Search finds sessions by title, prompt and summary words
- [ ] #3 A config edit is picked up without a restart
- [ ] #4 Arthur's phase 6 checks are listed in SY-12
<!-- AC:END -->
