---
id: SY-21
title: 'CI: macOS leg on a self-hosted runner on the Mac'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-08 13:38'
updated_date: '2026-10-08 14:10'
labels:
  - ci
dependencies: []
ordinal: 45000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
SY-20 moved the macOS leg to manual runs to save GitHub Free minutes, so PRs stopped proving macOS. Self-hosted runners cost no minutes. Arthur asked (2026-10-08) to set one up on his Mac so the macOS leg runs on every push and PR again. The runner runs repo code on his machine as his user: acceptable for a private repo with no fork PRs, but jobs must not touch his real HOME (Claude/opencode data, ~/.cargo, the local signing key) or his default Node 18.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 A runner on the Mac is registered to artcar12/switchyard with label switchyard and starts at login as a LaunchAgent
- [x] #2 macOS leg runs on the self-hosted runner on push to main and on PRs, with every check (sidecar build and .app bundle check included)
- [x] #3 A manual run can still choose the GitHub-hosted macos-latest runner
- [x] #4 Jobs run with a HOME private to the runner, not the user HOME; the bundle stays unsigned as on hosted CI
- [x] #5 A PR run of the macOS leg passes on the self-hosted runner
- [x] #6 Workflow header and README describe the runner, its setup and the trade-offs
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. Install runner v2.338.0 (osx-x64, SHA-256 checked against release notes) in ~/actions-runner/switchyard, outside the repo; register with label switchyard, name mac-switchyard.
2. Runner .env sets HOME to <runner>/home and .path to /usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin, so jobs get their own rustup, npm cache and no signing key (unsigned bundle, as hosted), and the user Node 18 default and data dirs stay untouched.
3. svc.sh install/start: LaunchAgent ~/Library/LaunchAgents/actions.runner.artcar12-switchyard.mac-switchyard.plist.
4. Workflow: matrix [macos, ubuntu-24.04]; macos runs-on [self-hosted, macOS, switchyard], or macos-latest when a dispatch picks github-hosted. Header, README setup/removal, spec §12.
5. actionlint, fresh review, PR run on the runner.
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Checked before install: tests run the opener against a FakeSpawner (no Terminal windows or Apple Events); data paths come from HOME/XDG env, so the private HOME isolates Claude/opencode data; scripts/tauri.sh signs only when $HOME/.local/share/switchyard-build/signing/key.pem exists, absent in the runner HOME. First PR run: dtolnay/rust-toolchain installed rustup under the runner HOME; no ~/.rustup in the real HOME.

PR run 37786252486: macos job on mac-switchyard Succeeded in 12m40s (ubuntu billing-blocked). Review (fresh context) findings, verified and applied: (1) SwiftPM ignored HOME and rewrote the real ~/Library/Caches/org.swift.swiftpm manifest cache at 13:47Z; osascript confirmed NSHomeDirectory ignores HOME but honours CFFIXED_USER_HOME, now in .env. Docs now say the private HOME redirects defaults and is not a boundary (same uid; tests read the live process table). (2) A github-hosted manual run is separate from, not instead of, the queued self-hosted job, and is cold (rust-cache key has arch; Mac is x86_64): documented. (3) Per-PR macOS is x86_64 only: documented. .path dropped /usr/local/bin (Homebrew on Intel: brew cargo, agy, opencode); scripts need only /usr/bin tools. (4) .path starts with the runner HOME .cargo/bin and rust-cache cache-bin false, so rustup persists instead of curl|sh each job. (5) Sleep mid-job fails the job: documented. (6) macOS job named by runner.

PR run 37788090472 after the fixes: macos (self-hosted) Succeeded in 15m33s. Real ~/Library/Caches/org.swift.swiftpm/manifests/manifest.db mtime unchanged (09:47:46 local, from run 1); SwiftPM cache now under the runner HOME; rustup persisted in the runner HOME .cargo/bin. AC3 (hosted choice) checked on the expression (actionlint, review); not run, it costs macOS minutes.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Runner v2.338.0 (osx-x64, SHA-256 checked) in ~/actions-runner/switchyard, registered as mac-switchyard (label switchyard), LaunchAgent at login; .env sets HOME and CFFIXED_USER_HOME to its own home, .path has no Homebrew. CI macOS leg runs there on every push/PR; a manual run can pick macos-latest. Header, README (setup/removal) and spec §12 state the trade-offs, incl. that the private HOME is not a boundary and per-PR macOS is x86_64. Verified by two PR runs passing on the runner (37786252486, 37788090472) and the real SwiftPM cache unchanged after the second.
<!-- SECTION:FINAL_SUMMARY:END -->
