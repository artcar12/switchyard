---
id: SY-10
title: 'Lighter skin animations: find what drives WebKitGTK cost and pick an approach'
status: Done
assignee: []
created_date: '2026-10-08 03:41'
updated_date: '2026-10-13 13:06'
labels:
  - panel
  - linux
  - perf
dependencies:
  - SY-9
references:
  - spikes/REPORT.md
  - spikes/s3-linux/handback/results/cpu-summary.txt
priority: low
ordinal: 10000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Not scheduled; skins stay as they are until Arthur picks an option. Until then Linux defaults animations off (SY-9).

Findings (phase 0, spikes/REPORT.md S1 and S3):
- Latitude (WebKitGTK 2.52.6, 60 Hz), 60 s idle, app + WebKit helpers, % of one core: DJ Deck 17.1 (11 CSS animations), Starship 22.3 (27), still mode 0.23, dashboard 0.57. Split for DJ Deck: web process 8.7, UI process 8.5.
- Effect count barely matters: 2.5x the animations costs ~30% more. Working hypothesis (unproven): while any CSS animation runs, WebKitGTK repaints and composites every frame at the display rate, so cost is per frame, not per effect.
- Renderer flags don't help: WEBKIT_DISABLE_DMABUF_RENDERER=1 and WEBKIT_DISABLE_COMPOSITING_MODE=1 both cost 56.6% (CPU painting in the web process).
- Mac (S1 first pass, single samples, older build): DJ Deck 0.08%, Starship 6.52%, both 7.99% (target <= 3%); cause unproven there too, discriminating runs pending (SY-2).

Options:
A. Fewer frames: replace continuous CSS animations with one JS ticker that changes classes/variables a few times a second (blinks on/off or 3-4 step fades at ~400 ms, level meters ~5 Hz, chase at its 0.1 s step). WebKit then repaints only on change. Estimate ~1 day of agent work for a shared effect layer (both skins use ~5 effect kinds: blink, level meter, LED chase, glow, outline). Cost: fades become stepped, meters less smooth. Likely also helps Mac Starship.
B. Cut specific effects (glows, chase, clip-path edges, filter drop-shadow) per skin. Only worth it if cost turns out to be per effect, not per frame.
C. Pause animations when the panel is occluded/hidden or nothing is waiting or busy. Lowers the average, not the worst case; combines with A or B.
D. Keep animations off on Linux (status quo after SY-9).

First step for whoever picks this up: a single-animation CPU run on the Latitude (one blinking LED, everything else still) to test the per-frame hypothesis; ~5 min of Arthur's time with spikes/s3-linux/scripts/cpu-all.sh and a variant of ui/skins.html.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 A CPU run on the Latitude with a single running CSS animation (everything else still) is recorded, and the per-frame vs per-effect question is answered from it
- [x] #2 Arthur has picked an option (A, B, C, D or a mix) and the choice is recorded in this ticket and spec §12
- [x] #3 If an option other than D is picked, follow-up implementation work is filed with a CPU target for the Latitude and the Mac
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
2026-10-13, Arthur picked A and D (not C): one JS ticker stepping the effects, Linux keeps animations off by default. Implementation filed as SY-40 with CPU targets (Mac <= 3% per skin, Latitude <= 5%, defaults). AC1 (the single-animation Latitude run) was not run: Arthur chose without it, and SY-40's Latitude CPU check in SY-12 measures the result directly.
<!-- SECTION:NOTES:END -->

## Final Summary

<!-- SECTION:FINAL_SUMMARY:BEGIN -->
Option chosen: A + D (Arthur, 2026-10-13), recorded here and in spec §12; implementation is SY-40. AC1 left unchecked on purpose: the per-frame question wasn't tested separately, SY-40's Latitude measurement replaces it.
<!-- SECTION:FINAL_SUMMARY:END -->
