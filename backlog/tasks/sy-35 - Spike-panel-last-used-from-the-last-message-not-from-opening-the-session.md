---
id: SY-35
title: 'Spike: panel "last used" from the last message, not from opening the session'
status: To Do
assignee: []
created_date: '2026-10-12 15:09'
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
- [ ] #1 Test on a throwaway session and record which timestamps change when it's opened in the Claude app without sending a prompt: the session file's `statusUpdatedAt`, the app's `lastActivityAt`, the transcript's last-entry timestamp, and the timestamp of the last user or assistant message
- [ ] #2 Do the same for sending one prompt, to confirm the last-message timestamp moves then
- [ ] #3 Name a field or rule that changes only when a message is sent, and check that it is available cheaply for both live and closed sessions
- [ ] #4 Write up a recommendation: what the STANDBY window, the tile clock and the ordering should use, any effect on the dashboard's "last activity", and what to do for opencode and agy sessions. The findings go in `spikes/REPORT.md`
<!-- AC:END -->
