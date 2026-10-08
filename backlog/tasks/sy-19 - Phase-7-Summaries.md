---
id: SY-19
title: 'Phase 7: Summaries'
status: In Progress
assignee:
  - '@claude'
created_date: '2026-10-08 10:07'
updated_date: '2026-10-08 10:07'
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
- [ ] #1 Prompt/reply fixtures per provider pass in CI on both OSes
- [ ] #2 Summary runs never show up as sessions (provider tests with a run under summary_dir)
- [ ] #3 Arthur's phase 7 check is listed in SY-12
<!-- AC:END -->
