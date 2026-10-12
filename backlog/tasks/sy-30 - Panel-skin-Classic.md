---
id: SY-30
title: 'Panel skin: Classic'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 15:07'
updated_date: '2026-10-12 19:53'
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
- [x] #4 Idle CPU with 5 live tiles on the Mac is measured over 60 s and recorded, next to DJ Deck's figure
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Merged 9c9eea0 (40960d0 split into ui/src/panel/skins/<id>.tsx/.css behind SKIN_BY_ID, keyed by Skin so a variant without an entry fails to compile; 9d92d57 Classic; f166df3 review fixes). Review (fresh context): no blocking findings. Fixed: registry exhaustiveness, Classic light-mode menu separators. Accepted, default (change if wrong): tiles stretch (minmax(160px,1fr)) like DJ Deck and Starship rather than session-tiles' 260 px cap; header reads 'Sessions' not 'Claude sessions' (multi-provider); project names cut at the end, not the middle (CSS has no middle ellipsis); a dark frame before first paint in light mode. AC4 (idle CPU) waits for wave 3 so all five skins are measured back to back with no builds running.

Idle CPU 2026-10-12, release bundle at 225251e built with the dev identifier (own data dir), scripts/measure-skin-cpu.py: open -g -n, 20 s settle, 60 s window, app plus WebKit helpers by responsible pid, 8-9 live tiles, animations on. Total (app / WebKit): DJ Deck 6.60% (6.20 / 0.40), Classic 7.91% (6.89 / 1.02), Cyberpunk 2.09% (1.93 / 0.16), Medieval Hall 1.91% (1.91 / 0), Reactor 1.88% (1.88 / 0), Retro Arcade 2.11% (2.11 / 0). The WebKit (skin) share is at most 1% of a core in every skin; the app process dominates, and was higher in the first two runs because the fresh dev store was still indexing sessions (load average 9.6 then 7.4, falling to 2.3 by the last). Caveat as SY-14: a background launch may leave the panel occluded, which lets WebKit throttle animations (the zero helper figures suggest it); the visible case is in SY-12.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Ported session-tiles' Classic skin to the panel (one SkinDef .tsx plus scoped .css, a SKIN_BY_ID entry, a Rust Skin variant), following the skin contract (tile and text scale, fonts, tabular numerals, no overflow at 280 px) with every loop stopped by the animation switch. Verified: fresh-context review against the Swift source with its findings fixed, ui tests (171) and workspace tests (402) on main, idle CPU recorded next to DJ Deck's; by-eye checks in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
