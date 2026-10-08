---
id: SY-1
title: 'Phase 0: spikes and research'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-07 18:58'
updated_date: '2026-10-08 16:20'
labels:
  - phase-0
dependencies:
  - SY-2
  - SY-3
  - SY-4
  - SY-5
  - SY-6
  - SY-7
priority: high
ordinal: 1000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Umbrella for the six phase-0 items (S1–S3 spikes, R1–R3 research) from docs/switchyard-spec.md §5–§6. All code is throwaway under spikes/; nothing is kept by default. Each item writes its measurements and findings to a section of spikes/REPORT.md. Phase 0 is done when Arthur has read the report and approved whatever plan changes it implies (a dated entry in spec §12). S1 is load-bearing and runs first: if the Mac overlay fails, the panel plan changes before anything else is worth building.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [x] #1 spikes/REPORT.md has a section per item (S1, S2, S3, R1, R2, R3) with measurements, not prose alone
- [x] #2 Spec §12 has a dated entry recording the plan changes phase 0 implied, or stating there were none
- [x] #3 Arthur has approved the report and given the go for phase 1
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-08: Arthur approved the report and gave the go for phase 1. Decisions: signing rcodesign post-build, sidecar identity by build-time plist patch, opencode waiting = storage + log, session-tiles v0.1.0 pushed; Linux animations default off (SY-9), lighter animations parked (SY-10). SY-1 stays In Progress until SY-2 (S1 Mac checks) and SY-3 (S2 run) close.

2026-10-08: SY-3 closed after Arthur's S2 run; all six phase-0 items done.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Phase 0 done: S1-S3 and R1-R3 each have a REPORT.md section with measurements; plan changes recorded in spec §12; Arthur approved and S1/S2 Mac checks passed.
<!-- SECTION:FINAL_SUMMARY:END -->
