---
id: SY-7
title: 'R3: open the default terminal with a command in a cwd'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-08 02:59'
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
- [x] #1 A documented, hand-tested command opens a terminal in a given cwd running a given command on the Mac
- [x] #2 Same on the Latitude, with the mechanism named (xdg-terminal-exec, x-terminal-emulator, or a specific emulator)
- [x] #3 REPORT.md states whether a configurable terminal command is needed in config.json
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. macOS: .command via open, test Terminal and iTerm handling, marker file proves cwd + command ran.
2. Linux: script testing xdg-terminal-exec, x-terminal-emulator, ptyxis, gnome-terminal, ready for the Latitude.
3. REPORT.md R3 with the config.json verdict.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Mac mechanism tested in Terminal and iTerm (open F.command; self-deleting sh script). Fresh-context review found a // cwd-compare bug and a crash in mac-test.sh, the 10 s start timeout contradicting measured delays, and rm-before-cd; all fixed or reflected in REPORT. Linux pending: Arthur runs spikes/r3-terminal/linux-test.sh on the Latitude.

Mac AC1 met: open <dir>/resume-<id>.command with a self-deleting /bin/sh script; exact cwd and argv (11 hostile args) in Terminal and iTerm (evidence-mac.txt). Review fixes: ROOT normalisation, NO-RUN crash, rm only after cd. Linux AC2/AC3 wait on Arthur's linux-test.sh run on the Latitude.

Linux (Latitude, 2026-10-07): linux-test.sh, 6/6 available cases ok (x-terminal-emulator -e, gnome-terminal --, gio launch; all GNOME Terminal 3.52.0), exact cwd and argv, start <= 1 s; xdg-terminal-exec, ptyxis, kgx absent. gt-sessenv (GNOME session env) lacks nvm claude/opencode on PATH: absolute agent paths required. Raw: spikes/r3-terminal/linux-result.txt.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Self-deleting /bin/sh resume script handed to the terminal as its only argument. Mac: open <script>.command (Terminal, iTerm); Linux: x-terminal-emulator -e <script> (GNOME Terminal). Hand-tested on both with hostile cwd and 11 hostile args: exact cwd and argv. No config.json terminal override needed. Evidence: spikes/r3-terminal/evidence-mac.txt, linux-result.txt; REPORT.md R3.
<!-- SECTION:FINAL_SUMMARY:END -->
