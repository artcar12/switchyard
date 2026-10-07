## S3: Tauri on Ubuntu 24.04 GNOME Wayland (SY-4). Status: results pending (Latitude run)

**Built:** a Tauri 2.12.1 app (`spikes/s3-linux/app`) with:
- a skins panel (`ui/skins.html`: 5 animated tiles, placeholder "deck"/"starship" skins, replaceable under the drop-in contract in its header);
- a dashboard window (the claude-dash `web/` build on mock data);
- a tray with a menu and a waiting count;
- window probes: `--on-top`, `--pos`, `--window-test`, and tray items.

A page probe logs what the panel actually rendered: `data-skin`, `data-anim`, running CSS animations, and rAF calls per second. `cpu-all.sh` records the probe on every panel row and exits 3 on a mismatch, so a CPU row can't be mislabelled once the real S1 page is swapped in. The renderer choice (`scripts/renderer.sh`) applies to every run and is recorded in each result.

**Pre-flight (done, on Mac and Docker):**
- Mac `cargo build` is clean.
- ubuntu:24.04 Docker: release build passes (rustc 1.99.0, WebKitGTK 2.52.6). Only WebKitGTK and GTK3 are linked; appindicator is dlopened at runtime.
- Under Xvfb, both skins and the dashboard render (`results/docker/*.png`), and the probe reports OK for deck, starship and static.
- The probe flags a page that ignores the contract (`cpu-all-mismatch.txt`) and a stray rAF loop (`rafPerSec 61` with `--anim off` → MISMATCH).
- Software-rendered CPU, which doesn't count toward AC 2 because there is no GPU: deck is 271–338% of one core with the default renderer and about 107% with either fallback (`WEBKIT_DISABLE_DMABUF_RENDERER=1` or `WEBKIT_DISABLE_COMPOSITING_MODE=1`); static is 0.12%. The renderer choice matters.
- `setup.sh apt` installs more than spec §7 lists (pkg-config, curl, ca-certificates); a bare 24.04 failed without them. libxdo-dev isn't needed.
- With no window manager, `is_always_on_top` reads false right after `set_always_on_top(true)`, so the flag the window reports isn't evidence. AC 4 rests on Arthur's observation.

| AC | Result |
|---|---|
| 1. Both skins + dashboard render, screenshots | PENDING: `handback/screenshots/panel-deck.png`, `panel-starship.png`, `dashboard-home.png`, `dashboard-project.png`; which renderer was needed |
| 2. Idle CPU over 60 s | PENDING: `handback/results/cpu-summary.txt` (deck, starship, static, dashboard, both+tray; app + WebKit helpers; every panel row's probe must read OK) |
| 3. Tray appears, or the package/extension needed | PENDING: yes/no with the AppIndicator extension enabled; `handback/screenshots/tray-menu.png` (cropped to the top-right) |
| 4. Window behaviour on Wayland | PENDING: Arthur's observation per run (moved / resized / stayed on top / centred) for native Wayland (`wintest-*.log`) and XWayland (`wintest-x11-*.log`) |

Expected, unverified: on native Wayland GNOME ignores set_position and always-on-top; XWayland honours them.

Files: `spikes/s3-linux/` `app/`, `ui/skins.html`, `scripts/{setup,run,renderer,shots,cpu-all,docker-verify}.sh`, `scripts/{cpu60,crop_png}.py`, `LATITUDE.md`, `results/docker/`.
