---
id: SY-13
title: 'Phase 2: Claude reader + engine'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 04:25'
updated_date: '2026-10-08 14:02'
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
- [x] #1 All Claude fixtures (copied + generated) pass on macOS and Linux in CI, on the real platform with {{PID}}/{{PROC_START}}/{{DEAD_PID}} placeholders
- [x] #2 Snapshot output validates against the schema (session.v1.json or its successor)
- [x] #3 scripts/diff-ccsessiond.sh is clean on the Mac (normalised switchyard --once --json vs ccsessiond /v1/live + /v1/sessions)
- [x] #4 First snapshot <= 2 s cold; owner pid set for both Mac Claude instances
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
AC4: first snapshot 0.77 s cold (met); owner pid for both Mac instances pending, since Claude-personal wasn't running. Moved to SY-12.

2026-10-08, after phase 7 (377fa90), Mac, release build: 'switchyard --once --prime-only' wall time 1.94, 1.71, 1.87 s (file cache warm, so not a true cold start; target <= 2 s, little margin). Live Claude rows: 6 of 6 have an owner, all from the one Claude instance running at the time; the second instance wasn't running, so 'both instances' stays for SY-12.

2026-10-08, M2 (Arthur, Mac, release build, both Claude desktop instances running): live desktop rows 11 of 11 have owner pid and data_dir set; 10 resolve to the default-dir instance and 1 to the --user-data-dir instance, matching the claude processes' ppid chains (10 and 1). Counts only, from switchyard --once --json.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Phase 2 done on its automated gates: fixtures pass on both OSes in CI, schema validation, oracle diff clean on the Mac, first snapshot under 2 s. Owner pid for the second Mac instance is Arthur's check in SY-12.

AC4 closed by Arthur's M2 check in SY-12: owner pid set for both Mac instances (11 of 11 live desktop rows).
<!-- SECTION:FINAL_SUMMARY:END -->
