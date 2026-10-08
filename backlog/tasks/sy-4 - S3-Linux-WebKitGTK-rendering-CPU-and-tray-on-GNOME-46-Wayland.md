---
id: SY-4
title: 'S3: Linux WebKitGTK rendering, CPU and tray on GNOME 46 Wayland'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-08 02:26'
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
- [x] #1 Both skins and a dashboard page render in a Tauri window on the Latitude with no visual breakage, screenshots in spikes/
- [x] #2 Idle CPU with skins animating measured over 60 s and recorded in REPORT.md
- [x] #3 Tray icon appears on GNOME 46 Wayland, or REPORT.md records which extension/package was needed
- [x] #4 REPORT.md records which window behaviours (always on top, position) work on Wayland and which do not
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Mac-side prep only until the Latitude is available: spike code and scripts ready to run there.

Kit reviewed and fixed (8519da5): page probe + drop-in contract, renderer carried into CPU runs, cropped tray shot, Wayland/XWayland window test. Real S1 skins page dropped in (ui/skins.html; placeholder kept as skins-placeholder.html). Waiting on the Latitude run (LATITUDE.md).

Latitude run 2026-10-07 (Arthur watching, agent driving). Default renderer, no fallback. CPU (60 s, app+WebKit): deck 17.11%, starship 22.27%, static 0.23%, dashboard 0.57%, both 20.96% of one core; all probes OK. Tray: shows with Ubuntu's default AppIndicator extension; label 2 -> 3 seen by Arthur. Wayland: move no, resize yes, on-top no, centre no; XWayland: all yes. Added at Arthur's request: session-tiles control strip + native GTK skin menu + ANIM switch (spec §2/§5, SY-8). Menu trap: muda's nested GTK loop never returns when popped from inside WebKit's title signal; fine from a worker thread. Menu offset ~26/60 px (relative to the decorated toplevel). Review by fresh agent: 6 findings, 5 fixed (blank dead end, seq reuse after reload, both-skin check, starship corner brackets on the strip, crop bounds), offset recorded as a finding. Evidence in spikes/s3-linux/handback/.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Ran S3 on the Latitude: both skins and the dashboard render on WebKitGTK 2.52.6 with the default renderer; animated skins cost 17-22% of one core (still 0.23%); the tray works with Ubuntu's default AppIndicator extension; native Wayland ignores move/on-top/centre (resize works), XWayland honours all. Verified with screenshots and logs in spikes/s3-linux/handback/ and Arthur's observations; written up in spikes/REPORT.md S3.
<!-- SECTION:FINAL_SUMMARY:END -->
