## S3: Tauri on Ubuntu 24.04 GNOME Wayland (SY-4). Status: results pending (Latitude run)

**Built:** a Tauri 2.12.1 app (`spikes/s3-linux/app`): a skins panel (`ui/skins.html`, 5 animated tiles, drop-in replaceable; the S1 CSS port is the real one), a dashboard window (the claude-dash `web/` build, commit 34bc6e5, on a `fetch` mock), a tray with a menu and waiting-count label, and window controls (`--on-top`, `--pos X,Y`, `--window-test`, tray items) that log what the window reports back.

**Pre-flight done (Mac + Docker):**
- Mac `cargo build` clean.
- ubuntu:24.04 Docker: release build OK (rustc 1.99.0, libwebkit2gtk-4.1-0 2.52.6). Only WebKitGTK and GTK3 linked; appindicator dlopened at runtime.
- Under Xvfb both skins and the dashboard render (`results/docker/*.png`). The first cold run once left the panel blank; did not reproduce.
- Software-rendered CPU (doesn't count for AC 2, no GPU): placeholder deck panel 338% of one core with the default renderer, ~107% with `WEBKIT_DISABLE_DMABUF_RENDERER=1` or `WEBKIT_DISABLE_COMPOSITING_MODE=1`. Renderer choice matters.
- `setup.sh apt` installs more than spec §7 lists (pkg-config, curl, ca-certificates; a bare 24.04 failed without them). libxdo-dev not needed.

| AC | Result |
|---|---|
| 1. Both skins + dashboard render, screenshots | PENDING |
| 2. Idle CPU over 60 s | PENDING (`results/cpu-summary.txt`: app + WebKit helpers) |
| 3. Tray appears, or needed package/extension | PENDING |
| 4. Window behaviour on Wayland | PENDING (native Wayland and `--x11` XWayland compared) |

Expected, unverified: on native Wayland GNOME ignores set_position and always-on-top; XWayland likely honours them.
