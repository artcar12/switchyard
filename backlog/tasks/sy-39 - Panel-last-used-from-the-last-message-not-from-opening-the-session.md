---
id: SY-39
title: 'Panel: last used from the last message, not from opening the session'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-13 12:50'
updated_date: '2026-10-13 13:52'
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
- [x] #1 Claude Code rows carry last_message (ms): the later of the transcript's last real user prompt and last main-thread assistant message, from the existing incremental scan
- [x] #2 Idle live and dormant tiles age (STANDBY window) and show their clock from last_message, falling back to today's values only when there is no message yet; busy, waiting and error keep status_since
- [x] #3 Recency ordering and the dashboard's last activity use last_message; change detection and search re-indexing keep last
- [x] #4 opencode uses its newest message's time_created and agy its newest user or model step's time; opening a session in each tool's own UI is checked not to move them
- [x] #5 Fixture tests: opening (new process, no new entries) leaves last_message unchanged; a prompt and a reply move it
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

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Implemented on branch sy-39-last-message, three fresh-context review rounds. Round 1: <synthetic> assistant entries no longer count, prompt/reply times take the max, docs and a vacuous test loop fixed. Round 2: a bump of last_message from the live file's idle time (to hide a <=2 s index lag after short turns) was dropped: a running CLI process that /resumes another session would have made it look just used; the lag is documented in spec §12. Unknown status keeps status_since everywhere. Round 3: agy fixture now asserts exact values. Left as is, by design: search results and the summary prompt's 'last active' still use last; opencode/agy times are when the newest message or step began (AC4 as written); project page orders an unknown live row by its status time while its timeline dates it by last use. Inherited: a prompt whose text starts with '<' (e.g. IDE file context blocks, unverified) isn't a real prompt for turns or last_message. Pre-existing flaky test: providers::opencode::tests::candidates_from_the_process_table_match_a_full_read (two reads of the live process table race other processes; passes alone).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Session rows carry last_message (ms), null before the first message. Claude Code: the later of the transcript's last real prompt and last main-thread assistant entry (not <synthetic> ones, API errors aside), from the incremental scan. opencode: the newest message's creation. agy: the newest USER_INPUT/PLANNER_RESPONSE created_at. Idle and dormant panel tiles take their clock and standby window from it, falling back to the old values with no message; busy, waiting, error and unknown keep status_since. Snapshot order, /api/sessions sort and from/to, /api/live's idle ranking, project activity, the dashboard's live cards and hide-idle, the Sessions list, project timeline and drawer use the last use (last_message, else last). Change detection, detailKey and the search index keep last. Schema, ts-rs bindings, mock transport and spec §12 (defaults, change if wrong) updated. Verified: transcript unit test (prompts, replies, meta/sidechain/tool result/wrapper/interrupt/system/synthetic/API error), claude_reader fixture test (opening with a new live file and no entries leaves last_message unchanged while status_since moves; a prompt after the open and the reply each move it), opencode (newest message; a rename moves last, not last_message) and agy (exact per fixture, incremental scan) tests, API/engine/projects ordering tests, panel and views vitest; all gates green on the merge commit. AC4's by-eye half (opening in opencode's and agy's own UIs doesn't move it) is Arthur's check in SY-12, with the Claude app and terminal checks.
<!-- SECTION:FINAL_SUMMARY:END -->
