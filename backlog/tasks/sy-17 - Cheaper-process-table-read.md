---
id: SY-17
title: Cheaper process table read
status: Done
assignee: []
created_date: '2026-10-08 08:32'
updated_date: '2026-10-08 09:40'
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
- [x] #1 A process table read on the Mac costs a fraction of today's 27.6 ms, measured the same way
- [x] #2 Every provider's fixtures and live tests still pass on both OSes
- [x] #3 Idle engine CPU with opencode installed is measured and recorded
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Process table read on the Mac: 20.3–23.9 ms before, 0.99–1.03 ms after (release, median of 51, ignored test process_table_read_cost); first read 14–18 ms. Idle engine CPU with opencode installed, 60 s, release harness, 4 live / 425 sessions: 2.8% and 3.2% before, 1.4%, 1.2%, 1.0% after. Oracle diff clean after merge (327/327, 4/4 live). CI green on both OSes (0332360). Known gap: a process outside AGENT_NAMES that renames argv[0] to an agent's name after its first look is missed. Seen once: open::spawn::tests::a_timeout_kills_the_whole_group failed under load, passed on reruns.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
process_table reads argv/exe/cwd only for agent names (plus one cached first look for others): about 1 ms per read instead of about 22 ms, idle CPU with opencode 1.0–1.4% (was 2.8–3.2%). Verified by equivalence tests against a full read, the oracle diff and CI on both OSes.
<!-- SECTION:FINAL_SUMMARY:END -->
