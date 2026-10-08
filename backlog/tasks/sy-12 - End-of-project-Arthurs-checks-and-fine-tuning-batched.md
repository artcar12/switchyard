---
id: SY-12
title: 'End of project: Arthur''s checks and fine tuning (batched)'
status: To Do
assignee: []
created_date: '2026-10-08 04:15'
updated_date: '2026-10-08 05:18'
labels: []
dependencies: []
priority: low
ordinal: 16000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur decided on 2026-10-08 to batch his manual checks and the fine-tuning items at the end of the project, and to have agents implement everything that doesn't need him first. This ticket collects them. Agents append to the list as phases finish; Arthur runs it once at the end. Each item names the command, what to look at, and the result to record.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Every pending Arthur check from spec §5 phases 1–7 is listed here with its command and what to look at
- [ ] #2 S2 run-arthur.sh (TCC prompt wording, rebuild re-prompt, tauri dev) is run and recorded in spikes/REPORT.md, then SY-3 and SY-1 close
- [ ] #3 Each fine-tuning item deferred during the project is listed with its source (ticket or spec §12) and either done or explicitly dropped by Arthur
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Initial list (2026-10-08):
- S2 (SY-3): ~/Projects/switchyard/.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/run-arthur.sh from Terminal.app, both Claude instances open (10 min). Keep that worktree.
- Phase 1 check: launch the app on the Mac and the Latitude; tray icon present, panel and dashboard windows open empty.
- Phase 3 Mac panel: title-bar click must not activate the app (S1 finding; spec §12). Spaces waived.
- SY-10 (lighter Linux animations) stays parked unless Arthur picks it up.
- Cleanup Arthur listed for himself: opencode test sessions, agy test conversations and trustedWorkspaces entries, leftover Terminal window and iTerm instance from phase 0.

Phase 1 (SY-11): on the Mac and the Latitude, 
> switchyard@0.1.0 postinstall
> npm ci --prefix ui --no-audit --no-fund

added 92 packages in 4s

added 2 packages, and audited 3 packages in 5s

1 package is looking for funding
  run `npm fund` for details

found 0 vulnerabilities

> switchyard@0.1.0 tauri
> TAURI_APP_PATH=app TAURI_FRONTEND_PATH=ui tauri build

> switchyard-ui@0.1.0 build
> tsc --noEmit && vite build (or install the bundle), launch: dashboard and panel windows appear, tray icon shows; tray menu: Show panel, Open dashboard, Quit each work; a second launch focuses the first. Mac tray title is hidden at 0 (tooltip says 0 waiting).
<!-- SECTION:NOTES:END -->
