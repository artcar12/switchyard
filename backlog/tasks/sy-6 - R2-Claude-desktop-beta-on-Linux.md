---
id: SY-6
title: 'R2: Claude desktop beta on Linux'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-07 21:37'
labels:
  - phase-0
  - research
  - linux
dependencies: []
ordinal: 6000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Research (spec §6 R2). On the Latitude: the record layout under ~/.config/Claude, the live-file entrypoint, whether claude:// deep links route to the running app, and what the process tree looks like (for owner resolution). Compare with the Mac format ccsession reads. If opening does not work, Linux desktop sessions fall back to a terminal resume (R3). Deferred until the Latitude is available.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 REPORT.md documents the Linux layout and lists every difference from the Mac format (or states there are none)
- [ ] #2 REPORT.md states whether claude:// deep links route to the running app, with the exact command tried
- [ ] #3 A process-tree snapshot (ps -ef --forest) of a running session is saved under spikes/r2-linux-desktop/
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Mac-side prep only until the Latitude is available: spike code and scripts ready to run there.

Collector reviewed and fixed (8519da5): detached deep-link opener (no 20 s hang), records at any depth, timestamped results, hostname scrub, tracked linux-snapshot/. Docker smoke test passes. Waiting on the Latitude run (LATITUDE.md).
<!-- SECTION:NOTES:END -->
