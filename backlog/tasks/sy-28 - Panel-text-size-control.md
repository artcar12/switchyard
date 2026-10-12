---
id: SY-28
title: 'Panel: text size control'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 15:06'
updated_date: '2026-10-12 17:15'
labels:
  - panel
  - appearance
dependencies: []
ordinal: 52000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur wants to set the panel's text size on its own, separately from tile size: on the overlay the tile text is small (8-11.5 px in the DJ Deck CSS) and he reads it from a distance.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A text size setting scales the tile and strip text from the skin's own sizes; the default (100%) changes nothing
- [x] #2 It applies live to the open panel and works with every skin and every tile size
- [x] #3 At the largest step, long titles wrap or truncate cleanly instead of overflowing the tile
- [x] #4 The choice persists across restarts
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. text_size (100-150%) in Settings, validated on PUT and load.
2. Every tile and strip font size is Npx * var(--text-scale); the fixed-height header keeps its sizes.
3. Long titles keep the 3-line clamp; one-line labels ellipsize; DJ footer and strip may wrap.
4. Steps 100/115/130/150 in the strip menu and Settings > Appearance.
<!-- SECTION:PLAN:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Text size (100/115/130/150%) scales tile and strip text from each skin's own sizes; 100% changes nothing; the header keeps its size. Applied live, persists. Verified: ui vitest 111 tests (appearance.test.ts contract for every skin: tile metrics per size, text scaling outside the header, font fallback, long-title clamp; strip.test.ts menu placement), Rust settings round-trip and restart tests, fmt, clippy -D warnings; cargo test --workspace passes except the known flaky open::spawn tests (separate task). Five fresh-context review rounds (chase-light overlap, menu inside the window at 280x240 and 150%, classic-scrollbar gutter, tabular digits). By-eye checks are in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
