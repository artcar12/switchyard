---
id: SY-25
title: >-
  Classification: a tooling class, and done means merged unless merging needs
  someone else's approval
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 15:50'
updated_date: '2026-10-12 19:34'
labels: []
dependencies:
  - SY-24
type: feature
ordinal: 49000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
The shared project-classes file (SY-24) now has a third group: "tooling", work projects that are internal tooling, each also listed in "work". The owner's rule for when a session's work is finished turns on who merges, not on work vs personal: a project where merging needs someone else's approval is done once its PR is open (awaiting review is someone else's move); tooling and personal projects, merged by the owner alone, are done only once the PR is merged. A Claude skill that archives finished sessions applies this rule today; Switchyard already links sessions to their PRs (phase 6), so it can show the same answer. Without a tooling distinction Switchyard would call a tooling session finished as soon as its PR opens.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Switchyard reads the shared file's tooling list; a tooling project is shown as work with a visible tooling mark, and can be filtered on in Projects, Sessions and Search
- [x] #2 Wherever Switchyard says a session or project is finished or still open on its PR, a work project counts as finished with its PR open or merged, and a tooling or personal project only with it merged
- [x] #3 The rule is stated in spec §2 Classification; tests cover all three kinds with generic fixture names
<!-- AC:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Tooling projects (the shared file's tooling list) show as work with a tooling mark and filter in Projects (Work tab seg), Sessions (tooling=1|0) and Search. A PR verdict (pr_finished) is shown next to PR chips across the dashboard: work is finished with its PR open or merged, tooling and personal only once merged with none open; closed and unknown PRs count for neither. Rule in spec §2 and the §12 SY-25 entry. Verified by classify, api and UI tests with generic names (merged 57ff491; workspace 402 tests and ui 171 pass on main).
<!-- SECTION:FINAL_SUMMARY:END -->
