---
id: SY-2
title: 'S1: Mac overlay panel in Tauri (NSPanel + CSS skin CPU)'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-08 04:13'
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
- [x] #2 Idle CPU with both skins animating and 5 tiles measured over 60 s (Activity Monitor or top) and recorded in spikes/REPORT.md; target ≤ 3%
- [x] #3 REPORT.md states which approach worked (tauri-nspanel or objc2) and what did not, with crate versions
- [x] #4 If the target is missed, REPORT.md names which animation effects to simplify, or recommends rethinking the Mac panel
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Port DJ Deck and Starship from session-tiles Swift/Core Animation to CSS (claude-dash web/ has no skin CSS) with 5 fake tiles.
2. Tauri 2 app with tauri-nspanel: non-activating panel, floating level, all Spaces; objc2 fallback if short.
3. Verify panel properties programmatically; Space switch + click-away left as a short Arthur check.
4. Idle CPU over 60 s summed over app + WebKit helper processes, per skin; session-tiles baseline on the same Mac.
5. Results to spikes/REPORT.md S1.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Two independent reviews; verified findings fixed (worktree commit 50faed6, integrated): tools now built by run.sh build, full-window validity gate with 3 probes, 3 reps per row, open -n attribution, Tauri launch-activation fix, verdict.py with real Space/occlusion/layer checks. First-pass CPU (single samples, older build): both skins 7.99%, Starship 6.52%, DJ Deck 0.08%: target missed; cause unproven. AC1 and AC2/AC4 wait on Arthur: run.sh check, measure-all.sh with the screen unlocked.

Quick check 2026-10-08 (current build, one 60 s sample each, VALID): both skins + 5 tiles 0.08% (app+WebKit helpers); Session Tiles 0.65%; WindowServer 47.5% vs 45.7% on a loaded machine (~+1.7 pt, noisy). AC2 met; AC4 not applicable since the target is met. Full measure-all.sh not run (Arthur chose the quick check). AC1 still waits on run.sh check.

run.sh check 2026-10-08 (Arthur): tile click left Terminal frontmost; panel stayed above Finder (probe: layer 3, 0 occluders). Title-text click at t=53.2 s activated the app (frontmost S1Overlay ~1.9 s): carried to phase 3 via spec §12. Spaces/full screen waived by Arthur (doesn't use Spaces).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
tauri-nspanel 2.1.0 gives a non-activating, always-on-top panel matching Session Tiles' FloatingPanel (level 3, mask 0x8089); Tauri needs activate_ignoring_other_apps(false) and the Accessory policy before run(). CPU with both skins and 5 tiles: 0.08% (Session Tiles 0.65%; render work in WindowServer, ~+1.7 pt, noisy). AC1 left unchecked: tile clicks don't activate, but a click in the native title-bar strip does; the fix is phase 3 work (spec §12). Spaces waived. Evidence: spikes/REPORT.md S1.
<!-- SECTION:FINAL_SUMMARY:END -->
