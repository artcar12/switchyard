---
id: SY-39
title: 'Panel: last used from the last message, not from opening the session'
status: To Do
assignee: []
created_date: '2026-10-13 12:50'
labels:
  - panel
  - provider
dependencies: []
ordinal: 63000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
SY-35 found (spikes/REPORT.md, SY-35 section) that opening an old session in the Claude app resets the live file's statusUpdatedAt, which the panel uses as an idle tile's standby clock (liveSince in ui/src/panel/model.ts), so the tile looks just used. The transcript's last real message (user prompt or main-thread assistant message) moves only when a message is sent and is cheap to keep in the transcript scan.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Claude Code rows carry last_message (ms): the later of the transcript's last real user prompt and last main-thread assistant message, from the existing incremental scan
- [ ] #2 Idle live and dormant tiles age (STANDBY window) and show their clock from last_message, falling back to today's values only when there is no message yet; busy, waiting and error keep status_since
- [ ] #3 Recency ordering and the dashboard's last activity use last_message; change detection and search re-indexing keep last
- [ ] #4 opencode uses its newest message's time_created and agy its newest user or model step's time; opening a session in each tool's own UI is checked not to move them
- [ ] #5 Fixture tests: opening (new process, no new entries) leaves last_message unchanged; a prompt and a reply move it
<!-- AC:END -->
