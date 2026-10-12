---
id: SY-29
title: 'Panel: choose the font'
status: To Do
assignee: []
created_date: '2026-10-12 15:06'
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
- [ ] #1 A font setting offers "Skin default" (today's behaviour) plus a list of fonts that exist on both macOS and Linux or fall back cleanly
- [ ] #2 The chosen font applies live to tiles and the control strip in every skin
- [ ] #3 A font that is missing on the machine falls back to the skin default without breaking layout
- [ ] #4 The choice persists across restarts
<!-- AC:END -->
