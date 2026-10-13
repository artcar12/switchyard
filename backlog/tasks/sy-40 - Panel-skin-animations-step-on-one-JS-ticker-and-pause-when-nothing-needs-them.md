---
id: SY-40
title: 'Panel: skin animations step on one JS ticker'
status: Done
assignee:
  - '@claude'
created_date: '2026-10-13 13:05'
updated_date: '2026-10-13 17:14'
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
- [x] #1 One shared effect layer drives every skin's animated effects from a single JS ticker; no skin keeps a continuous CSS animation (infinite keyframes or transitions on a loop) while animations are on
- [x] #2 Each of the seven skins still shows its effects in stepped form, and turning off the animation switch stops them all, as today
- [x] #3 Linux still defaults the animation switch to off; the Mac default stays on
- [ ] #4 Mac idle CPU with animations on, app plus WebKit helpers, is <= 3% of one core for every skin, measured with scripts/measure-skin-cpu.py and recorded in spikes/REPORT.md
- [x] #5 UI tests cover the ticker starting with the animation switch on and stopping when it's off or the panel unmounts; the Latitude CPU check (target <= 5% of one core per skin with animations on) is added to SY-12
<!-- AC:END -->

## Implementation Plan

<!-- SECTION:PLAN:BEGIN -->
1. ui/src/panel/effects.ts: the shared effect layer. A track is a discrete value table (opacity or transform) with a step in ms; values are read off the wall clock (step index = floor((now - k*step)/step)), so same-period effects stay in step without alignAnimations. One ticker per panel: one setTimeout set to the next step boundary of any effect on screen; writes the inline property only when its value changes; no timer when no effect element is mounted; stops and clears its inline values when the switch is off, reduce-motion is on, or the panel unmounts.
2. Skins mark effect elements with data-fx=<track> (and data-fx-k for chase segments) through shared helpers; Panel scans the shell after each render. Tracks: blinks on/off at their half-period; chases at their own step; DJ meter bars sampled at 200 ms; Starship/arcade/cyberpunk/medieval/reactor tables kept, each skin's steps on one grid so its changes coincide (cyberpunk neon 160 ms = 2 chase steps, arcade attract 480 ms = 4 chase steps, reactor lamp and needles on 150 ms, medieval torch 140 ms). Values chosen in spec §12 as default (change if wrong).
3. Remove every @keyframes/animation from panel.css and the skin CSS; keep .still (transitions) and the still/reduce-motion rest states; update the skin contract text.
4. Tests: contract test (no keyframes or animation in any panel CSS, every data-fx name defined, values within opacity/transform), per-skin tests rewritten for tracks, ticker unit tests with fake clock, and a Panel render test (happy-dom, dev dependency) proving the ticker starts with the switch on and stops when it goes off or the panel unmounts.
5. Gates, screenshots per skin from the mock transport (busy and waiting tiles), fresh-context review, Mac CPU for all seven skins with measure-skin-cpu.py (no other builds running), REPORT.md before/after, SY-12 checks (visible rerun, Latitude <= 5%, by-eye stepped look).
<!-- SECTION:PLAN:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Plan as built, with these changes: the step index is floor(now/step) - k (k steps behind for a chase segment). After review: the five stepped elements with a blur or glow (Cyberpunk neon, Medieval torch glow, Starship tile LED, Reactor lamp, DJ CUE LED) get will-change: opacity while the ticker runs (the shell's data-steps: switch on, no reduce-motion), so steps recomposite rather than repaint; defineTrack throws on a name redefined differently (not under vite HMR). Three fresh-context reviews; the second found the DJ and Reactor will-change selectors dead (shell class placed below .shell), fixed and guarded by tests.
Validation: npm ci, ui build, 192 UI tests (incl. happy-dom Panel tests: ticker on with the switch, off when it goes off, on unmount and under reduce-motion; every will-change rule reaches a rendered element; no stepped element transitions its stepped property; <= 12.5 change moments/s per skin), cargo fmt, clippy -D warnings, 410 cargo tests, no bindings diff; on main at c5aa765 in main's own target. Screenshots of all seven skins in the dev preview with busy and waiting tiles; DOM check: no CSS animations running, inline values clear with the switch off.
AC1: no @keyframes or animation rules remain (test), every loop is a data-fx track on the ticker. AC2: per-skin track tests, screenshots, Panel test for the switch. AC3: SY-40 touched no Rust; Settings::default().animations == !cfg!(target_os = "linux") test unchanged and passing. AC5: panel-effects.test.tsx; Latitude check appended to SY-12.
AC4 not met as measured: full Mac run under load 4-21 (screen in use) had five after-skins over 3%, mostly the app process (Classic, with no effects, 3.2-3.7%); a quieter interleaved rerun had after-skins at 1.9-2.9% but the screen locked. Numbers and caveats in spikes/REPORT.md (SY-40); visible rerun in SY-12.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Every looping skin effect now steps on one shared JS ticker (ui/src/panel/effects.ts) instead of a CSS animation, so WebKit paints only when an effect steps (at most 12.5 times a second per skin) instead of every frame. Each skin keeps its look in stepped form; timings in spec §12 as defaults. The animation switch and reduce-motion stop the ticker and clear its values; Linux still defaults the switch off. Verified by the gates on main (192 UI tests incl. live-Panel ticker tests, 410 cargo tests), screenshots of all seven skins, and three fresh-context reviews. Mac CPU before/after is in spikes/REPORT.md but doesn't prove AC4's <= 3% (busy machine, then locked screen): the visible Mac rerun and the Latitude <= 5% check are in SY-12.
<!-- SECTION:FINAL_SUMMARY:END -->
