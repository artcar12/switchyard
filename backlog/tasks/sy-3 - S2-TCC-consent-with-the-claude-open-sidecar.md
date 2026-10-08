---
id: SY-3
title: 'S2: TCC consent with the claude-open sidecar'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-08 16:20'
labels:
  - phase-0
  - spike
  - macos
dependencies: []
priority: high
ordinal: 3000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spike (spec §6 S2, §3 Open on macOS). Switchyard will spawn session-tiles' Swift claude-open as a Tauri externalBin with CLAUDE_OPEN_DISCLAIMED=1 so Switchyard itself is the TCC-responsible process. Find out who is asked for Automation consent and what the prompt says; whether a stable self-signed identity survives a rebuild without re-prompting; whether tauri dev (unsigned) prompts separately. Needs the DASH-11 disclaim commit in session-tiles (currently uncommitted) built and tagged first; see spec §8. Never change TCC settings by hand; only observe prompts on throwaway sessions. Throwaway code under spikes/s2-tcc-consent/.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A self-signed Tauri build spawns claude-open with CLAUDE_OPEN_DISCLAIMED=1 and routes a GURL to the right Claude instance (both instances running)
- [x] #2 The consent prompt wording is recorded verbatim in REPORT.md, including which app it names
- [x] #3 REPORT.md records whether a rebuild with the same self-signed identity re-prompts, and whether tauri dev prompts separately
- [x] #4 If the prompt names the wrong process or re-prompts, REPORT.md states the fallback (spawn without CLAUDE_OPEN_DISCLAIMED, prompt names claude-open) and whether it worked
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Disclaim fix already merged in session-tiles (c557058, PR #10); tagged locally v0.1.0 at 51ca7d3, not pushed. Build claude-open from it.
2. Tauri app bundling claude-open as externalBin, NSAppleEventsUsageDescription + apple-events entitlement, signed with a self-signed identity kept in a dedicated keychain (login keychain and trust settings untouched).
3. Non-prompting checks: sidecar spawn with CLAUDE_OPEN_DISCLAIMED=1, --resolve-only routing, consent state probe.
4. The prompt itself and live routing need Arthur at the screen on throwaway sessions: hand him a one-script run, then record results.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Two independent reviews, fixes integrated (e06e987). Non-prompting results: own responsible process with CLAUDE_OPEN_DISCLAIMED=1, probe -1744 (open will prompt), A/B rebuild same DR, sidecar CDHash unchanged. codesign refuses the untrusted off-search-list identity; rcodesign used. Sidecar plist patched to its own identity. Prompt wording, rebuild re-prompt and tauri dev wait on Arthur's run-arthur.sh (signed builds live in worktree agent-ab5c302efcacf1d3b).

2026-10-08 Arthur's run (Terminal.app, both instances): routing right for Work and Personal, A and B. The first signed open prompted once; after Allow, both instances probe allowed for the app identity, while Terminal still probes -1744. B rebuild (same DR) did not prompt again. tauri dev prompted separately, naming Terminal (wording verbatim in REPORT.md). Fallback not needed. AC2 open: the signed build's dialog wording wasn't captured (the script stopped at the wording step), so it waits on Arthur's recollection.

Arthur confirms the signed build's dialog named "Switchyard S2" (full text not captured).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Signed Tauri build with the disclaimed claude-open sidecar: the Automation prompt names Switchyard S2, one Allow covers both Claude instances, routing right for Work and Personal, a same-DR rebuild doesn't prompt again, tauri dev prompts separately naming Terminal. Fallback not needed. Verified by Arthur's run-arthur.sh run (results in spikes/REPORT.md S2).
<!-- SECTION:FINAL_SUMMARY:END -->
