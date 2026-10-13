---
id: SY-41
title: 'Last use follow-up: opencode reply end, search and summary prompt'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-13 14:13'
updated_date: '2026-10-13 14:17'
labels:
  - search
  - provider
dependencies:
  - SY-39
ordinal: 65000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
SY-39 left two things on last (newest store activity) or on when a reply began, and Arthur chose (2026-10-13, answering the SY-39 report) to move them to last use: opencode's last_message should be when the newest reply finished (message time.completed), not when it began; search results (session and project hits, their order and age) and the summary prompt's 'last active' should use last use (last_message, else last) like the rest of the UI.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 opencode last_message is the newest message's completion time, else its creation time when it has none (a user message, or a reply still streaming)
- [ ] #2 Search session and project hits carry last use, and equal-rank hits order by it
- [ ] #3 The summary prompt's 'last active' is the session's last use
- [ ] #4 Tests cover each: opencode fixture with a completed reply, search ordering by last use, summary prompt line
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. opencode: last_message = max over messages of completed.unwrap_or(created); update the provider test (SQL max of coalesce(completed, created)) and Session/spec docs.
2. Search store: hashes() stores s.last_used() in the last column (stored rows heal on the first sync: their stored last differs, so a plain update rewrites it; no version bump). Docs: module, SessionHit/ProjectHit.last. Test: a session with old last_message and newer last ranks below one used later.
3. Summary prompt: last active from s.last_used(); test line.
4. Spec §12 entry; gates; review; merge, push.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Implemented: opencode last_message = max(completed else created); search store keeps last_used() in its last column (hits dated/ordered by it, projects' MAX too); summary prompt 'last active' from last_used(). Tests: opencode fixture check (user-shell-done: reply end, not start; mutation-checked against the old code), search hits_are_dated_and_ordered_by_last_use (order, project last, reopen writes nothing, stale stored rows healed), prompt last_active_is_the_last_use. Spec §12 entry added.
<!-- SECTION:NOTES:END -->
