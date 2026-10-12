---
id: SY-36
title: >-
  Flaky spawn test: a_timeout_kills_the_whole_group misses its pidfile on the
  Mac
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 16:46'
updated_date: '2026-10-12 18:06'
labels:
  - test
  - bug
dependencies: []
priority: medium
ordinal: 60000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
On Arthur's Mac `open::spawn::tests::a_timeout_kills_the_whole_group` (crates/core/src/open/spawn.rs) failed 7 of 10 times run alone (`cargo test -p switchyard-core --locked -q --lib a_timeout_kills_the_whole_group`, main at c26962a, 2026-10-12): it panics reading the pidfile (NotFound) that its `/bin/sh -c "sleep 30 & echo $! > <pidfile>; wait"` should have written before the 300 ms timeout. A 3 s wait still failed 2 of 10; the self-hosted macOS CI runner passes it. A flaky gate hides real regressions in the group-kill code that summary runs rely on. The related `a_kill_group_run_leaves_nothing_running_after_an_exit_or_a_timeout` uses the same pidfile-before-timeout pattern, and other tests in the module (`the_reader_stops_and_closes_the_pipe_after_the_program_exits`, `output_is_capped_and_a_grandchild_holding_the_pipe_doesnt_block`) were also seen failing under heavy load.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 The cause of the missing pidfile is found and recorded with measurements
- [x] #2 a_timeout_kills_the_whole_group passes 30 consecutive runs alone on the Mac
- [x] #3 a_kill_group_run_leaves_nothing_running_after_an_exit_or_a_timeout is checked for the same flaw and fixed if it has it; 30 consecutive passes
- [x] #4 The fixed tests still fail if a timeout or a kill-group run leaves the grandchild running
- [x] #5 Full switchyard-core test suite and clippy pass
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Measure process start-up latency on the Mac (background monitor) and correlate it with test failures, to rule the listed hypotheses in or out.
2. Make the kill-group tests independent of start-up time: a timeout run is retried with longer waits until the script has written its pidfile before the kill; exit runs get a long wait (they return at the exit).
3. Replace the wall-clock asserts in the two drain tests with a marker the grandchild writes when its sleep ends.
4. Mutation-check that each fixed test still fails when the behaviour it guards breaks.
5. 30 consecutive passes each, interleaved with the old binary under the same conditions; full core suite and clippy.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Cause (measured 2026-10-12): starting a program on this Mac intermittently stalls 3-5 s with near-zero CPU, in episodes of ~30 s (seen 12:46:39-56 and 12:55:27-54). Monitor of 208 samples: `/bin/sh -c :` stalled 3.3/4.9/3.3 s while `/bin/bash -c :`, `/bin/sleep 0`, `/usr/bin/true` stayed <= 0.28 s; a second monitor (853 samples) also caught `/private/var/select/sh` (3.9 s, 3.1 s) and `zsh -f` (4.05 s), so it is exec stalls hitting shells most, not the /bin/sh shim alone. A test failure at 12:46:59 fell in a stall episode. Not CPU load: 32 x `yes`, 32 exec loops and a from-scratch workspace build (load 147) gave max 0.36 s and 10/10 passes. Most likely Jamf Protect endpoint-security exec authorization (its extension was at 175% CPU); not proven. Ruled out: stdin/stdout redirection, `$!`/wait, TMPDIR/sandbox, dir removal (probe with identical stdio and process group wrote the pidfile in 18-121 ms when no stall).
Fix (tests only, no production change): kill-group timeout runs retry with waits 0.3/2/10/20 s until the script wrote its pidfile before the kill (a run killed earlier started nothing outside its own group); exit runs wait 60 s (they return at the exit); `gone()` waits 60 s, guarded sleeps are 300 s so a survivor is still caught, and a survivor is killed with its group so a failing run leaves nothing; the two drain tests assert a grandchild marker (written with a shell builtin) instead of wall-clock time. Production note: the login-shell lookup uses $SHELL with a 5 s wait (find.rs LOGIN_SHELL_WAIT), which such a stall could exceed.
Evidence: interleaved old (origin/main e2ca809) vs new binaries, 30 runs each: old 27/30 killpg, 25/30 kill-group, 29/30 reader, 30/30 cap; new 30/30 on all four. Final revision, exact command `cargo test -p switchyard-core --locked -q --lib <test>`, 30 consecutive each: 30/30 x 4 (load up to 65). Mutations caught: no killpg on timeout (both kill-group tests fail), no group end after exit (kill-group test fails), DRAIN_GRACE 10 s (both drain tests fail); no `sleep 300` left after them. Workspace tests 373 passed 0 failed; clippy -D warnings and fmt clean. Two fresh-context reviews; all findings fixed.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Root cause: intermittent 3-5 s exec stalls on the Mac (shells worst, likely Jamf Protect exec authorization), longer than the tests' fixed waits. Tests in open::spawn no longer depend on start-up time: retrying timeout waits until the pidfile is written, long exit waits, marker-based drain asserts, 300 s guarded sleeps with group cleanup on failure. Verified: 30/30 consecutive passes for each of the four affected tests (old binary 111/120 interleaved), mutation checks, workspace suite and clippy.
<!-- SECTION:FINAL_SUMMARY:END -->
