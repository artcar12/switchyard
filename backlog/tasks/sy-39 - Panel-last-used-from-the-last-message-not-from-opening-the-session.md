---
id: SY-39
title: 'Panel: last used from the last message, not from opening the session'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-13 12:50'
updated_date: '2026-10-13 13:00'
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

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Branch sy-39-last-message (worktree admiring-hawking-1fd176).
1. Session gains last_message: Option<i64> (serde default), plus Session::last_used() = last_message or last. Schema snapshot.v1.json and ts-rs bindings follow.
2. Claude Code: TranscriptScan keeps the timestamp of the last real user prompt (the turns branch: not meta, sidechain, tool result, interrupt or <...> wrapper) and of the last main-thread assistant entry; Facts.last_message = the later. build_session copies it; live-only rows have none (fallback).
3. opencode: max message created (data.time.created, else time_created). agy: max created_at of USER_INPUT / PLANNER_RESPONSE transcript lines.
4. Recency: engine snapshot order, /api/sessions sort and from/to on last_used; /api/live orders idle rows by last_message, else status_since; projects' activity: ended = last_used, live idle = last_message when known, busy/waiting/error = latest of last_message, status_since (fallback unchanged). Search index and change detection keep last.
5. UI: panel liveSince idle = last_message ?? status_since ?? last ?? started; busy/waiting/error keep status_since; endedSince = last_message ?? last ?? created. Dashboard live card, idleHidden, Sessions/ProjectDetail/drawer ages and timeline use last_message ?? last. detailKey keeps last. Mock transport carries last_message.
6. Tests: transcript unit tests; claude_reader fixture test (open = new live file, no entries: last_message unchanged; prompt moves it; reply moves it); opencode and agy assertions; UI model tests. Bless api goldens.
7. Spec §12 entry (defaults, change if wrong); SY-12 gains by-eye checks incl. opencode/agy UIs.
8. Gates, fresh-context review, merge to main, gates on main, push.
<!-- SECTION:PLAN:END -->
