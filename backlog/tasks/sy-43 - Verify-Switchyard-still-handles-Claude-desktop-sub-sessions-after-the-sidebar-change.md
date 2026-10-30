---
id: SY-43
title: >-
  Verify Switchyard still handles Claude desktop sub-sessions after the sidebar
  change
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-23 17:43'
updated_date: '2026-10-30 15:00'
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
- [x] #1 With a parent session that has started a child session, both appear in the Switchyard snapshot (--once --json) with the right instance, title, status and owner pid
- [x] #2 The child session shows the correct waiting/busy/idle state, including while it runs and when it ends a turn
- [ ] #3 Open and resume from the panel focus the right session for both parent and child
- [ ] #4 Archiving a child, and archiving a parent that has children, behaves as before and leaves the other session intact
- [x] #5 Any difference from the old on-disk shape is recorded (Claude desktop version, field names) and, if the reader breaks, a fixture is added under crates/core/tests/fixtures/claude and a fix ticket is filed
- [x] #6 If nothing broke, the ticket notes the Claude desktop version it was verified against
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. AC1/AC2: compare --once --json against the desktop records for every linked child and its parent (ids, instance, status, owner pid, counts only).
2. AC5/AC6: record the Claude desktop version and compare the shape of every record and live-file field the reader uses, linked vs other.
3. Defect found in step 2's transcript check: linked children's prompts lead with a <system-reminder> block, which the text rule skips. Fix in the Claude reader (strip leading app context blocks before the text rule), divergence fixture + test, spec §12 line.
4. AC3/AC4: check owner routing and archive per record in code and tests; append Arthur checks to SY-12.
5. Gates, merge to main.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-30, Mac, Claude desktop 4.4212.0 (CFBundleShortVersionString and CFBundleVersion, /Applications/Claude.app). Linked children: records with a spawnedFrom object (sessionId = the parent's local_<id>, taskId, title; sometimes name, sideSession, sharedFolder, userFork, btw, sharedCheckout). 138 of 457 records.

AC1 (switchyard --once --json vs the records, ids and counts only): all 138 children and all 138 parents are in the snapshot with the record's instance, host_session_id, title, archived flag and an owner (data dir + pid of the owning app). One child lives in a different instance from its parent (child in Claude, parent in Claude-personal); each shows under its own instance. 18 live linked pairs at the time.

AC2: every live linked child's status equals its live file's (2 busy, 2 idle, pid equal); idle children are ones that ended their turn, busy ones are running (this session among them). Live-file keys are the same for linked and other sessions, so waiting goes through the same path; no linked child was waiting during the check.

AC5/AC6: every record field the reader uses (cliSessionId, sessionId, originCwd, cwd, title, postTurnSummary.status_detail/needs_action/needs_user, prs, writtenBranches, isArchived, createdAt, lastActivityAt, completedTurns, initialMessage) has the same types in linked and other records; extra keys only in linked records (branch, btwLoweredFrom, gitAnchorsLookupOnly, lastTurnReport, lineageDetached, sourceBranch, spawnedFrom, spawnedFromEndNotified, transcriptUnavailable, worktreeName, worktreePath) aren't read. Every record has exactly one isArchived flag, as archive needs. The reader did mishandle one thing: a linked child's brief is a user entry that leads with a <system-reminder> block (16 of the 27 affected had no origin), and the prompt text rule skipped any entry starting with <. Before: 27 of 133 children with a transcript had no first/last prompt, and 99 more showed a later prompt as their first. Fixed in the Claude reader (transcript::unwrap_context reads past leading closed <system-reminder> and <artifact-view-context> blocks for prompt text, turns and prose; SY-42's hold clear unchanged), divergence fixture divergences/context-led-prompt.json, unit test, spec §12 line. After: 133 of 133 have a first prompt, none starting with <. No separate fix ticket, since the fix landed here. gen_claude_fixtures.py --check confirms the case differs from ccsession.

AC3/AC4 from code: open routes by the session's own hostSessionId (claude://claude.ai/epitaxy/<id>) and its own owner; archive swaps the isArchived flag of that session's record only, so parent and child are independent in Switchyard. Whether Claude itself cascades an archive to children is the app's behaviour. Both need clicks in the running apps: Arthur check added to SY-12 (SY-43 section). AC3 and AC4 wait on it.

Fresh-context review: no defects against the ACs; two low edge cases fixed (an interrupt after context blocks stays skipped; text that still holds a closing context tag after unwrapping, a block quoting its own closing tag, is left as is). Gates passed: fmt, clippy -D warnings, cargo test --workspace, generated types unchanged.
<!-- SECTION:NOTES:END -->
