# Latitude session notes (phase 0)

Written by the Latitude Claude session on 2026-10-07, after the S3 run. `spikes/LATITUDE-SESSION.md` arrived (via `git pull`) only after S3 was finished, so the run did not follow it. Departures from it are listed first.

## Departures from LATITUDE-SESSION.md (the run happened before it arrived)

- **Committed on local `main`, then moved.** Two commits were made on local `main` before the pull. They were never pushed. After the pull they were rebased onto `origin/main` (one conflict in `spikes/s3-linux/LATITUDE.md` line 19, where both sides replaced the stale `s`/`a` keys text; the Latitude version was kept). They were then moved to `latitude-results`, and local `main` was reset to `origin/main`. Everything is on this branch.
- **Backlog CLI used.** SY-4: implementation notes added, AC 1–4 checked, final summary, status Done. **SY-8 created** ("Panel: session-tiles control strip and skin menu", labels phase-3, panel, 5 ACs). The parent may want to redo or revert these.
- **Spec edited, at Arthur's explicit request.** §2 Panel row and §5 phase 3 row now include session-tiles' bottom control strip, a skin-menu button and an animation switch. §12 has a change-log line and S3 findings appended under the phase 0 findings. Arthur picked "Spike + spec" when asked; the animation switch came from "make an option to turn off animations if they cost that much".
- **Spike code beyond trivial fixes, at Arthur's request.** The S3 panel gained the control strip, a native skin menu and an ANIM switch. The list is under "Changed code".
- **`spikes/REPORT.md` S3 section written** with the results, and the summary row was updated.

## S3: what was actually run

All from `spikes/s3-linux` (the repo is at `~/RNProjects/switchyard` here, not `~/Projects`).

| Step | Command | Outcome |
|---|---|---|
| 1 apt | `sudo bash scripts/setup.sh apt` (Arthur typed it; sudo needs a password) | OK |
| 1 rust | `bash scripts/setup.sh rust` | rustc/cargo 1.99.0 into `~/.cargo` |
| 1 env | `bash scripts/setup.sh env` | `handback/results/env.txt` |
| 1 build | `bash scripts/run.sh --build-only` | 2 min 10 s, no warnings |
| 1 renderer | `bash scripts/renderer.sh default` | default kept; no fallback ever needed |
| 2 render | `bash scripts/run.sh --label render` | Both windows and the tray OK; probe `=> OK` at 6.2 s. Arthur took no screenshots in this run. |
| 2 shots | `scripts/autoshot.sh` (new, see below) ×4, plus two menu captures triggered from the app log | 6 images in `handback/screenshots/` |
| 2 menu | `run.sh --label menus` / `--label menus2 --page panel --skin deck` | First try: the skin menu hung (see Problems). Second: worked twice. |
| 3 CPU | `bash scripts/cpu-all.sh` | All rows OK, no `!!` and no MISMATCH |
| 4 Wayland | `run.sh --label wintest --page panel --window-test` (twice; Arthur asked for a second run to watch closer) | Arthur's answers below (second run) |
| 4 XWayland | `run.sh --x11 --label wintest --page panel --window-test` | Arthur's answers below |
| 5 | `cp results/*.txt results/*.log handback/results/ && cp -r screenshots handback/` | Done, privacy-checked |

### Departures from `s3-linux/LATITUDE.md`

