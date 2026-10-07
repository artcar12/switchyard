---
id: SY-5
title: 'R1: opencode and agy session storage formats'
status: To Do
assignee: []
created_date: '2026-10-07 18:58'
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
- [ ] #1 spikes/r1-formats/opencode.md and agy.md each describe file locations, record shapes, and how status is derived, with version numbers of the CLIs inspected
- [ ] #2 2–3 scrubbed fixtures per tool (no real prompts, paths or names) checked in under spikes/r1-formats/
- [ ] #3 Resume command and cwd documented for each tool and tested once by hand
- [ ] #4 REPORT.md states which SessionProvider methods are meaningful for each tool and which are not
<!-- AC:END -->
