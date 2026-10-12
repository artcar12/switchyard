---
id: SY-28
title: 'Panel: text size control'
status: To Do
assignee: []
created_date: '2026-10-12 15:06'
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
- [ ] #1 A text size setting scales the tile and strip text from the skin's own sizes; the default (100%) changes nothing
- [ ] #2 It applies live to the open panel and works with every skin and every tile size
- [ ] #3 At the largest step, long titles wrap or truncate cleanly instead of overflowing the tile
- [ ] #4 The choice persists across restarts
<!-- AC:END -->
