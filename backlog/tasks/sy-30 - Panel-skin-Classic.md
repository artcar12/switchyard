---
id: SY-30
title: 'Panel skin: Classic'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-12 15:07'
updated_date: '2026-10-12 18:18'
labels:
  - panel
  - skin
dependencies: []
references:
  - >-
    https://github.com/artcar12/session-tiles/blob/main/Sources/SessionTiles/Skins/ClassicSkin.swift
ordinal: 54000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur wants the rest of the session-tiles skins in Switchyard, one at a time. Switchyard ships DJ Deck and Starship (SY-14.2); this ports session-tiles' Classic skin. Source: ~/Projects/session-tiles/Sources/SessionTiles/Skins/ClassicSkin.swift, with its looping animations in LayerEffects.swift (Core Animation there; CSS here, as S1 did for the first two). The spec listed more skins as a v2 candidate; Arthur pulled them forward on 2026-10-12.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Classic appears in the panel's skin menu and renders the live tiles, header and control strip, matching the session-tiles look
- [x] #2 Every status (waiting, busy, idle, error, dormant, offline) is distinguishable
- [x] #3 Turning animations off stops every animation in this skin; on Linux they default to off (SY-9)
- [ ] #4 Idle CPU with 5 live tiles on the Mac is measured over 60 s and recorded, next to DJ Deck's figure
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Merged 9c9eea0 (40960d0 split into ui/src/panel/skins/<id>.tsx/.css behind SKIN_BY_ID, keyed by Skin so a variant without an entry fails to compile; 9d92d57 Classic; f166df3 review fixes). Review (fresh context): no blocking findings. Fixed: registry exhaustiveness, Classic light-mode menu separators. Accepted, default (change if wrong): tiles stretch (minmax(160px,1fr)) like DJ Deck and Starship rather than session-tiles' 260 px cap; header reads 'Sessions' not 'Claude sessions' (multi-provider); project names cut at the end, not the middle (CSS has no middle ellipsis); a dark frame before first paint in light mode. AC4 (idle CPU) waits for wave 3 so all five skins are measured back to back with no builds running.
<!-- SECTION:NOTES:END -->
