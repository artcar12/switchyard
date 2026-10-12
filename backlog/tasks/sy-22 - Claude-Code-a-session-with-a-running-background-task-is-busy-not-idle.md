---
id: SY-22
title: 'Claude Code: a session with a running background task is busy, not idle'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 13:58'
updated_date: '2026-10-12 16:19'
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
- [x] #1 A live Claude Code session whose live file says idle but whose transcript has a background Bash task without a final task-notification shows Busy, with status_since at that task's launch
- [x] #2 When the last background task's final notification (or TaskStop) arrives, the session goes back to Idle, with status_since at that time
- [x] #3 A background task launched before the current process started does not keep a resumed session Busy
- [x] #4 Monitor tasks are covered the same way if their transcript shape allows it; if not, the reason is in the task notes
- [x] #5 Fixture tests (scrubbed) cover a running shell, a finished shell, a stopped shell and a pre-restart shell
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Treat a Bash result carrying toolUseResult.backgroundTaskId as a background task in TranscriptScan (same agents/ended map as background agents), launched at the Bash call; it ends at the first task-notification for its id whose status isn't running, or at a TaskStop on it.
2. lay_over() already turns live Idle into Busy from the earliest running launch, back to Idle at the last end, with the started-1000 restart guard.
3. Divergence fixture divergences/background-shell-transcript (running, finished, stopped, pre-restart, monitor) plus unit tests.
4. Fresh-context review; fix; merge.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-12, implementation (wave1/bg-shell 31c7c09): background shells keyed by toolUseResult.backgroundTaskId; final statuses seen in real transcripts (counts only): completed, failed, killed, stopped. ccsession v0.5.1 has no transcript rule for shells (it maps the CLI live status 'shell'), so this is a recorded divergence.

AC4, Monitor not covered: Monitor results carry toolUseResult.taskId and can end with a final notification or TaskStop, but a Monitor that reaches its timeout writes no final <status>; its last notification is an ordinary <event> (11 of 40 timed monitors on this Mac). Wording-based detection is unreliable (the monitored output can contain the same words). Launch + timeoutMs is a hard upper bound, but the reader has no notion of 'now' and the transcript doesn't change when the timeout passes, so nothing would trigger a re-read; counting monitors would keep a session Busy until restart. A time-based fix is possible later.

Review round 1 (fresh context): no correctness defects; fixing: Monitor reason wording, s-stopped fixture timing, first_copy_uuid per entry (a [Bash, Agent] entry would drop the Agent), README note on long-lived background processes.

Review round 2 (fresh context): no correctness defects. Known limits, not fixed: (a) fixture s-stopped's live statusUpdatedAt (12:01:10) is earlier than its last turn, which a real live file can't be; it was set that way so the fixture exercises the TaskStop time (round 1), and the unit test task_stop_ends_a_background_shell covers the same path. (b) Unverified edge case: if a session launches a background shell, the user switches to another session in the same Claude process (/clear or /resume), the shell's notification lands in the other transcript, and the user then resumes the first session in that process, it would show Busy from the old launch until the process exits. (c) A long-lived run_in_background process (dev server, tail -f) keeps the session Busy for the process's life, documented in the fixture README. Pre-existing flaky test open::spawn::tests::a_timeout_kills_the_whole_group (fails ~7/10 alone on main on this Mac, not timing) is outside this ticket; offered to Arthur as a separate task.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Background shells now keep a Claude Code session Busy. A Bash result with toolUseResult.backgroundTaskId (run_in_background or sent to the background) starts a task in TranscriptScan's existing background-agent map, timed from the Bash call; it ends at the first task-notification for its id whose status isn't running (completed, failed, killed, stopped seen) or at a TaskStop. lay_over() then turns a live Idle into Busy from the earliest running launch and back to Idle at the last end, with the existing restart guard. The first-copy uuid check now runs once per entry, so one entry with two tracked calls registers both. Monitor is not counted: a timed-out Monitor writes no final status and the reader has no clock to apply launch + timeoutMs (notes). Verified by the divergence fixture divergences/background-shell-transcript (running, finished, stopped, pre-restart, monitor) and unit tests in transcript.rs; fmt, clippy -D warnings and cargo test --workspace pass; two fresh-context reviews. Merged as 31c7c09 + 986361d.
<!-- SECTION:FINAL_SUMMARY:END -->
