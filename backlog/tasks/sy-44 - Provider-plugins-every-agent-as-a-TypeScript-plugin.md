---
id: SY-44
title: 'Provider plugins: every agent as a TypeScript plugin'
status: To Do
assignee: []
created_date: '2026-10-26 16:40'
updated_date: '2026-10-26 18:23'
labels:
  - plugins
dependencies: []
documentation:
  - docs/plugin-design.md
priority: medium
ordinal: 68000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
For a public open-source release, people need to turn agents on and off and add their own without recompiling. Today Claude Code, opencode and agy are compiled-in Rust providers and dozens of sites name them directly (docs/plugin-design.md §2). Arthur decided (2026-10-26, spec §12) that every provider, Claude included, becomes a TS plugin working the same way, with Claude-desktop behaviour as optional capabilities. The design is a proposal in docs/plugin-design.md; nothing gets built until Arthur approves it. One subtask per phase (P0 to P7), in order.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Arthur has approved docs/plugin-design.md (or a revision of it) and spec §2/§3 are updated to match
- [ ] #2 Every phase subtask is Done
<!-- AC:END -->
