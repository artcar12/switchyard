---
id: SY-15
title: 'Phase 4: Open + resume'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 07:52'
updated_date: '2026-10-08 07:52'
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
- [ ] #1 Routing unit tests, exit-code mapping tests and resume command builder tests per provider pass in CI on both OSes
- [ ] #2 Arthur's phase 4 checks are listed in SY-12
<!-- AC:END -->
