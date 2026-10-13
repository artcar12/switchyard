---
id: SY-35
title: 'Spike: panel "last used" from the last message, not from opening the session'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 15:09'
updated_date: '2026-10-13 12:50'
labels:
  - panel
dependencies: []
type: spike
ordinal: 59000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Clicking into an old session in the Claude app makes it look recently used: its tile shows up as idle on the panel and stays for the whole STANDBY window, even though no prompt was sent. The reason is that the standby clock for a live idle session comes from the session file's status time (`statusUpdatedAt` in `~/.claude/sessions/<pid>.json`). Opening a session in the app starts a new process, so that time resets to now. Closed (dormant) sessions use `last` instead, which is the later of the Claude app's `lastActivityAt` and the timestamp of the transcript's last entry of any kind. Opening a session may move either of those too. Arthur wants "last used" to mean the time of the last real message.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Test on a throwaway session and record which timestamps change when it's opened in the Claude app without sending a prompt: the session file's `statusUpdatedAt`, the app's `lastActivityAt`, the transcript's last-entry timestamp, and the timestamp of the last user or assistant message
- [x] #2 Do the same for sending one prompt, to confirm the last-message timestamp moves then
- [x] #3 Name a field or rule that changes only when a message is sent, and check that it is available cheaply for both live and closed sessions
- [x] #4 Write up a recommendation: what the STANDBY window, the tile clock and the ordering should use, any effect on the dashboard's "last activity", and what to do for opencode and agy sessions. The findings go in `spikes/REPORT.md`
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. spikes/sy35-last-used/watch.py logs, per desktop session, the record's lastActivityAt/lastFocusedAt/latestUserFrameAt/completedTurns, the live file's pid/status/statusUpdatedAt/startedAt/updatedAt, and the transcript's last entry, last real user message and last assistant timestamps (ids and times only).
2. Arthur (2 min): open an old session without typing; then send one prompt in a throwaway session. The watcher runs in the background meanwhile.
3. From the log: which fields move on open vs on a prompt (AC1, AC2); pick the field/rule that moves only on a message and check its cost for live and closed sessions (AC3).
4. Recommendation for STANDBY, tile clock, ordering, dashboard last activity, opencode/agy in spikes/REPORT.md (AC4).
<!-- SECTION:PLAN:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Ran 2026-10-13 with Arthur clicking, watcher logging every desktop record, live file and transcript. Opening an old session moved only lastFocusedAt and the live file (new process: statusUpdatedAt, startedAt), not lastActivityAt or the transcript; sending a prompt moved the transcript's last user and assistant messages, lastActivityAt, latestUserFrameAt and completedTurns. The fix: idle and dormant tiles, ordering and the dashboard's last activity should use the transcript's last real message (cheap: the scan already classifies entries); busy/waiting/error keep status_since; opencode and agy use their newest message's time. Write-up in spikes/REPORT.md (SY-35 section); implementation filed as SY-39.
<!-- SECTION:FINAL_SUMMARY:END -->
