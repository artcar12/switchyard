---
id: SY-7
title: 'R3: open the default terminal with a command in a cwd'
status: To Do
assignee: []
created_date: '2026-10-07 18:58'
labels:
  - phase-0
  - research
dependencies: []
ordinal: 7000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Research (spec §6 R3). How to open the system default terminal running a given command in a given cwd, for CLI-session resume: macOS .command handler (and whether Terminal/iTerm/Ghostty honour it), Linux xdg-terminal-exec, x-terminal-emulator, Ptyxis and gnome-terminal on 24.04. Output: a tested command per platform under spikes/r3-terminal/. If no single mechanism works, the fallback is a configurable terminal command in config.json.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A documented, hand-tested command opens a terminal in a given cwd running a given command on the Mac
- [ ] #2 Same on the Latitude, with the mechanism named (xdg-terminal-exec, x-terminal-emulator, or a specific emulator)
- [ ] #3 REPORT.md states whether a configurable terminal command is needed in config.json
<!-- AC:END -->
