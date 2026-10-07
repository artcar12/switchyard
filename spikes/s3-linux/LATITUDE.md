# S3 on the Latitude (about 30 min, half of it unattended)

All from `~/Projects/switchyard/spikes/s3-linux`. Nothing is uploaded; apt and rustup download as usual.

**1. Setup (once)**
```
sudo bash scripts/setup.sh apt          # sudo: the -dev packages
bash scripts/setup.sh rust && . ~/.cargo/env
bash scripts/setup.sh env               # versions -> results/env.txt
bash scripts/run.sh --build-only        # first build ~5-10 min
```

**2. Render + tray** (`scripts/run.sh` = both windows + tray; log in `results/`)
```
bash scripts/run.sh --label render
```
Look:
- Panel window: 5 tiles animating (placeholder "deck" skin). Click it, press `s` for "starship", `a` toggles animation.
- Dashboard window: claude-dash on mock data. Click Work, a project, Sessions; Ctrl+K search.
- Top bar: tray icon with a "2" beside it. Click it: menu. "Waiting count +1" should make it 3.
- Anything broken (blank window, missing fonts, glitches, jank)? Note it.

Screenshots: focus a window, **Alt+Print** (saves at once). Take, in this order: panel deck, panel starship, dashboard home, a project page; then open the tray menu and press **Shift+Print** (whole screen). Then:
```
bash scripts/shots.sh panel-deck panel-starship dashboard-home dashboard-project tray-menu
```
Quit from the tray menu.

If a window stays blank or black after ~15 s: rerun as `WEBKIT_DISABLE_DMABUF_RENDERER=1 bash scripts/run.sh --label render-nodmabuf`, and if still blank `WEBKIT_DISABLE_COMPOSITING_MODE=1 bash scripts/run.sh --label render-nocomp`. Say which one worked.

**3. Idle CPU** (hands-off, ~6 min; don't touch anything, keep each new window visible)
```
bash scripts/cpu-all.sh
```
Measures deck, starship, static (animation off), dashboard, both+tray: app + WebKit helpers, 60 s each. Results: `results/cpu-summary.txt`.

**4. Window behaviour** (Wayland, then XWayland)
```
bash scripts/run.sh --label wintest --page panel --window-test
bash scripts/run.sh --x11 --label wintest --page panel --window-test
```
Watch the panel. When the log says **LOOK NOW**, click another window (e.g. the terminal) over the panel: does the panel stay on top? Note yes/no for each run. Also note whether it visibly moved for the set_position steps. Quit from the tray. The log records what the window reported (MATCH/MISMATCH per position).

**5. Hand back** `results/` and `screenshots/`, plus your notes: breakage (step 2), tray yes/no (step 2), on-top yes/no and moved yes/no (step 4, both runs).

Real skins: when the ported DJ Deck/Starship page exists, copy it over `ui/skins.html` (assets beside it), then repeat steps 2-3 (`run.sh` rebuilds). Or, without rebuilding: `--skins-url file:///abs/path/skins.html`.
