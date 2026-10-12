---
id: SY-38
title: search_is_fast_on_1000_sessions fails under machine load
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 19:10'
updated_date: '2026-10-12 19:17'
labels:
  - test
  - flaky
dependencies: []
ordinal: 62000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The test asserts wall-clock time (best of 3 under 100 ms in debug) for each query on 1000 sessions. With parallel builds on the Mac (load average 90-226, 2026-10-12) it failed in three separate runs, and passed alone in 1.4 s every time. Descheduling counts against a wall-clock bound; the spec's target is the work a query does.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 The bound is checked against the thread's CPU time (CLOCK_THREAD_CPUTIME_ID on unix), so a busy machine can't fail it, while a slow query still does
- [x] #2 The doc comment's debug bound matches the code
- [x] #3 Workspace tests pass while the machine is under heavy load
<!-- AC:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
search_is_fast_on_1000_sessions now times each query by CLOCK_THREAD_CPUTIME_ID (unix; wall time elsewhere), and its doc gives the code's 100 ms debug bound. Verified: passes at load average 418 (worst query 47 ms CPU), and full workspace tests pass (375) under that load.
<!-- SECTION:FINAL_SUMMARY:END -->
