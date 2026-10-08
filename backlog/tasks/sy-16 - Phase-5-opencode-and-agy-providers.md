---
id: SY-16
title: 'Phase 5: opencode and agy providers'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 07:52'
updated_date: '2026-10-08 07:52'
labels:
  - phase-5
dependencies: []
references:
  - spikes/REPORT.md
  - spikes/r1-formats
priority: high
ordinal: 33000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spec §2: opencode and agy sessions show up as tiles next to Claude's, behind the provider layer. R1 (SY-5) documented both stores, live detection and resume; decisions in spec §12 (opencode non-bash waiting from storage plus log; agy read through a private copy). Arthur's phase 5 checks are batched in SY-12.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Provider fixtures pass in CI on both OSes
- [ ] #2 Arthur's phase 5 checks are listed in SY-12
<!-- AC:END -->
