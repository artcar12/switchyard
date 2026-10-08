---
id: SY-19
title: 'Phase 7: Summaries'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 10:07'
updated_date: '2026-10-08 15:13'
labels:
  - phase-7
dependencies: []
priority: high
ordinal: 42000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Spec §2 Summaries, §3 Config file, §5 phase 7. Opt-in project summaries through the user's own CLI providers (claude -p, opencode, agy; no API keys, no network calls of Switchyard's own): a command template per provider in config.json (summary_templates), a Re-run button on the project page, the text and date stored. Runs use a private cwd under Config::summary_dir and are never counted as user sessions. No nightly run, no budget, no per-project cap in v1; max_input_chars bounds the input. Arthur's phase 7 check goes to SY-12.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 Prompt/reply fixtures per provider pass in CI on both OSes
- [x] #2 Summary runs never show up as sessions (provider tests with a run under summary_dir)
- [x] #3 Arthur's phase 7 check is listed in SY-12
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-08, Arthur's M13 on the Mac (release build): with the agy template 'agy --mode plan --sandbox -p "Read the file prompt.txt …"' (7c411c0), Re-run produced a summary showing provider agy, model and date; no new tile or project appeared for the run. Two earlier attempts failed with exit 2 (agy took --mode as the prompt; then 'flag needs an argument' for a trailing -p), fixed in cab633d and 7c411c0.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Phase 7 summaries (SY-19.1) done: prompt/reply fixtures per provider and never-a-user-session tests pass in CI on both OSes (377fa90). Arthur's check is in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
