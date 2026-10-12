---
id: SY-37
title: 'Summaries test can hang: waits on the fake CLI with no deadline'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 18:28'
updated_date: '2026-10-12 19:17'
labels:
  - test
  - flaky
dependencies: []
ordinal: 61000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
crates/core/tests/summaries.rs:376 (each_providers_run_sends_the_fixture_prompt_and_stores_the_fixture_reply) hung for 41 minutes once on this Mac (2026-10-12) during a gate run. SY-36 measured the likely cause: starting a program here intermittently stalls 3-5 s at near-zero CPU, in ~30 s episodes (suspected Jamf Protect exec authorization, unproven). A wait in this test on the fake agent CLI has no deadline, so a stalled or lost start blocks the test run indefinitely instead of failing with a message.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Every wait in crates/core/tests/summaries.rs on the fake CLI or a run's result has a deadline (60 s, as SY-36 did for the spawn tests) and fails with a message naming what it was waiting for
- [x] #2 The suite passes 10 runs in a row on this Mac under parallel load (cargo test --workspace)
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Worktree fix/sy37-summaries-deadline: give every blocking wait in crates/core/tests/summaries.rs a 60 s deadline with a message naming what it waited for (SY-36's pattern in open/spawn.rs tests); loop the suite 10x under load; gates; review; merge.
<!-- SECTION:PLAN:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Every wait in crates/core/tests/summaries.rs is bounded: the fake's stdin and pid-file waits go through App::wait_for_file (60 s, names the file and the run's summary state), App::wait gives the run's end 60 s, run limits are 50 s so a hung program is stopped by its own limit first, and the fake's gate gives up after at least 60 s. Cause of the 41-minute hang: an unbounded loop waiting for the fake's stdin after the run had already ended. Verified: 10/10 runs of the summaries suite in its own target, 5/5 alongside the workspace tests, a deliberately broken fake failing after 60 s with the message; merged and full tests pass on main.
<!-- SECTION:FINAL_SUMMARY:END -->
