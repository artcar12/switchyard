---
id: SY-13
title: 'Phase 2: Claude reader + engine'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 04:25'
updated_date: '2026-10-08 04:25'
labels: []
dependencies: []
priority: high
ordinal: 17000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spec §5 phase 2 and §4. Port ccsession v0.5.1 (~/Projects/ccsession: reader.py, owner.py, daemon.py's live/index loop) into crates/core: platform layers for macOS and Linux, the Claude Code provider, and the engine with prime(). Python is the test oracle, not the runtime. Arthur check: none for this phase.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 All Claude fixtures (copied + generated) pass on macOS and Linux in CI, on the real platform with {{PID}}/{{PROC_START}}/{{DEAD_PID}} placeholders
- [ ] #2 Snapshot output validates against the schema (session.v1.json or its successor)
- [ ] #3 scripts/diff-ccsessiond.sh is clean on the Mac (normalised switchyard --once --json vs ccsessiond /v1/live + /v1/sessions)
- [ ] #4 First snapshot <= 2 s cold; owner pid set for both Mac Claude instances
<!-- AC:END -->
