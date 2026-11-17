---
id: SY-46
title: Adopt the unified workflow
status: Done
assignee:
  - '@claude'
created_date: '2026-11-16 23:37'
updated_date: '2026-11-17 01:43'
labels: []
dependencies: []
ordinal: 85000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Bring this repo onto the unified workflow (claude-skills: skills/working-standard, docs/workflow-audit/decisions.md). Follow the migration steps in claude-skills templates/project/README.md: backlog config, CLAUDE.md as Backlog block + working-standard block + project-only rules, AGENTS.md pointer, .agent-runs/ and .claude/worktrees/ in .gitignore, spec/plan/ADRs/handoff files imported into Backlog (spec as doc-1), load-bearing Claude memory moved into Backlog or CLAUDE.md, repo-local git-sync hooks removed once the git-sync mod is on every machine.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 CLAUDE.md, AGENTS.md, .gitignore and backlog config match the template
- [x] #2 Any spec or plan is Backlog doc-1 and the file is gone; ADRs are decisions; no handoff file
- [x] #3 No load-bearing project rules left in Claude memory on the Mac (the Latitude session migrates its own memory, per the brief)
- [x] #4 Gate green, merged and pushed
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Backlog config: remote_operations and check_active_branches on.
2. Spec docs/switchyard-spec.md -> Backlog doc-1 with §5 and §12 inside; §12 change log stays a dated section of doc-1 (new decisions from now: backlog decision plus doc-1 update). docs/plugin-design.md -> doc-2. release-notes.md stays (product doc). Delete both source files.
3. Every reference to the two files (CLAUDE.md, README, tickets refs/descriptions/notes, spikes, code comment) points to doc-1 / doc-2.
4. spikes/LATITUDE-SESSION.md is a handoff file: its open step 5 moves into SY-44.9 (plan), file deleted. spikes/latitude-notes.md and REPORT.md stay as spike output.
5. CLAUDE.md: Backlog block, working-standard block, project rules only (gate, spikes, SY-12 running list, rules moved from Mac Claude memory). AGENTS.md pointer. .gitignore lines already present.
6. Mac memory: load-bearing rules into CLAUDE.md, stale ones dropped, files deleted.
7. Gate, fresh-context review, merge to main, push, CI.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-11-16 done on the branch:
- Backlog config: remote_operations and check_active_branches on. CLAUDE.md = Backlog block + working-standard block + project rules (doc-1/doc-2 mapping, SY-12, spikes, Latitude rule, separate cargo targets, CPU benchmark rule, gate). AGENTS.md pointer, also added to ci.yml paths-ignore. .gitignore already had .agent-runs/ and .claude/worktrees/.
- docs/switchyard-spec.md -> doc-1 (§5 and the 63-entry §12 kept; §9 merge bullet defers to the standard; new 2026-11-16 §12 entry). docs/plugin-design.md -> doc-2. decision-1 records it: §12 stays the dated log, each new decision's why goes in a backlog decision. release-notes.md and REPORT.md stay. About 93 'spec §N' / 'plugin design §N' code comments left as written (they map to doc-1/doc-2); every path reference rewritten (README, REPORT.md, a spike comment, 29 tickets' refs/docs/text).
- spikes/LATITUDE-SESSION.md (handoff file) deleted; its step 5 is now SY-44.9's plan, and SY-44.9's notes record that run 1 already happened (origin/latitude-sy-44-9, unmerged) and what it left open. SY-12 notes the quiet-Mac items are superseded by the benchmark rule.
- Mac memory: the five files' rules moved into CLAUDE.md (hosted-CI one dropped as stale: Ubuntu CI green since 11-06); files deleted, MEMORY.md empty. AC #3 reworded to the Mac; the Latitude's memory is its own session's job.
- decision-1 body: backlog decision create only writes the skeleton, so its sections were filled in the file (as ai_vis does); backlog/decisions/ had to be created by hand (the CLI failed with ENOENT without it).
- Gate on c536e15 (only one spike comment differs from main's code): UI build/tests, fmt, clippy, build, deno check passed; full cargo test failed twice at load average 30 to 40 with different plugin-call timeouts each time (2, then 6 tests; each passes alone), then passed all 19 suites with --test-threads=4. Bindings check clean.
- Reviews: four fresh-context rounds; round 4 found only low-severity wording, fixed.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Switchyard is on the unified workflow. Spec and provider plugins design are Backlog doc-1 and doc-2 (decision-1: §12 stays the dated log, each new decision's why is a backlog decision); the files are gone and every path reference points at the docs. The Latitude handoff file is gone; its step is SY-44.9's plan, with run 1's unmerged results and open items in the notes. CLAUDE.md holds project rules only, including the rules that lived in Mac Claude memory (now deleted); AGENTS.md is a pointer; Backlog remote operations and active-branch checks are on. Verified: gate green (cargo test at --test-threads=4 under heavy machine load), four fresh-context review rounds, merged at 41d5f71, CI run 43994450367 green on macOS and Ubuntu.
<!-- SECTION:FINAL_SUMMARY:END -->
