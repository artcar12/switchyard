---
id: SY-3
title: 'S2: TCC consent with the claude-open sidecar'
status: To Do
assignee: []
created_date: '2026-10-07 18:58'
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
- [ ] #1 A self-signed Tauri build spawns claude-open with CLAUDE_OPEN_DISCLAIMED=1 and routes a GURL to the right Claude instance (both instances running)
- [ ] #2 The consent prompt wording is recorded verbatim in REPORT.md, including which app it names
- [ ] #3 REPORT.md records whether a rebuild with the same self-signed identity re-prompts, and whether tauri dev prompts separately
- [ ] #4 If the prompt names the wrong process or re-prompts, REPORT.md states the fallback (spawn without CLAUDE_OPEN_DISCLAIMED, prompt names claude-open) and whether it worked
<!-- AC:END -->
