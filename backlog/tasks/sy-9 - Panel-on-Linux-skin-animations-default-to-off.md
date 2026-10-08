---
id: SY-9
title: 'Panel on Linux: skin animations default to off'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 03:41'
updated_date: '2026-10-08 07:51'
labels:
  - phase-3
  - panel
  - linux
dependencies:
  - SY-8
references:
  - spikes/REPORT.md
  - docs/switchyard-spec.md
priority: medium
ordinal: 9000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
S3 measured the S1 CSS skin port on the Latitude (i7-7820HQ, Intel HD 630, GNOME 46 Wayland, WebKitGTK 2.52.6, 60 Hz): animated skins cost 17.1% (DJ Deck) to 22.3% (Starship) of one core, while the same page with animations stopped costs 0.23%. No WebKit renderer setting lowers it (both fallbacks cost ~56.6%). Arthur decided (2026-10-08): on Linux the animation switch from SY-8 starts off; the skins themselves stay as they are, and the Mac default is unchanged. Making animations cheaper is tracked separately (lighter-effects ticket). Evidence: spikes/REPORT.md S3, spikes/s3-linux/handback/results/.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 On Linux, a first launch (no saved setting) shows the panel with every skin animation stopped (the still mode S3 measured)
- [x] #2 On macOS the default stays animations on
- [ ] #3 Turning the animation switch on or off on Linux persists across restarts
- [ ] #4 Idle CPU on the Latitude with the default setting, 5 tiles, over 60 s, is recorded and is within ~0.5% of one core of S3's still-mode figure (0.23%)
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
Worktree subagent (panel UI): tiles from the snapshot, both skins from the S1 port, control strip and skin menu, animation switch (Linux default off), panel-state unit tests in CI
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Lighter-effects work is SY-10.

Merged 1db18b7/d0263ab (9180319): panel logic in ui/src/panel/model.ts with 34 vitest tests (npm test, CI step 'UI tests' on both OSes); skins in skins.tsx from the S1 CSS; HTML skin menu (S3: native GTK popup from a WebKit handler hangs and is offset on Wayland); filters persist in localStorage; no polling (one timeout to the next minute flip or standby cutoff, none while hidden). Checked in a browser against the mock. Persistence of settings/pins and archive wait for SY-14.5/14.6.

AC1/AC3 on the Latitude are Arthur's checks in SY-12; the default comes from Settings::default (animations = !linux) and persists through the store like any setting.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Animations default off on Linux, on on macOS, stored like any other setting. Latitude check in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
