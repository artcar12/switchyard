---
id: SY-27
title: 'Panel: tile size S/M/L'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 15:06'
updated_date: '2026-10-12 17:15'
labels:
  - panel
  - appearance
dependencies: []
ordinal: 51000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur wants to choose how big the panel tiles are, so a long session list fits or a short one is easier to read at a glance. Today tile size is fixed by the skin. session-tiles skins each define their own grid metrics (GridMetrics in Sources/SessionTiles/Skins/Skin.swift); M is today's size.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A tile size setting with S, M and L, where M matches the current tiles
- [x] #2 Changing it resizes the tiles in the open panel without a restart, in every skin
- [x] #3 Tile text stays readable and unclipped at S in every skin
- [x] #4 The choice persists across restarts
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Add tile_size (small/medium/large) to Settings (crates/core/src/model/settings.rs), stored per field over defaults like skin and animations; regenerate ts-rs bindings.
2. Panel reads it via lookOf (ui/src/panel/appearance.ts) and sets --tile-scale (0.8/1/1.25) and data-tile-size on the shell; each skin multiplies its own grid metrics by it (CSS-variable contract at the top of panel.css, enforced by appearance.test.ts).
3. Controls in the strip's skin menu and in Settings > Appearance (where skin and animations already are).
4. Tests; fresh-context review; merge.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Implemented on wave1/panel-appearance 2bd66ce (with SY-28 bfcb477 and SY-29 a9421af). Defaults the spec doesn't cover, default (change if wrong): S = 0.8x and L = 1.25x of each skin's grid; text never scales with tile size; controls in both the strip's skin menu and Settings > Appearance; the skin menu now stays open after a pick (it used to close on a skin pick). Review round 1: no blocking defects; fixing Starship chase overlap at S, menu clipping at 150% in a small window, tabular digits when a font is picked. Accepted: a Starship busy tile with two source tags at M/100% now truncates ENGAGED instead of spilling its tags past the tile edge (visible change at defaults).

Reviews 2-5 fixed: look menu clamped inside the window both ways, rows wrap at the cap, classic-scrollbar gutter as min-width, one-line Starship busy row. Merged as 4f15ddc.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Tile size S/M/L (0.8x/1x/1.25x of each skin's own grid metrics, M = today) is a stored panel setting, set from the strip's skin menu or Settings > Appearance, applied live through --tile-scale. Skins honour a CSS-variable contract (top of panel.css) that later skins must follow. Verified: ui vitest 111 tests (appearance.test.ts contract for every skin: tile metrics per size, text scaling outside the header, font fallback, long-title clamp; strip.test.ts menu placement), Rust settings round-trip and restart tests, fmt, clippy -D warnings; cargo test --workspace passes except the known flaky open::spawn tests (separate task). Five fresh-context review rounds (chase-light overlap, menu inside the window at 280x240 and 150%, classic-scrollbar gutter, tabular digits). By-eye checks are in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
