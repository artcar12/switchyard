---
id: SY-36
title: >-
  Flaky spawn test: a_timeout_kills_the_whole_group misses its pidfile on the
  Mac
status: To Do
assignee: []
created_date: '2026-10-12 16:46'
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
- [ ] #1 The cause of the missing pidfile is found and recorded with measurements
- [ ] #2 a_timeout_kills_the_whole_group passes 30 consecutive runs alone on the Mac
- [ ] #3 a_kill_group_run_leaves_nothing_running_after_an_exit_or_a_timeout is checked for the same flaw and fixed if it has it; 30 consecutive passes
- [ ] #4 The fixed tests still fail if a timeout or a kill-group run leaves the grandchild running
- [ ] #5 Full switchyard-core test suite and clippy pass
<!-- AC:END -->
