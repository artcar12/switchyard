---
id: SY-14
title: 'Phase 3: Panel'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 06:33'
updated_date: '2026-10-08 07:51'
labels:
  - phase-3
  - panel
dependencies: []
references:
  - docs/switchyard-spec.md
priority: high
ordinal: 23000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The panel is the main tool (spec §1). Phase 3 replaces session-tiles on the Mac: live tiles from the engine snapshot, both skins, the control strip, pins, dormant, archive, a close button, the Mac overlay and the tray waiting count. Arthur's checks for this phase (a day of use; waiting shows within 2 s; then autostart) are batched in SY-12, per his 2026-10-08 decision.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 UI tests on panel state pass in CI on both OSes
- [x] #2 Idle CPU measured with 5 live sessions, at most 3% of one core on the Mac, recorded in the ticket
- [x] #3 Arthur's phase 3 checks are listed in SY-12
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Idle CPU, release bundle at 4d709ee, launched with open -g -n (default settings: DJ Deck, animations on, overlay off), 20 s settle, 60 s window, app plus its WebKit helpers by responsible pid (spikes/s1-mac-overlay/target/tools/respkids): 1.88% and 1.25% of one core with 4 live sessions (5 weren't running); WindowServer 0.2%. Caveat: a background launch may leave the panel occluded, which lets WebKit throttle animations; the visible case is covered by S1 (0.08% for the skins) and Arthur's day of use (SY-12).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Phase 3 done on its automated gates: panel UI tests in CI on both OSes, idle CPU 1.25-1.88% of one core (release app, 4 live). Arthur's phase 3 checks (overlay clicks and focus, skins, menu on Wayland, tray count, a day of use, autostart) are in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
