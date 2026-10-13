---
id: SY-40
title: 'Panel: skin animations step on one JS ticker'
status: To Do
assignee: []
created_date: '2026-10-13 13:05'
updated_date: '2026-10-13 13:06'
labels:
  - panel
  - perf
dependencies:
  - SY-10
references:
  - spikes/REPORT.md
ordinal: 64000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
SY-10: continuous CSS animations cost 17-22% of one core on the Latitude (WebKitGTK repaints every frame while any animation runs; 2.5x the effects cost only ~30% more, so the cost looks per frame, not per effect). Arthur picked options A and D on 2026-10-13 (not C: no pausing on occlusion or when nothing is busy). A: one JS ticker steps the effects a few times a second instead of continuous CSS animations, so WebKit repaints only on change. D: Linux keeps animations off by default (SY-9). Effects become stepped (blinks, 3-4 step fades, meters ~5 Hz, chase at its own step). All seven skins are affected. CPU targets are defaults (change if wrong). Measure the Mac with scripts/measure-skin-cpu.py.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 One shared effect layer drives every skin's animated effects from a single JS ticker; no skin keeps a continuous CSS animation (infinite keyframes or transitions on a loop) while animations are on
- [ ] #2 Each of the seven skins still shows its effects in stepped form, and turning off the animation switch stops them all, as today
- [ ] #3 Linux still defaults the animation switch to off; the Mac default stays on
- [ ] #4 Mac idle CPU with animations on, app plus WebKit helpers, is <= 3% of one core for every skin, measured with scripts/measure-skin-cpu.py and recorded in spikes/REPORT.md
- [ ] #5 UI tests cover the ticker starting with the animation switch on and stopping when it's off or the panel unmounts; the Latitude CPU check (target <= 5% of one core per skin with animations on) is added to SY-12
<!-- AC:END -->
