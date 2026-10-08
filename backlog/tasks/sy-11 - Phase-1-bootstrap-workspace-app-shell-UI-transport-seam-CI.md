---
id: SY-11
title: 'Phase 1: bootstrap (workspace, app shell, UI, transport seam, CI)'
status: In Progress
assignee: []
created_date: '2026-10-08 03:44'
updated_date: '2026-10-08 04:24'
labels:
  - phase-1
dependencies: []
references:
  - docs/switchyard-spec.md
priority: high
ordinal: 11000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spec §5 phase 1. Arthur gave the go on 2026-10-08 after approving the phase 0 report. Phase 1 builds the empty skeleton everything else lands in: Cargo workspace (crates/core, crates/cli, app), the Tauri 2 app with tray and two windows, ui/ copied from claude-dash web/ (commit 34bc6e5) and stripped of multi-machine parts, the transport seam, and CI on macOS and Linux. No session reading yet (phase 2), no Mac overlay panel yet (phase 3), no sidecar or signing yet (phase 4). Layout and design points: spec §3; build-from-source: spec §7.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 CI is green on macOS and Linux: cargo build, cargo test, cargo clippy -D warnings, npm ci + npm run build
- [ ] #2 The app opens an empty panel window and an empty dashboard window, and a tray icon with a menu (show panel, open dashboard, quit), on macOS and on Ubuntu 24.04
- [ ] #3 Arthur check: launch on the Mac and the Latitude; two windows appear and the tray icon shows
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
UI gap for phase 2: OpenItem carries only project_key; add project name and class so the dashboard's Needs-you strip can show them (UI shows the key, no class chip, for now).
<!-- SECTION:NOTES:END -->
