---
id: SY-2
title: 'S1: Mac overlay panel in Tauri (NSPanel + CSS skin CPU)'
status: To Do
assignee: []
created_date: '2026-10-07 18:58'
labels:
  - phase-0
  - spike
  - macos
dependencies: []
priority: high
ordinal: 2000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spike (spec §6 S1). Can a Tauri 2 window behave like today's session-tiles panel on macOS: non-activating NSPanel, always on top, visible on all Spaces, never steals focus? Try tauri-nspanel first, custom AppKit via objc2 if it falls short. Then render the DJ Deck and Starship CSS animations from claude-dash web/ inside WKWebView with ~5 fake tiles and measure idle CPU. This is the load-bearing spike: the panel is the main tool, and today it idles at 1–3% CPU. If the panel behaviour itself fails, only the Mac panel plan is rethought; if just the CPU is high, the skins get simplified. Throwaway code under spikes/s1-mac-overlay/.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A Tauri window that does not activate the app when clicked, stays above other windows, and appears on every Space (verified by switching Spaces and clicking into another app while it stays up)
- [ ] #2 Idle CPU with both skins animating and 5 tiles measured over 60 s (Activity Monitor or top) and recorded in spikes/REPORT.md; target ≤ 3%
- [ ] #3 REPORT.md states which approach worked (tauri-nspanel or objc2) and what did not, with crate versions
- [ ] #4 If the target is missed, REPORT.md names which animation effects to simplify, or recommends rethinking the Mac panel
<!-- AC:END -->
