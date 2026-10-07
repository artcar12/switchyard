---
id: SY-5
title: 'R1: opencode and agy session storage formats'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-07 21:37'
labels:
  - phase-0
  - research
dependencies: []
ordinal: 5000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Research (spec §6 R1). For opencode (~/.local/share/opencode) and agy (~/.gemini): where sessions, transcripts and any live state live; how to tell running from idle from waiting; the resume command and its cwd. Output is a written format spec plus 2–3 scrubbed fixtures per tool under spikes/r1-formats/. If there is no live state file, document how status would come from the process table plus transcript activity. This is what tells us how thin the SessionProvider trait can be for the TUI providers.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 spikes/r1-formats/opencode.md and agy.md each describe file locations, record shapes, and how status is derived, with version numbers of the CLIs inspected
- [x] #2 2–3 scrubbed fixtures per tool (no real prompts, paths or names) checked in under spikes/r1-formats/
- [x] #3 Resume command and cwd documented for each tool and tested once by hand
- [x] #4 REPORT.md states which SessionProvider methods are meaningful for each tool and which are not
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Inspect ~/.local/share/opencode and ~/.gemini on the Mac with the installed CLIs (opencode 1.18.32, agy 1.3.1).
2. Throwaway sessions to observe running/idle/waiting transitions.
3. Format spec per tool, 2-3 scrubbed fixtures each, resume command tested once.
4. SessionProvider method mapping in REPORT.md R1.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Round 3 after two fresh-context reviews: user shell = busy, parallel tool parts, runtime evidence redone without permission waits, deletion = session row absent, agy private-copy recipe, 2 s stale tolerance. tools/check_status.py 42/42 on 16 fixtures. Leak grep clean. Open for Arthur: opencode non-bash waiting (a storage+log recommended / b --port / c busy only); it affects phase 5, not this ticket's ACs.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
opencode.md and agy.md document storage, record shapes, status rules and resume (opencode 1.18.32, agy 1.3.1); 12+4 scrubbed fixtures with expected results, verified by tools/check_status.py (42/42); resume tested by hand under a pty for both, including after kill -9; REPORT.md R1 maps every SessionProvider method per tool.
<!-- SECTION:FINAL_SUMMARY:END -->