- **Skin switching:** the `s`/`a` keys belonged to the placeholder page. On the real S1 page, clicking the header title cycles skins. A palette button with a native menu was then added at Arthur's request.
- **Screenshots:** Arthur asked for a tool so the agent could take them ("install a tool you can use to take screenshots or give me the command, you'll need it for more than this"). He installed `gnome-screenshot` (apt). It uses GNOME Shell's screenshot D-Bus interface, which allows it, and showed no prompt. The four window shots were taken by `scripts/autoshot.sh` with the app opened on each view. The skin-menu and tray-menu shots were full-screen captures, cropped and masked to the app, top bar and menu (terminal text blanked). `shots.sh` was not used.
- **Tray shot:** the first attempt missed the open menu (the agent's timing instructions were wrong). The second came from a burst of full-screen captures every 2 s. Arthur asked to stop that ("can you stop taking screenshots?"); it was stopped, and all full-screen frames were deleted.
- **The panel screenshots predate the ANIM switch** (they show 6 controls in the strip, not 7). They were not retaken because Arthur asked to stop screenshots.
- **The Wayland window test ran twice.** The first run's answers weren't given; Arthur: "do the others again I'll watch closer".
- **The `render` run had both windows; the menu runs used the panel only.**

### Changed code (spike, all on this branch)

- `ui/strip.css`, `ui/strip.js` (new), `ui/skins.html`: session-tiles' bottom control strip, drawn from Arthur's photos of the Mac app (photos not committed: they show work ticket IDs). Show all, pinned and dormant switches and the knob and slider are visual only. **ANIM** is real (S1 still mode). The **skin button** asks the app for a native menu through the document title (`S3MENU <seq> <skin> <x> <y>`), the same channel as the probe, so no IPC permission is needed.
- `app/src/main.rs`: the native skin menu (`popup_menu_at`, 7 session-tiles skins, only DJ Deck and Starship enabled, current one checked), the choice sent back by `eval`, and the tray handler ignoring `skin:` ids. Also `--dash-route ROUTE` (sets the dashboard's hash route after load).
- `scripts/autoshot.sh` (new): opens one view, captures the focused window with `gnome-screenshot -w`, quits.
- `scripts/crop_png.py`: `--box X,Y,W,H` with bounds checks; the default top-right crop is unchanged.
- `scripts/run.sh`: usage line only. `LATITUDE.md`: done marker, real path, palette/ANIM/autoshot.
- `.gitignore` (`__pycache__/`), `spikes/s3-linux/.gitignore` (`/screenshots/`, so `handback/screenshots/` isn't ignored).
- A fresh-context review of the code found 6 issues. 5 were fixed: the blank skin was a dead end, the seq was reused after a page reload, no menu item was checked for "both", Starship corner brackets were drawn on the strip, and the crop had no bounds checks. The 6th, the menu offset, is a finding (below).

## Arthur's observations (verbatim)

- Step 2: "1. s and a do nothing 2. search works 3. top bar and count work 4. install a tool you can use to take screenshots or give me the command, you'll need it for more than this 5. quit from tray worked"
- Tray label: "there was a 2 next to it before that turned into a 3 when I clicked the count inside the popup menu on the tray icon menu"
- Look and skin chooser (on his photos of the Mac app): "I like how that one looked and the way the skin chooser worked(drop down menu)"; the drawer "opens when you click the artist paint thing button"
- Skin menu, first build: "menu opened next to the button the first time, showed list of skins. clicking the button again does nothing"
- Skin menu, after the fix: no verbal answer. The log shows two opens, two closes and two switches (`menus2-20261007-220653.log`).
- After the CPU numbers: "before that make an option to turn off animations if they cost that much, then proceed"; then "anim works"
- Window test, Wayland (second run): "didn't move, did shrink but if I blinked I would have missed it, not on top, no centre"
- Window test, XWayland: "moved, shrank, stayed on top, centred"

## Extra information

**Machine**
- CPU: Intel Core i7-7820HQ @ 2.90GHz, 8 CPUs (4C/8T). RAM: 31 GiB.
- GPU: Intel HD Graphics 630, driver `i915` (in use). NVIDIA GeForce 940MX present, with no driver in use (modules `nvidiafb`, `nouveau` available). Rendering is on the Intel GPU.
- Kernel 7.0.0-34-generic; Ubuntu 24.04.4 LTS (VERSION_ID 24.04); GNOME Shell 46.0; XDG_SESSION_TYPE=wayland.
- Display: 1920×1080, scale 1.0 (from the app's monitor report and the screenshots); refresh rate not checked.
- Power: on AC (`/sys/class/power_supply/AC/online` = 1), `powerprofilesctl get` = balanced (read after the run; not changed during it).
- Other enabled GNOME extensions: Resource_Monitor, ding, tiling-assistant, ubuntu-appindicators, ubuntu-dock.

**S3**
- Renderer: default. Nothing failed.
- Rendering: no breakage reported by Arthur. Seen in the screenshots: S1's 0.5 px scanline gradient shows as uneven horizontal bands in the DJ Deck background at scale 1.0 (also in the earlier Docker shots). Starship's chamfered edges, the glows and the fonts look right in `panel-starship.png`. Smoothness and jank were not asked about.
- Tray: the icon appeared. Label "2" → "3" per Arthur. The menu worked, including Quit. In the later `tray-menu.png` capture no number is visible beside the icon; not investigated.
  - `gnome-extensions list --enabled | grep -i appindicator` → `ubuntu-appindicators@ubuntu.com`
  - Packages: gnome-shell-extension-appindicator 58-1ubuntu24.04.1; libayatana-appindicator3-1 / -dev 0.5.93-1build3; gir1.2-ayatanaappindicator3-0.1 0.5.93-1build3; libayatana-indicator3-7 / -dev 0.9.4-1build1; libayatana-ido3-0.4-0 / -dev 0.10.1-1build2.
- CPU (`cpu-summary.txt`; `uptime` wasn't run before `cpu-all.sh`, but each row's file records the load average at its start: deck 0.44 1.08 1.26, starship 0.90 1.29 1.33, static 0.82 0.91 1.16, dashboard 0.19 0.87 1.17, both 0.88 1.37 1.36). No `!!`, no MISMATCH:
  ```
  deck           TOTAL 17.11% of one core (2.14% of the machine, 8 cores) | probe: {"skin":"deck","anim":"on","cssAnimationsRunning":11,"rafPerSec":0,"visibility":"visible"} => OK
  starship       TOTAL 22.27% of one core (2.78% of the machine, 8 cores) | probe: {"skin":"starship","anim":"on","cssAnimationsRunning":27,"rafPerSec":0,"visibility":"visible"} => OK
  static         TOTAL 0.23% of one core (0.03% of the machine, 8 cores) | probe: {"skin":"deck","anim":"off","cssAnimationsRunning":0,"rafPerSec":0,"visibility":"visible"} => OK
  dashboard      TOTAL 0.57% of one core (0.07% of the machine, 8 cores) | probe: -
  both           TOTAL 20.96% of one core (2.62% of the machine, 8 cores) | probe: {"skin":"deck","anim":"on","cssAnimationsRunning":11,"rafPerSec":0,"visibility":"visible"} => OK
  ```
  The CPU runs used the build with the control strip; it has no animations, and it had no ANIM switch yet.
- Window test (Arthur's eyes): **Wayland**: moved no, resized yes, on top no, centre no. **XWayland**: moved yes, resized yes, on top yes, centre yes. `is_always_on_top` read false on both, even while the panel stayed on top under XWayland.
- Instruction mismatches in `s3-linux/LATITUDE.md`: the repo path; `s`/`a` keys (fixed in both copies); a build time of 2 min, not 5–10; `setup.sh apt` needs Arthur's password (as written).

**R2 / R3**: not started. `xdg-terminal-exec`: not installed (`command -v` finds nothing).

## Problems

1. **Native skin menu hang.** First version: `popup_menu_at` was called inside the WebKit `on_document_title_changed` callback. muda 0.20.0 shows the GTK menu and then spins `gtk::main_iteration()` until `cancel` or `selection-done`. From there it never returned: no "closed" log line, and later clicks opened nothing. Fix: call it from a spawned thread. Tauri's `run_item_main_thread!` then runs it on the event loop, the same path as a JS `menu.popup()`. Verified: opens, closes and switches twice (`menus2` log).
2. **Menu offset.** The popup position is relative to the GTK toplevel, which under GNOME's client-side decorations includes the shadow (26 px) and the title bar. The menu landed about 26 px left and 60 px above the requested point, overlapping the button. Not fixed (finding).
3. **Probe MISMATCH in an interactive run only** (`menus2`): Arthur switched skin before the 3 s probe ran. Not a CPU row.
4. `pkill -f` against the agent's own shell killed that shell twice (exit 144). Harmless; switched to stopping tasks by ID.
