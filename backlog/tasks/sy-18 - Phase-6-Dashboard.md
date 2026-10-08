---
id: SY-18
title: 'Phase 6: Dashboard'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 08:38'
updated_date: '2026-10-08 14:48'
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
- [x] #1 Golden tests per /api route pass in CI on both OSes
- [x] #2 Search finds sessions by title, prompt and summary words
- [x] #3 A config edit is picked up without a restart
- [x] #4 Arthur's phase 6 checks are listed in SY-12
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-08, Arthur's M11 on the Mac (release build), light and dark: drawer conversation (You/Agent runs, 'N earlier turns not shown', '(cut)'), project timeline and branches, 'N quiet idle hidden' note, and ⌘K search by title or prompt word all passed.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Phase 6 dashboard: FTS search (SY-18.1), config reload, doctor validation and class flips (SY-18.2), projects, Needs-you and the session drawer (SY-18.3). Golden tests per route green in CI on both OSes (e1be4e8); Arthur's phase 6 checks are in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
