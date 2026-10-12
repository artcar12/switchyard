---
id: SY-29
title: 'Panel: choose the font'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-12 15:06'
updated_date: '2026-10-12 17:15'
labels:
  - panel
  - appearance
dependencies: []
ordinal: 53000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur wants to pick the panel font. Each skin sets its own font today (DJ Deck uses ui-rounded / SF Pro Rounded), and session-tiles skins carry theirs in Skin.font().
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A font setting offers "Skin default" (today's behaviour) plus a list of fonts that exist on both macOS and Linux or fall back cleanly
- [x] #2 The chosen font applies live to tiles and the control strip in every skin
- [x] #3 A font that is missing on the machine falls back to the skin default without breaking layout
- [x] #4 The choice persists across restarts
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. font setting: skin (default), geist, geist_mono, system, serif, mono.
2. Skins declare --skin-font(-mono) and use var(--font)/var(--font-mono); a chosen font is put in front of the skin's, so a missing one falls back to it.
3. Geist and Geist Mono are bundled and load only when picked; number readouts use tabular digits.
<!-- SECTION:PLAN:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Font choice (Skin default, Geist, Geist Mono, System, Serif, Monospace) applies live to tiles, strip and header in every skin; the chosen font is put in front of the skin's own, so a missing one falls back to the skin's. Persists. On Linux, WebKitGTK may not know system-ui/ui-serif/ui-monospace, so System falls back to the skin font and Serif/Monospace to the system defaults. Verified: ui vitest 111 tests (appearance.test.ts contract for every skin: tile metrics per size, text scaling outside the header, font fallback, long-title clamp; strip.test.ts menu placement), Rust settings round-trip and restart tests, fmt, clippy -D warnings; cargo test --workspace passes except the known flaky open::spawn tests (separate task). Five fresh-context review rounds (chase-light overlap, menu inside the window at 280x240 and 150%, classic-scrollbar gutter, tabular digits). By-eye checks are in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
