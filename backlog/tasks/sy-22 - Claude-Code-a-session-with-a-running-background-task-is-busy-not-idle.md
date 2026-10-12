---
id: SY-22
title: 'Claude Code: a session with a running background task is busy, not idle'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 13:58'
updated_date: '2026-10-12 15:15'
labels: []
dependencies: []
ordinal: 46000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
A Claude desktop session whose turn has ended but which still runs a background task (the app shows "1 running task") is labelled IDLE in the panel. Seen 2026-10-08 on a session waiting on a `run_in_background` Bash command (`until pgrep ...; do sleep 20; done`): its live file `~/.claude/sessions/<pid>.json` said `status: "idle"`, not `"shell"`, so the live file alone does not report it.

It is detectable from the transcript. A background Bash call has a `tool_result` reading `Command running in background with ID: <id>`; it ends with a user entry containing `<task-notification><task-id><id></task-id>...` (or a TaskStop on that id). The scanner already does this for background agents: `TranscriptScan.agents` / `ended` / `notified()` in `crates/core/src/providers/claude_code/transcript.rs`, and `lay_over()` in `rows.rs` turns live Idle into Busy while one runs. Background shells (and Monitor, if it uses the same notification shape) are not counted. Check the notification status values and what a session restart does to tasks it launched before (the existing `started - 1000` guard on agents).
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A live Claude Code session whose live file says idle but whose transcript has a background Bash task without a final task-notification shows Busy, with status_since at that task's launch
- [ ] #2 When the last background task's final notification (or TaskStop) arrives, the session goes back to Idle, with status_since at that time
- [ ] #3 A background task launched before the current process started does not keep a resumed session Busy
- [ ] #4 Monitor tasks are covered the same way if their transcript shape allows it; if not, the reason is in the task notes
- [ ] #5 Fixture tests (scrubbed) cover a running shell, a finished shell, a stopped shell and a pre-restart shell
<!-- AC:END -->
