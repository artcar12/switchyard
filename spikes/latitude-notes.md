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
- Display: 1920×1080, scale 1.0 (from the app's monitor report and the screenshots); refresh rate 60 Hz (Arthur, Settings → Displays: "60 Hz").
- OS point release: 24.04.4 for step 1 (`env.txt`), 24.04.5 from 22:44 on step 2. Arthur's apt update upgraded `base-files` 13ubuntu10.4 → 10.5 (`/var/log/dpkg.log` 22:43:55), so R2 and R3 ran on 24.04.5 and the CPU rows on 24.04.4.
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
- **Renderer check on CPU (step 2, 2026-10-07 22:37–22:40).** Commands as given: `renderer.sh nodmabuf && cpu-all.sh --only deck`, then `nocomp`, then `renderer.sh default` (`results/webkit.env` is empty again). Same build as the step 1 rows, same AC power, nothing else touched. Load average at each row's start: 1.47 0.64 0.87 (nodmabuf), 2.07 0.99 0.97 (nocomp). New files: `handback/results/cpu-deck-20261007-223826.txt` and `cpu-deck-20261007-223938.txt`; both rows are appended to `cpu-summary.txt`.
  ```
  nodmabuf  deck  TOTAL 56.56% of one core (7.07% of the machine, 8 cores) | probe: {"skin":"deck","anim":"on","cssAnimationsRunning":11,"rafPerSec":0,"visibility":"visible"} => OK
  nocomp    deck  TOTAL 56.59% of one core (7.07% of the machine, 8 cores) | probe: {"skin":"deck","anim":"on","cssAnimationsRunning":11,"rafPerSec":0,"visibility":"visible"} => OK
  ```
  Per-process split (% of one core):

  | Renderer | WebKitWebProcess | s3-linux (UI) | Total |
  |---|---|---|---|
  | default (step 1) | 8.66 | 8.45 | 17.11 |
  | nodmabuf | 51.64 | 4.92 | 56.56 |
  | nocomp | 51.56 | 5.03 | 56.59 |

  Both fallbacks cost about 3.3 times the default renderer for the same animated deck. The work moves into the web process: it paints on the CPU there, and the UI process has less compositing to do. So the default renderer's 17% is the floor here, not something a renderer flag reduces. `handback/results/cpu-deck-app.log` is still the step 1 default run's log; the new runs overwrote it in `results/`, so it was not copied.
- Window test (Arthur's eyes): **Wayland**: moved no, resized yes, on top no, centre no. **XWayland**: moved yes, resized yes, on top yes, centre yes. `is_always_on_top` read false on both, even while the panel stayed on top under XWayland.
- Instruction mismatches in `s3-linux/LATITUDE.md`: the repo path; `s`/`a` keys (fixed in both copies); a build time of 2 min, not 5–10; `setup.sh apt` needs Arthur's password (as written).

**R2 / R3**: done in step 2, below.

## Step 2 (2026-10-07, 22:37–22:55)

Order: the renderer CPU check (above, under S3), then the refresh rate, then R3, then R2. No Backlog, spec or spike-code changes in this step.

**System update during the step.** Arthur: "i had to update claude desktop with apt, it updated everything". `/var/log/dpkg.log` shows 74 package upgrades from 22:43 to 22:45. They came after the CPU runs (22:37–22:40) and before R3 (22:48) and R2 (22:49 onwards). Relevant packages:
- `claude-desktop` 2.110.0 → 2.26454.2;
- `gnome-shell` 46.0-0ubuntu6~24.04.14 → ~24.04.15. The running shell is still the one started at 13:35, so the new version was never loaded.

**R2** (`spikes/r2-linux-desktop`, results in `linux-snapshot/`)
- Claude desktop **2.26454.2**, installed from the apt `.deb` (`dpkg -l`: `claude-desktop 2.26454.2`; no snap, no Flatpak). Bundled Claude Code 2.1.293.
- Setup. Arthur: "I created 2 sessions requesting the work ping in claude desktop".
- `python3 collect.py` (22:49, app running). Self-check: "no username, hostname, home path, email, UUID or long hex string found". The agent also read every file and grepped it for the username, the hostname, the home path and the repo name: none found. Nothing was redacted; `out-linux/*` was copied unchanged.
- Findings in `summary.md`:
  - 3 desktop records at `claude-code-sessions/<acct>/<org>/local_<uuid>.json` (depth 2, as on the Mac), each with a cliSessionId and a transcript.
  - Live files at `~/.claude/sessions/<pid>.json`: 2. One has `entrypoint='claude-desktop'` (busy), and its hostSessionId matches a record. The other (`cli`, idle) is this agent's own terminal session, not a desktop one. So only one of Arthur's two desktop sessions had a live `claude` process at 22:49.
  - Owner chain: `~/.config/Claude/claude-code/2.1.293/<hash>/claude` → `/usr/lib/claude-desktop/claude-desktop` [MAIN], whose parent is gnome-shell. `--user-data-dir` is absent.
  - Both live files show "alive, procStart MISMATCH: 2". Not investigated.
  - `claude://` handler: `com.anthropic.Claude.desktop` (`Exec=claude-desktop %U`), per both `xdg-mime` and `gio mime`.
- Deep links (Arthur ran `python3 collect.py deeplink` himself because it lists session titles; his answers were typed into its prompts):

  | Run | App before → after | Record focused | Arthur |
  |---|---|---|---|
  | running (22:54) | 1 main → 1 main, 0 new | yes, 2.0 s after sending | "other". Note: "it created a chip at the top of the screen, clicking that opened claude with the correct session" |
  | cold (22:55) | 0 main → 1 main | yes, 10.0 s after sending | "y" |

  Command: `xdg-open "claude://claude.ai/epitaxy/<sessionId>"`, exit 0 after 0.0 s. In the running case the app got the link and focused the record within 2 s, but did not come to the front. GNOME showed a chip instead, and clicking it brought Claude up on the right session. The agent's reading, not verified: this matches GNOME's "… is ready" notice, shown when Wayland focus-stealing prevention refuses a window activation.
- Instruction mismatch: `r2-linux-desktop/LATITUDE.md` says `cd ~/Projects/switchyard/...`; the repo here is at `~/RNProjects/switchyard`.

**R3** (`sh spikes/r3-terminal/linux-test.sh 2>&1 | tee spikes/r3-terminal/linux-result.txt`, run 22:48–22:49 by the agent from its shell inside the GNOME session, not over ssh)
- Results: 6 cases ran, and all 6 have result, cwd and argv `ok`: `x-te`, `x-te-argv`, `gt`, `gt-argv`, `gt-sessenv` and `gio`. Every one ran in GNOME Terminal 3.52.0 (VTE 0.76.0); the host column is `gnome-terminal-`.
  - Absent: `xte`, `xte-dir` (`xdg-terminal-exec` isn't installed), `ptyxis`, `kgx`. No Flatpak.
- Launchers: `x-terminal-emulator` → `/usr/bin/gnome-terminal.wrapper` (alternative). gsettings `default-applications.terminal exec` is `'x-terminal-emulator'`. GLib 2.80.0-6ubuntu3.9.
- c/o/a (claude/opencode/agy on PATH): `y/y/y` for every case except **`gt-sessenv`: `-/-/y`**. A terminal started from GNOME's session environment (systemd user manager) doesn't have `claude` or `opencode` on PATH; both are installed under nvm. It does have `agy`.
- Launcher state 1 s after the agent started: `x-te`/`x-te-argv` still running (the wrapper); `gnome-terminal` cases rc=0. Start delay 0–1 s.
- Arthur: "windows all closed by themselves, no dialogs".
- `xdg-terminal-exec`: absent (`command -v` finds nothing; the script also reports it absent).


## Step 3 (2026-10-08 UTC, about 02:55–03:35): what `procStart` is

No Backlog, spec or spike-code edits. Commands exactly as given in LATITUDE-SESSION.md step 3.

**1. procStart vs /proc** (one Claude desktop Code session open, plus this agent's terminal session):
```
pid=177042 procStart+entrypoint=3358219 claude-desktop stat22=3358219 btime=1791394507 hz=100 stat22_epoch=1791428089 lstart_utc=Thu Oct  8 02:54:49 2026
pid=58051 procStart+entrypoint=2847323 cli stat22=2847323 btime=1791394507 hz=100 stat22_epoch=1791422980 lstart_utc=Thu Oct  8 01:29:40 2026
```
`procStart` equals field 22 of `/proc/<pid>/stat` (`starttime`, clock ticks since boot, CLK_TCK=100) for both entrypoints. `btime + starttime/hz` gives the same second that `ps -o lstart` reports (1791428089 = 02:54:49 UTC; 1791422980 = 01:29:40 UTC).

**2. Desktop main process arguments:**
```
main pid=176262 args=1 has_claude_url=yes
```
The main process, started by step 2's cold deep link, still carries the `claude://` URL. `args=1` while the URL is present suggests its `/proc/<pid>/cmdline` is one NUL-free string (Electron/Chromium rewriting its process title), not separate arguments. Not checked further, since the command prints only yes/no and a count.

**3. Arthur, and the live-file count.**
- Asked whether, in step 2, one of the two desktop sessions had been closed or stopped, or both were open and idle. Arthur: "open and idle(now at least)". He means both were still open, with the one without a process idle.
- With two desktop sessions open now: Arthur: "both open, one idle". `ls ~/.claude/sessions/*.json | wc -l` at 03:35:09 UTC → **3**. The same loop with `status` added:
  ```
  pid=177042 procStart+entrypoint+status=3358219 claude-desktop idle stat22=3358219 stat22_epoch=1791428089 lstart_utc=Thu Oct  8 02:54:49 2026
  pid=186829 procStart+entrypoint+status=3594311 claude-desktop idle stat22=3594311 stat22_epoch=1791430450 lstart_utc=Thu Oct  8 03:34:10 2026
  pid=58051 procStart+entrypoint+status=2847323 cli busy stat22=2847323 stat22_epoch=1791422980 lstart_utc=Thu Oct  8 01:29:40 2026
  ```
  The 3 files are 2 desktop sessions and this agent's CLI session. The second desktop session's `claude` process (pid 186829) started at 03:34:10 UTC, about a minute before the count, while Arthur was opening the two sessions. The agent's reading, not verified: an open desktop session doesn't always have a live `claude` process (step 2 had one with none), and the app starts one when the session is opened or used. procStart matched stat field 22 for the new process too.

## Problems

1. **Native skin menu hang.** First version: `popup_menu_at` was called inside the WebKit `on_document_title_changed` callback. muda 0.20.0 shows the GTK menu and then spins `gtk::main_iteration()` until `cancel` or `selection-done`. From there it never returned: no "closed" log line, and later clicks opened nothing. Fix: call it from a spawned thread. Tauri's `run_item_main_thread!` then runs it on the event loop, the same path as a JS `menu.popup()`. Verified: opens, closes and switches twice (`menus2` log).
2. **Menu offset.** The popup position is relative to the GTK toplevel, which under GNOME's client-side decorations includes the shadow (26 px) and the title bar. The menu landed about 26 px left and 60 px above the requested point, overlapping the button. Not fixed (finding).
3. **Probe MISMATCH in an interactive run only** (`menus2`): Arthur switched skin before the 3 s probe ran. Not a CPU row.
4. `pkill -f` against the agent's own shell killed that shell twice (exit 144). Harmless; switched to stopping tasks by ID.
5. Step 2: nothing failed. The only unplanned event was the system update during the step (above).
