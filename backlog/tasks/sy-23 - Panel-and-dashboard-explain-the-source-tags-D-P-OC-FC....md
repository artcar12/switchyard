---
id: SY-23
title: 'Panel and dashboard: explain the source tags (D, P, OC, FC...)'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 14:19'
updated_date: '2026-10-12 17:16'
labels: []
dependencies: []
ordinal: 47000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Tiles carry short source tags with no explanation anywhere, so a user cannot tell what they mean. They come from `sourceTags()` in `ui/src/panel/model.ts` and only appear when there is more than one of a kind: an instance tag (letter after "Claude" in the desktop data folder, plain "Claude" is D, "Claude-personal" is P), an account tag (first two characters of the account id, e.g. FC, which is meaningless to a person), and a provider tag (OC = opencode, AGY = agy; Claude Code gets none). Each value has its own colour slot. The two-letter account tags are the worst case: nothing on screen links FC to an account.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A user can find out what every tag on a tile means without reading code (legend, tooltip, help entry or similar, in both panel and dashboard)
- [ ] #2 The explanation is built from the live tags, so it names the actual instance folder, account and provider behind each tag shown, colour included
- [ ] #3 Account tags resolve to something a person recognises (e.g. account email or name if the data has it), or the guide says plainly they are account id prefixes
- [ ] #4 README or in-app help documents the tag kinds and when each appears
- [ ] #5 Unit tests cover the legend for instance, account and provider tags
<!-- AC:END -->
