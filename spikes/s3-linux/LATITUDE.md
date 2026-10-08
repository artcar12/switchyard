# S3 on the Latitude (about 35 min, half of it unattended)

**Done 2026-10-07**: results in `handback/` and `spikes/REPORT.md` S3. Kept for a re-run.

All from the repo's `spikes/s3-linux` (`~/RNProjects/switchyard` on the Latitude). Nothing is uploaded; apt and rustup download as usual.

**1. Setup (once)**
```
sudo bash scripts/setup.sh apt          # sudo: the -dev packages
bash scripts/setup.sh rust && . ~/.cargo/env
bash scripts/setup.sh env               # versions -> results/env.txt
bash scripts/run.sh --build-only        # first build ~2 min on the Latitude
bash scripts/renderer.sh default
```

**2. Render + tray** (`run.sh` = both windows + tray; log in `results/`)
```
bash scripts/run.sh --label render
```
Look:
- Panel: 5 tiles animating ("deck") above session-tiles' control strip. Change skin with the palette button at the bottom right (a native menu; only DJ Deck and Starship Console are ported). The ANIM switch stops every animation. Clicking the header title also cycles S1's test modes (starship, both, blank). There are no skin keys on the S1 page (the old `s`/`a` keys were the placeholder's). The log shows `[panel] probe ... => OK` about 5 s after it opens.
- Dashboard: claude-dash on mock data. Click Work, a project, Sessions; Ctrl+K search.
- Top bar: tray icon with a "2" beside it. Click it to get the menu; "Waiting count +1" should make it 3.
- Anything broken (blank window, missing fonts, glitches, jank)? Note it.

Blank or black window after ~15 s? Quit (tray → Quit, or Ctrl+C), then `bash scripts/renderer.sh nodmabuf` and rerun with `--label render-nodmabuf`. Still blank: `bash scripts/renderer.sh nocomp` and `--label render-nocomp`. The choice sticks for steps 3–4 and is recorded in every log and CPU file. Note which one you needed.

Screenshots, hands-off (needs `sudo apt install gnome-screenshot`; no prompt on GNOME 46): `bash scripts/autoshot.sh NAME -- <app flags>` starts one view, captures the focused window into `screenshots/NAME.png` and quits, e.g. `autoshot.sh panel-starship -- --page panel --skin starship --no-tray` or `autoshot.sh dashboard-project -- --page dashboard --no-tray --dash-route project/work:switchyard`. Menus need a click, so take those by hand.

By hand: focus a window, press **Alt+Print** (window only, saved at once). Take, in this order: panel deck, panel starship, dashboard home, a project page. Then the tray: move any terminal away from the top-right of the screen, open the tray menu, press **Shift+Print**. Then:
```
bash scripts/shots.sh panel-deck panel-starship dashboard-home dashboard-project tray-menu
```
It crops the tray shot to the top-right corner. Open `screenshots/` and check that nothing personal is visible (prompt, names, other windows). Quit from the tray menu.

**3. Idle CPU** (hands-off, ~6 min; don't touch anything, keep each new window visible)
```
bash scripts/cpu-all.sh
```
Measures deck, starship, static (animation off), dashboard, and both+tray: app plus WebKit helpers, 60 s each. Results go to `results/cpu-summary.txt`; each panel row ends `probe: ... => OK`. In "both" the panel opens on top of the dashboard; if the dashboard covers it, drag the dashboard aside within the first 15 s. If it ends with "!!" lines, say so.

**4. Window behaviour** (Wayland, then XWayland)
```
bash scripts/run.sh --label wintest --page panel --window-test
bash scripts/run.sh --x11 --label wintest --page panel --window-test
```
Logs: `results/wintest-*.log` and `results/wintest-x11-*.log`. Follow the log as it runs:
- **WATCH THE PANEL**: 5 s later it tries 3 moves, 3 s apart, then a resize. Note whether it visibly moved and resized.
- **ON TOP, NOW (20 s)**: drag the terminal (or any window) over the panel. Does the panel stay above it?
- Then hide/show/focus/centre. Did it jump to the centre?

Quit from the tray. Your eyes are the result here. The log's "reported a change" and `is_always_on_top` are only what the window says about itself, and on Wayland that isn't reliable. To repeat a check without restarting, use the tray: **Run window test**, or **Panel always on top** / **Move panel to ...**.

**5. Hand back.** After checking the images:
```
mkdir -p handback/results && cp results/*.txt results/*.log handback/results/ && cp -r screenshots handback/
```
Hand back `handback/` (`results/` and `screenshots/` are git-ignored), plus your notes:
- renderer needed (step 2);
- breakage, and whether the tray appeared (step 2);
- moved, resized and on-top yes/no for each run (step 4).

**Real skins** (S1 port, in place; contract in `ui/skins-placeholder.html`):
- Done: `ui/skins.html` is now the S1 port (`s1-skins.css`, `s1-app.js`); the placeholder is `ui/skins-placeholder.html`. If S1's page changes, copy `skins.css`/`app.js` over `s1-skins.css`/`s1-app.js`.
- Or, without rebuilding: `bash scripts/cpu-all.sh --skins-url file:///abs/path/page.html [--skins name1,name2]`.
