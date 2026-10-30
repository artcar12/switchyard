---
id: SY-45
title: 'Linked sessions: show which session started another'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-30 14:14'
updated_date: '2026-10-30 17:37'
labels:
  - panel
  - dashboard
  - claude
dependencies:
  - SY-43
  - SY-44.2
priority: medium
ordinal: 77000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The Claude desktop app nests a linked session (one started from another with start_session: side sessions, proposals, forks) under its parent in its left sidebar. Switchyard shows them as unrelated tiles. The link is in the child's desktop record (`claude-code-sessions/<acct>/<org>/local_<id>.json`): a `spawnedFrom` object whose `sessionId` is the parent's `local_<uuid>`, plus `taskId`, `title` and sometimes `name`, `sideSession`, `sharedFolder`, `userFork`, `btw`. Seen 2026-10-30 on the Mac: 136 of 455 records have it. The Claude reader (`crates/core/src/providers/claude_code/desktop.rs`, `Meta`) never reads it, and nothing else in the code or spec models a parent session.

Not subagents. A subagent (the Agent tool) is not a session: it has no desktop record, runs inside its parent's turn, shows in the app's Background tasks pane rather than the sidebar, and its entries are sidechain or subagent transcripts that Switchyard already folds into the parent (they count toward its busy state, never their own tile). This task changes nothing about them. opencode's `parentSessionId` is its subagent link, so it is the subagent case too, not this one.

Keep the field generic (a parent session id any provider can fill for its own linked sessions), since SY-44 turns Claude-only fields into generic, capability-gated ones.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 The Claude reader reads spawnedFrom.sessionId from desktop records into a generic parent-session field on Session (snapshot JSON and generated TS updated), covered by a fixture test with and without spawnedFrom
- [ ] #2 The panel shows a child tile as belonging to its parent when both are shown (grouped under it or marked with the parent's title), in every skin
- [ ] #3 The dashboard's session drawer and live card name the parent and link to it; the parent lists its children
- [ ] #4 A child whose parent is archived, missing or not shown still displays normally, with no error
- [ ] #5 Spec §12 records the chosen display and the field, and an Arthur check for it is appended to SY-12
- [ ] #6 The parent tile keeps its own status and adds a child count of its busy or waiting children (such as "1 running") in every skin; statuses are not combined, so an idle parent with a busy child still shows idle
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Core: Meta reads spawnedFrom.sessionId; the Claude provider resolves it to the parent record's cliSessionId (any instance) as Session.parent_id, gated by a new capability 'linked' in registry::finish. Divergence fixture linked-session (with and without spawnedFrom, other instance, missing parent, self, bad shapes). Snapshot v2 schema, goldens, TS bindings.
2. API: SessionLink {id, provider, title, status, archived}; LiveRow.parent, SessionDetail.parent and .children from the snapshot (null or empty when the snapshot lacks them).
3. Panel (every skin): a child whose parent has a tile is grouped right after it and marked (link chip, tooltip names the parent); the parent tile keeps its own status and shows a count of busy and waiting children ('1 running', '1 waiting') through a shared element every skin places in its tag row.
4. Dashboard: drawer shows 'Started from' (link to the parent's drawer, or a note when the snapshot lacks it) and lists children with status; live card names the parent and links to it, and shows the child count.
5. Spec §12 entry, plugin-design capability row, SY-12 Arthur check.
6. Gates, fresh-context review rounds, rebase, push main, CI.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-30: after SY-43 (which verifies the current reader against linked sessions) and SY-44.2 (P1 makes Session's fields generic, so the parent link lands as a generic field in the new model).
<!-- SECTION:NOTES:END -->
