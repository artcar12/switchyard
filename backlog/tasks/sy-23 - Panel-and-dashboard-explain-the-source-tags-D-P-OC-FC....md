---
id: SY-23
title: 'Panel and dashboard: explain the source tags (D, P, OC, FC...)'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 14:19'
updated_date: '2026-10-12 18:27'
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
- [x] #1 A user can find out what every tag on a tile means without reading code (legend, tooltip, help entry or similar, in both panel and dashboard)
- [x] #2 The explanation is built from the live tags, so it names the actual instance folder, account and provider behind each tag shown, colour included
- [x] #3 Account tags resolve to something a person recognises (e.g. account email or name if the data has it), or the guide says plainly they are account id prefixes
- [x] #4 README or in-app help documents the tag kinds and when each appears
- [x] #5 Unit tests cover the legend for instance, account and provider tags
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Merged 35a9f09 (dec0724, 18db743, d463999). Two fresh-context review rounds; round 2's medium (colour slots spent on Claude Code, so 5 tags could share a colour) and lows (wording true in every state: empty legend, terminal-only sessions, stale or hidden panel, instance letter rule, dashboard fallback) fixed in d463999, which also moved the tag palette into SkinDef.tags. Tag counting now matches what can have a tile (live, unarchived pinned ended, dormant within STANDBY or any under SHOW ALL/∞).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Tiles' source tags are explained in the panel (TAGS drop-up and a Tags: line in each tile's tooltip) and the dashboard (Settings tag guide, from the panel's published legend with its age, or from live sessions when the panel hasn't reported). Each entry names the instance folder, account id prefix (stated plainly as such, with the instances it was seen in) or agent, in the skin's colour; README documents the kinds and when each appears. Verified: ui tests 140 (model/legend tests for instance, account and provider tags, slots, counting, empty and stale states), tsc, cargo fmt/clippy/test (375 pass) on the merge; by-eye checks in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
