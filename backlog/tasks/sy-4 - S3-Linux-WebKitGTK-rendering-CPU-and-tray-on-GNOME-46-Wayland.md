---
id: SY-4
title: 'S3: Linux WebKitGTK rendering, CPU and tray on GNOME 46 Wayland'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-07 21:37'
labels:
  - phase-0
  - spike
  - linux
dependencies: []
ordinal: 4000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spike (spec §6 S3). On the Latitude (Ubuntu 24.04, GNOME 46, Wayland): does WebKitGTK 4.1 render both skins and the dashboard correctly; what is idle CPU with the skins animating; does a tray icon show via AppIndicator (tauri tray + libayatana-appindicator). Also note what always-on-top does on Wayland (spec §10 says it won't work; confirm). Throwaway code under spikes/s3-linux/. Deferred until the Latitude is available.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Both skins and a dashboard page render in a Tauri window on the Latitude with no visual breakage, screenshots in spikes/
- [ ] #2 Idle CPU with skins animating measured over 60 s and recorded in REPORT.md
- [ ] #3 Tray icon appears on GNOME 46 Wayland, or REPORT.md records which extension/package was needed
- [ ] #4 REPORT.md records which window behaviours (always on top, position) work on Wayland and which do not
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Mac-side prep only until the Latitude is available: spike code and scripts ready to run there.

Kit reviewed and fixed (8519da5): page probe + drop-in contract, renderer carried into CPU runs, cropped tray shot, Wayland/XWayland window test. Real S1 skins page dropped in (ui/skins.html; placeholder kept as skins-placeholder.html). Waiting on the Latitude run (LATITUDE.md).
<!-- SECTION:NOTES:END -->
