---
id: SY-8
title: 'Panel: session-tiles control strip and skin menu'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 01:57'
updated_date: '2026-10-08 07:51'
labels:
  - phase-3
  - panel
dependencies:
  - SY-14.1
references:
  - docs/switchyard-spec.md
ordinal: 8000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur wants the panel to keep session-tiles' look for its controls: a bottom strip with show all, pinned and dormant switches, a status knob, a standby slider and a skin button (palette icon) that opens a drop-down menu of skins, as in today's Mac app. The S1 port has neither (skins cycle by clicking the header title). Spec §2 Panel row and §5 phase 3 now include it. S3 (SY-4) tries a native popup menu for the skin button on GNOME Wayland; use its finding to choose native vs HTML menu.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 The panel shows the bottom control strip in both skins, styled per skin
- [x] #2 The skin button opens a menu listing the skins with the current one checked; choosing one switches skin without reopening the panel
- [ ] #3 The menu opens next to the button and works on macOS and on GNOME Wayland
- [x] #4 Switches, knob and slider drive the pinned, dormant, status and standby filters
- [x] #5 An animation switch in the strip turns every skin animation off and on; off costs about what the still mode measured in S3
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Worktree subagent (panel UI): tiles from the snapshot, both skins from the S1 port, control strip and skin menu, animation switch (Linux default off), panel-state unit tests in CI
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Merged 1db18b7/d0263ab (9180319): panel logic in ui/src/panel/model.ts with 34 vitest tests (npm test, CI step 'UI tests' on both OSes); skins in skins.tsx from the S1 CSS; HTML skin menu (S3: native GTK popup from a WebKit handler hangs and is offset on Wayland); filters persist in localStorage; no polling (one timeout to the next minute flip or standby cutoff, none while hidden). Checked in a browser against the mock. Persistence of settings/pins and archive wait for SY-14.5/14.6.

AC3 (menu on GNOME Wayland) is Arthur's check in SY-12.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Bottom control strip as in session-tiles with an HTML skin menu and an animation switch, driving the panel filters; tested in vitest and in the browser. GNOME Wayland check in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
