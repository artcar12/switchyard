---
id: SY-26
title: >-
  Summaries: open items link to their sessions; Needs-you shows one row per
  project
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-09 17:33'
updated_date: '2026-10-09 17:42'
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
- [ ] #1 The summary prompt asks for the session numbers each open item came from, and the parsed TopicItem carries the matching session ids (numbers that match no sent session are dropped; a reply without them still parses)
- [ ] #2 Needs-you shows one row per project for summary open items, with the item count, the decision count, and the oldest wait
- [ ] #3 From Needs-you and from the project page's Open items, an item with linked sessions opens its session (drawer); items without one stay project-only
- [ ] #4 Summaries stored before this change still load and display
- [ ] #5 Prompt/reply fixtures, parser unit tests and the UI model tests cover the new field and the grouping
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
