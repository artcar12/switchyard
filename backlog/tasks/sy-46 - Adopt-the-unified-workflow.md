---
id: SY-46
title: Adopt the unified workflow
status: In Progress
assignee:
  - '@claude'
created_date: '2026-11-16 23:37'
updated_date: '2026-11-17 00:29'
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
- [ ] #1 CLAUDE.md, AGENTS.md, .gitignore and backlog config match the template
- [ ] #2 Any spec or plan is Backlog doc-1 and the file is gone; ADRs are decisions; no handoff file
- [ ] #3 No load-bearing project rules left in Claude memory on either machine
- [ ] #4 Gate green, merged and pushed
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
