---
id: SY-30
title: 'Panel skin: Classic'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-12 15:07'
updated_date: '2026-10-12 17:16'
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
- [ ] #1 Classic appears in the panel's skin menu and renders the live tiles, header and control strip, matching the session-tiles look
- [ ] #2 Every status (waiting, busy, idle, error, dormant, offline) is distinguishable
- [ ] #3 Turning animations off stops every animation in this skin; on Linux they default to off (SY-9)
- [ ] #4 Idle CPU with 5 live tiles on the Mac is measured over 60 s and recorded, next to DJ Deck's figure
<!-- AC:END -->
