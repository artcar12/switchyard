---
id: SY-33
title: 'Panel skin: Reactor Control Room'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-12 15:07'
updated_date: '2026-10-12 19:36'
labels:
  - panel
  - skin
dependencies: []
references:
  - >-
    https://github.com/artcar12/session-tiles/blob/main/Sources/SessionTiles/Skins/ReactorSkin.swift
ordinal: 57000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur wants the rest of the session-tiles skins in Switchyard, one at a time. Switchyard ships DJ Deck and Starship (SY-14.2); this ports session-tiles' Reactor Control Room skin. Source: ~/Projects/session-tiles/Sources/SessionTiles/Skins/ReactorSkin.swift, with its looping animations in LayerEffects.swift (Core Animation there; CSS here, as S1 did for the first two). The spec listed more skins as a v2 candidate; Arthur pulled them forward on 2026-10-12.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Reactor Control Room appears in the panel's skin menu and renders the live tiles, header and control strip, matching the session-tiles look
- [x] #2 Every status (waiting, busy, idle, error, dormant, offline) is distinguishable
- [x] #3 Turning animations off stops every animation in this skin; on Linux they default to off (SY-9)
- [ ] #4 Idle CPU with 5 live tiles on the Mac is measured over 60 s and recorded, next to DJ Deck's figure
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Worktree wave3/reactor off main 9c9eea0 (after SY-30's per-skin split).
2. Port session-tiles' ReactorSkin.swift (and its LayerEffects.swift loops) to ui/src/panel/skins/reactor.tsx (SkinDef) + reactor.css, scoped to the skin's own shell/tile classes; one SKIN_BY_ID line; Rust Skin::reactor variant; regenerate Skin.ts.
3. Loops as CSS animations like DJ Deck (SY-10 undecided; default, change if wrong), all stopped under .still; follow the skin contract at the top of panel.css (tile/text scale, fonts, tabular-nums, no overflow); appearance.test.ts covers it via SKINS.
4. Gates, fresh-context review, merge; AC4 idle CPU measured after wave 3 with all five new skins back to back.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Merged 2ecf553 (commits 9c401ab,5eb7ea5,b026b13), then skins put in ticket order (fafd525). Fresh-context review against the Swift source; its findings fixed before merge (see the commits). Gates on main: ui 171, workspace 402. AC1 look is checked from the source values, not by eye; by-eye checks in SY-12. AC4 (idle CPU) is measured for all five new skins back to back.
<!-- SECTION:NOTES:END -->
