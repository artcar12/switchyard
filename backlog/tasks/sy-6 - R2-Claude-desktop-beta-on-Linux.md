---
id: SY-6
title: 'R2: Claude desktop beta on Linux'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-08 03:36'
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
- [x] #1 REPORT.md documents the Linux layout and lists every difference from the Mac format (or states there are none)
- [x] #2 REPORT.md states whether claude:// deep links route to the running app, with the exact command tried
- [x] #3 A process-tree snapshot (ps -ef --forest) of a running session is saved under spikes/r2-linux-desktop/
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Mac-side prep only until the Latitude is available: spike code and scripts ready to run there.

Collector reviewed and fixed (8519da5): detached deep-link opener (no 20 s hang), records at any depth, timestamped results, hostname scrub, tracked linux-snapshot/. Docker smoke test passes. Waiting on the Latitude run (LATITUDE.md).

Latitude run 2026-10-07 (desktop 2.26454.2 .deb): records/live files match the Mac format (depth 2, same keys); differences in COMPARE.md F. procStart is a digit string on Linux (collect.py's MISMATCH was its own parse failure); exact meaning being confirmed in Latitude step 3. Deep links: running -> record focused in 2 s, window not raised (GNOME chip); cold -> started and opened the session in 10 s.

Step 3: procStart = /proc/<pid>/stat field 22 (ticks since boot), confirmed 3/3; link-started main carries the claude:// URL; an open idle desktop session may have no live process until used.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Linux desktop record and live-file format documented against the Mac (COMPARE.md, REPORT.md R2): same layout and keys; differences are data dir, procStart format, main exe without --user-data-dir, one-hop owner chain. xdg-open claude://claude.ai/epitaxy/<id> routes running and cold. ps -ef --forest saved in linux-snapshot/.
<!-- SECTION:FINAL_SUMMARY:END -->
