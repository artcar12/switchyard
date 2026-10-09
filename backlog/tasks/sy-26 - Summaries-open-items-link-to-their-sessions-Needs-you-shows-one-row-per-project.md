---
id: SY-26
title: >-
  Summaries: open items link to their sessions; Needs-you shows one row per
  project
status: Done
assignee:
  - '@claude'
created_date: '2026-10-09 17:33'
updated_date: '2026-10-09 18:04'
labels: []
dependencies: []
ordinal: 50000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur, 2026-10-09: in the dashboard's Needs-you strip, clicking a summary open item goes to the project page, not a session, and the project page's Open items list has no way to open the session an item came from. Open items are written per project by the summary run and store only text, kind, waiting_on and since, so nothing ties an item to the session(s) it came from. The summary prompt already numbers each session it sends (<session n=...>), so the reply can name them. Also: Needs-you lists every open item as its own row, so one summarised project with 7 items shows as 7 identical-looking project rows.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 The summary prompt asks for the session numbers each open item came from, and the parsed TopicItem carries the matching session ids (numbers that match no sent session are dropped; a reply without them still parses)
- [x] #2 Needs-you shows one row per project for summary open items, with the item count, the decision count, and the oldest wait
- [x] #3 From Needs-you and from the project page's Open items, an item with linked sessions opens its session (drawer); items without one stay project-only
- [x] #4 Summaries stored before this change still load and display
- [x] #5 Prompt/reply fixtures, parser unit tests and the UI model tests cover the new field and the grouping
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. TopicItem gains sessions: Vec<ItemSession{id,provider}> (serde default, so stored topics still read).
2. Prompt asks each open item for its session numbers (the prompt's n); Prompt records the sessions sent in order.
3. reply::parse maps numbers (ints or numeric strings) to sent sessions, newest first, deduped; unknown numbers dropped.
4. UI: needs() groups open items into one row per project (decisions first, oldest dated item sets the wait); row shows count, decisions, top item; +N more toggle lists the rest; item text opens its newest session in the drawer.
5. Project page: Session buttons per item (max 3).
6. Mock transport gets a summarised project so the dev preview shows it; fixtures blessed; tests.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Review (fresh-context subagent): rows keyed by position let a +N more expansion move to another project on reorder; Session button keys could collide across providers. Both fixed before commit d4f60ca. CI on d4f60ca failed in bindings::export_bindings: remove_dir_all of the old staging copy hit ENOTEMPTY on the CI Mac after the swap succeeded; made that cleanup best-effort (ec026d8). Ubuntu leg not started (GitHub billing, SY-20).
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Open items now name the sessions they came from: the summary prompt asks for each item's session numbers, the parser maps them to {id, provider} (TopicItem.sessions, serde default for stored summaries). Needs-you shows one row per project (count, decisions, oldest wait, +N more toggle), an item's text opens its newest session in the drawer, and the project page has Session buttons per item. Verified: cargo test/clippy/fmt, vitest 80 passed, UI build, blessed prompt/reply fixtures, browser check of the dev mock at desktop and phone width, CI macOS leg green on ec026d8. Existing summaries get links after a Re-run.
<!-- SECTION:FINAL_SUMMARY:END -->
