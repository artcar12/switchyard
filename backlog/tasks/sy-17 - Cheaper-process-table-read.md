---
id: SY-17
title: Cheaper process table read
status: To Do
assignee: []
created_date: '2026-10-08 08:32'
labels:
  - performance
  - core
dependencies: []
references:
  - crates/core/src/platform
ordinal: 37000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
With opencode (or agy) installed the engine reads the process table every 2 s instead of 10 s, because their live detection needs it. One read takes about 27.6 ms on the Mac, mostly per-process argument reads, so the idle engine goes from about 1.3% to 2.4% of one core. Reading arguments only for processes whose name could be an agent (claude, node, opencode, agy, the desktop main) would cut most of it.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A process table read on the Mac costs a fraction of today's 27.6 ms, measured the same way
- [ ] #2 Every provider's fixtures and live tests still pass on both OSes
- [ ] #3 Idle engine CPU with opencode installed is measured and recorded
<!-- AC:END -->
