---
id: SY-15
title: 'Phase 4: Open + resume'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 07:52'
updated_date: '2026-10-08 14:15'
labels:
  - phase-4
dependencies: []
references:
  - docs/switchyard-spec.md
  - spikes/REPORT.md
priority: high
ordinal: 30000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A tile click has to take the user to the session: Claude desktop sessions in the owning instance (Mac through the claude-open sidecar, Linux through xdg-open claude:// per R2), CLI sessions in the default terminal running the agent's resume command (R3). POST /api/sessions/{id}/open is a stub until now. Arthur's phase 4 checks (open each kind on throwaway sessions, record the consent prompt wording) are batched in SY-12.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Routing unit tests, exit-code mapping tests and resume command builder tests per provider pass in CI on both OSes
- [x] #2 Arthur's phase 4 checks are listed in SY-12
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-08, Arthur's M6 on the Mac (release build, signed claude-open inside): a desktop tile from each Claude instance opened the right account's window on that session. No Automation prompt wording was reported.

2026-10-08, Arthur's M7 on the Mac (release build): Open on an ended Claude CLI session in the dashboard opened Terminal in its cwd running claude --resume. Note: the panel shows live sessions only, so ended sessions are resumed from the dashboard (checklist wording corrected).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Open and resume: core routing, sidecar, open review fixes and the opening state (SY-15.1–15.3). Routing, exit-code mapping and resume builder tests green in CI on macos-latest and ubuntu-24.04 (4856491). Arthur's phase 4 checks are in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
