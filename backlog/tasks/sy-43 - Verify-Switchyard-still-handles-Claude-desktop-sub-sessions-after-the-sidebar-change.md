---
id: SY-43
title: >-
  Verify Switchyard still handles Claude desktop sub-sessions after the sidebar
  change
status: To Do
assignee: []
created_date: '2026-10-23 17:43'
labels:
  - verification
dependencies: []
ordinal: 67000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A recent Claude desktop update appears to have changed how sub-sessions (sessions started from another session, now shown nested under their parent in the sidebar, e.g. a session started from a "New session" parent) are handled. Switchyard reads Claude desktop session records and does not model parent/child links itself, so a changed on-disk shape, owner, title or archive behaviour for these sessions could silently break tiles, waiting counts, open/resume or archive. Nothing has been checked yet; this ticket is to find out, not a known bug. A screenshot of the new nesting is the trigger; the Claude desktop version that changed it is not yet known.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 With a parent session that has started a child session, both appear in the Switchyard snapshot (--once --json) with the right instance, title, status and owner pid
- [ ] #2 The child session shows the correct waiting/busy/idle state, including while it runs and when it ends a turn
- [ ] #3 Open and resume from the panel focus the right session for both parent and child
- [ ] #4 Archiving a child, and archiving a parent that has children, behaves as before and leaves the other session intact
- [ ] #5 Any difference from the old on-disk shape is recorded (Claude desktop version, field names) and, if the reader breaks, a fixture is added under crates/core/tests/fixtures/claude and a fix ticket is filed
- [ ] #6 If nothing broke, the ticket notes the Claude desktop version it was verified against
<!-- AC:END -->
