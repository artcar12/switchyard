---
id: SY-27
title: 'Panel: tile size S/M/L'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-12 15:06'
updated_date: '2026-10-12 15:15'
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
- [ ] #1 A tile size setting with S, M and L, where M matches the current tiles
- [ ] #2 Changing it resizes the tiles in the open panel without a restart, in every skin
- [ ] #3 Tile text stays readable and unclipped at S in every skin
- [ ] #4 The choice persists across restarts
<!-- AC:END -->
