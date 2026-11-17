# Phase 0 report: spikes and research

Spec: Backlog doc-1 (then `docs/switchyard-spec.md`) §5–§6. Tickets SY-1..SY-7. Spike code under `spikes/<id>/` is throwaway. Every item had at least one fresh-context review; S1 and S2 (load-bearing) had two independent reviews each, R1 two rounds. Findings were verified before fixing.

Machine for the Mac items: Intel Mac (i9-9980HK, x86_64), macOS 26.7.1, Rust 1.98 (Homebrew), Node 24.15. Date: 2026-10-07.

## Summary

| Item | Result | Waiting on |
|---|---|---|
| S1 Mac overlay | tauri-nspanel 2.1.0 works; properties match FloatingPanel. **CPU target met on the quick check**: both skins 0.08% (Session Tiles 0.65%; target ≤ 3%); render cost sits in WindowServer, ~+1.7 points, noisy. First pass (older build) was 7.99%. A Tauri launch-activation trap was found and fixed. Window check: tile click doesn't activate, stays on top; **a title-text click activated the app** (phase 3 fix). | Done (Spaces waived) |
| S2 TCC consent | The signed build spawns the sidecar as its own responsible process. **Arthur's run: one Allow covers both instances, the A/B rebuild (same DR) doesn't prompt again, routing is right, and `tauri dev` prompts separately, naming Terminal.** codesign can't use a self-signed identity without a security-setting change; rcodesign works. The sidecar needs its own plist identity, or it carries Session Tiles'. | Done |
| S3 Linux WebKitGTK | Latitude: both skins and the dashboard render on the default renderer; the tray icon, its count label and its menu work. **Animated skins cost 17–22% of one core** (still mode 0.23%, dashboard 0.57%). Native Wayland ignores move, on-top and centre (resize works); XWayland honours all four. A native GTK skin menu works from a worker thread, not from inside a WebKit signal. | Nothing; SY-4 done |
| R1 opencode / agy formats | Done. Both have meaningful `live()`, `index()`, `prose()`, `resume_cmd()`; `owner()` folds into `live()`. 16 fixtures, 42/42 checker cases pass. opencode non-bash waiting needs a decision. | Decision (opencode waiting) |
| R2 Claude desktop on Linux | Done. Record format matches the Mac (depth 2, same keys); data dir `~/.config/Claude`. `xdg-open claude://…` routes running and cold; when running, GNOME shows a chip instead of raising the window. **`procStart` on Linux is `/proc/<pid>/stat` starttime (ticks since boot), so ccsession's liveness check would drop every Linux session**; the port compares it with stat field 22. Mac drift found (`needs_action` vs `needs_user`, new live-file fields). | Nothing |
| P0 plugin runtime (SY-44.1) | Mac done (busy machine), Linux pending. Deno 2.9.8. With plugins reading through batched host services, Deno costs 0.5–0.9% of a core at today's cadence (shape A ~0.3 points cheaper, measured with half the processes the design needs); engine plus runtime 2.5–3.5% in the same busy windows (the app alone was 2.0–2.6%), 1.5–2.3% with the quiet-machine engine figure: over or borderline against 2%. Worker permissions need `--unstable-worker-options`. Bundle +99 MB (app 16 MB). 392 MB index through the host: 1.20 s with binary frames, excluding reads (Rust 1.13 s including them), 4.5 s as JSON strings. | Arthur picked B (spec §12); budget gated on the quiet-Mac rerun (SY-12); Linux deferred to SY-44.9 |
| R3 terminal resume | Done on both. Mac: `open <script>.command` (Terminal, iTerm). Linux: `x-terminal-emulator -e <script>` → GNOME Terminal, exact cwd and argv, start ≤ 1 s. No config.json override needed. A GNOME-launched terminal lacks nvm-installed `claude`/`opencode` on PATH, so absolute agent paths are required (already in the builder). | Nothing |

## Setup notes

- The session-tiles disclaim fix (S2 prerequisite) was already committed and merged upstream (`c557058`, merge `51ca7d3`). Tagged locally as `v0.1.0` at `51ca7d3`; not pushed.
- The S1 ticket says the DJ Deck and Starship CSS lives in claude-dash `web/`. It doesn't: the skins exist only as Swift/Core Animation in session-tiles. S1 ported them to CSS.
- Tests that open Terminal/iTerm windows or raise consent prompts were not run unattended; they are one-command scripts for Arthur (each item's `ARTHUR.md` / `LATITUDE.md`).

## S1: Mac overlay panel in Tauri (SY-2)

**Status: criterion 2 MET on the quick check (2026-10-08). Criterion 1 mostly met (`run.sh check`, 2026-10-08): a tile click leaves the frontmost app frontmost, and the panel stays above other windows. One defect: clicking the title text activated the app. Spaces and full screen were waived by Arthur, who doesn't use Spaces.** With both skins animating, 5 tiles and the new chase, the panel processes cost **0.08%** (one 60 s sample, VALID: every animation probed running and advancing). Session Tiles on the same Mac: 0.65%. The render work sits in WindowServer, which was 47.5% with the panel and Session Tiles both up vs 45.7% with Session Tiles alone: a ~1.7-point difference on a loaded machine (load avg 16 → 7), so read it as "small", not as a measurement. The first-pass 7.99% (older build, `step-end` chase) no longer reproduces. See "Quick check" below.

**Premise correction.** claude-dash `web/` has no DJ Deck or Starship CSS; the skins exist only in Swift (session-tiles `Skins/DJDeckSkin.swift`, `StarshipSkin.swift`, `LayerEffects.swift`). Both were ported to CSS (`ui/skins.css`) with the same colours, periods, lows, easing and wall-clock phase alignment. Fidelity changes after review (unmeasured):
- one blur mapping (CSS blur = 2 × shadowRadius) for pad, LED and station glows;
- DJ pads brighten on hover (+0.15) and press (+0.35);
- still-mode chase segments at 0.3;
- Starship outline as a stroke-only chamfered SVG path.

### Approach and versions

- **tauri-nspanel 2.1.0** (crates.io) on tauri 2.12.1 (`macos-private-api`, `custom-protocol`), tauri-build 2.7.1, tauri-runtime-wry 2.12.1, wry 0.57.0, tao 0.37.1. objc2 0.6.5 / objc2-app-kit 0.3.2 / objc2-foundation 0.3.2 / block2 0.6.2, used only for instrumentation and placement, not for panel behaviour. Rust 1.98, `cargo build --release`.
- Panel built with `PanelBuilder` + `tauri_panel!`:
  - `style_mask(titled | resizable | nonactivatingPanel | fullSizeContentView)`;
  - level `Custom(NSFloatingWindowLevel = 3)`;
  - `canJoinAllSpaces | fullScreenAuxiliary | stationary`;
  - `no_activate(true)`, `movable_by_window_background(true)`;
  - frame autosave; default position 20 pt in from the top-right of `visibleFrame`, as in Swift.

**What didn't work or needed care:**
- `PanelLevel::Floating` in tauri-nspanel 2.1.0 is 4, not `NSFloatingWindowLevel` (3): use `Custom(3)`.
- `add_style_mask` keeps Tauri's Closable|Miniaturizable bits; `style_mask(...)` replaces the mask exactly.
- The `tauri_panel!` macro emits `use` lines that clash with the caller's imports: put it in its own module.
- **Tauri activation trap:** tao's `launched()` applies the Regular policy and calls `activateIgnoringOtherApps(true)` (Tauri's default) *before* `setup` runs, so setting Accessory in `setup` is too late.
  - Fix: `Builder::activate_ignoring_other_apps(false)`, `.build(ctx)`, `app.set_activation_policy(Accessory)`, then `app.run(...)`.
  - The fix is unmeasured: the first-pass rows ran with the old order.
- A non-activating panel usually isn't key, so key presses don't reach the page. Skins are cycled by clicking the title instead.

### Criterion 1: non-activating, on top, every Space

- **Shown by readback** (first pass, old build; live output not kept): the properties checked match session-tiles' FloatingPanel: styleMask 0x8089, collectionBehavior 0x111, level 3, isFloatingPanel, becomesKeyOnlyIfNeeded, hidesOnDeactivate=false, canBecomeMain=false, policy Accessory. The window server put it at layer 3, as for Session Tiles, and frontmost was unchanged at launch.
- **Not compared:** worksWhenModal, hasShadow, the vibrancy material, autosave across relaunches, drag feel.
- **The styleMask readback alone doesn't prove non-activation**; only the click test does. The tao launch activation is exactly what a readback misses.
- **Now automated for Arthur:** `run.sh check`. The app logs activation, resign, key, occlusion and Space changes. After each Space change `wininfo` reads the on-screen window list (no titles, no Screen Recording), checking that the panel is on screen and at least at the front window's layer, and listing overlapping windows.
- `verdict.py` gives **FAIL** for any of:
  - the app active after show or after 3 s;
  - any app-activated event;
  - the app active at a tile click;
  - the panel occluded, off screen, covered or below the front window on a Space check.
- It gives **INCOMPLETE** for any of:
  - no click made while the app was inactive;
  - fewer than 2 Space checks;
  - no full-screen check (required).

### Criterion 1: Arthur's `run.sh check` (2026-10-08)

Verdict script: FAIL, on one event; the Space and full-screen CHECK lines are waived (Arthur doesn't use Spaces). Log: `target/s1.log` (not kept).

| Step | Result |
|---|---|
| Tile click (t = 12.8 s) | Panel became key; **frontmost stayed Terminal** (menu bar unchanged). Pass. (Step 1 used Terminal rather than Finder as the other app; same test.) |
| Overlap probe (Finder dragged over it) | Panel at layer 3, 0 occluders, 10 windows under it. Pass; Arthur saw it stay on top. |
| **Title-text click (t = 53.2 s, skin cycle)** | **`didActivateApplication` for S1 itself: frontmost became S1Overlay for ~1.9 s** until Arthur clicked back to Terminal. Fail. |
| Spaces, full screen | Not exercised; waived. |

- The title text sits in the native title-bar strip (`Titled` + `FullSizeContentView`, style mask 0x8089, the same as Session Tiles' FloatingPanel). A mouse-down in the title-bar area evidently activates the app even on a non-activating panel; a click in the content area (the tile) does not.
- Phase 3 must fix this: make the title strip content rather than title bar (no `Titled` in the mask, or a title-bar height of 0 with the strip drawn in the page), or handle the mouse-down in the title-bar view without activation. Then repeat the title click. Whether Session Tiles behaves the same was not checked.

### Criterion 2: quick check (2026-10-08, current build, single 60 s samples)

`./run.sh build && python3 measure.py skin both --reps 1 && python3 measure.py pid SessionTiles <pid> --reps 1`, screen unlocked, Session Tiles running for both rows.

| Row | Panel / app total | Breakdown | WindowServer (separate) | Load avg at start | Gate |
|---|---|---|---|---|---|
| **Both skins, new chase, 5 tiles** | **0.08%** | app 0.00, GPU 0.05, WebContent 0.03, Networking 0.00 | 47.46% | 16.3 | VALID (3 probes, all animations running and advancing) |
| Session Tiles (own skin and tiles) | 0.65% | | 45.73% | 7.0 | VALID (animations not probeable) |

- The panel's own processes are far under the 3% target and under Session Tiles.
- WindowServer is the open question: ~1.7 points more with the panel up, but parallel builds from phase 1 agents were running and the load fell during the run. A quiet-machine `blank` vs `both` pair would size it; not needed for the criterion as written (app + WebKit helpers).
- The full 40-minute suite (`measure-all.sh`) was not run; Arthur asked for the quick check instead.

### Criterion 2: idle CPU (first pass, single 60 s samples, older build)

| Row (5 tiles: 2 waiting, 2 busy, 1 idle) | Animations | Panel total (app + WebKit helpers) | WindowServer (separate) | Load avg |
|---|---|---|---|---|
| blank page | 0 | 0.07% | 34.5% | 106 |
| DJ Deck | 11 | 0.08% | 43.7% | 18.7 |
| Starship, `step-end` chase | 27 | **6.52%** (app 1.60, GPU 2.05, WebContent 2.88) | 37.4% | 10.9 |
| **Both skins, `step-end` chase** | 38 | **7.99%** (app 1.88, GPU 2.10, WebContent 4.01) | 40.3% | 22.3 |
| Starship ramp chase / no chase / steps | | INVALID (screen locked) | | |

Method: CPU% = Δ(user+sys) over 60 s ÷ wall × 100 (100% = one core), app pid plus the WebKit XPC helpers it is responsible for.
- **WindowServer is excluded from the totals.** Core Animation's render work for the panel lands there, so the totals understate the full cost. The blank and DJ Deck WindowServer numbers aren't comparable (load average 106 vs 18.7; background load was an endpoint security extension at ~180% plus parallel rustc builds from other agents).
- **Cause: a hypothesis, not established.** The leading guess is that Starship's LED chase uses `step-end` keyframes, which WebKit may run on the main thread. But Starship also differs from DJ Deck in other ways:
  - 27 vs 11 animations;
  - clip-path chamfered edges;
  - blinking text;
  - a `filter: drop-shadow` on `.glow`;
  - more composited layers.

  The runs that would separate these (ramp, no chase, explicit steps) were all invalid. No conclusion about simplifying the skins or rethinking the panel follows from the data yet.
- **No proven rule about box-shadow.** The DJ Deck CUE LED blinks with a box-shadow and measured 0.08%.
- **Options if the pending rows also miss:**
  - simplify Starship (fewer simultaneous loops, opacity/transform only, no filter on animated nodes, no step timing);
  - pause animations while the panel is occluded or nothing is waiting/busy;
  - render tiles natively (CALayer via objc2).

  Pick after the discriminating rows.

**Provenance.**
- The valid rows came from an older measure.py and build:
  - terminal-launched, so attribution went through the terminal's responsible pid;
  - validity checked only at t = 3 and 9 s, before the 15–75 s window;
  - the step-end chase in use; the old style mask; tao still activating at launch.
- The 6.52% row can't be reproduced exactly from the committed code (`--opts steps` is the nearest).
- Raw outputs: `spikes/s1-mac-overlay/results/2026-10-07-first-pass/`.
- Screen lock from 15:41:48. It was still locked at the end of the unattended run.

**Machine.** i9-9980HK, 16 logical CPUs, 32 GB; macOS 26.7.1 (25G241), WebKit 21624.5.1.11.3. Display 1792 pt wide (scaled, 3584×2240 backing), **60 Hz**. On a 120 Hz ProMotion Mac, per-frame main-thread cost of any non-composited animation could double.

### Pending rows and their gate

`spikes/s1-mac-overlay/measure-all.sh`: ~40 min, unattended, screen unlocked.

**Rows:**
- blank, DJ Deck, Starship;
- Starship `steps`, Starship `nochase`;
- **both skins with the new chase** (decides criterion 2);
- both `steps`;
- DJ Deck still, Starship still;
- then the Session Tiles baseline on its own, WindowServer sampled. Session Tiles must be running; the script exits 4 if not.

**Method:**
- 3 reps per row, median and min–max, load average per rep;
- each rep is a 15 s warm-up then a 60 s sample;
- the app is launched with `open -n -g` (its own responsible process).

**Gate:** probes at the start, middle and end of each sample. Any failure marks the row INVALID and stops the suite (exit 3). Each probe requires:
- screen not locked;
- panel visible and occlusionVisible;
- on screen with no window over it;
- page visible;
- every animation running and advancing > 0.9 s/s (still/blank rows: zero animations).

Run from a clean checkout, `run.sh build` builds the app and the helper tools (verified). measure-all.sh stops on the first failure, always quits the panel (EXIT trap), and holds a `caffeinate -d -i` assertion.

Files: `spikes/s1-mac-overlay/` `src/main.rs`, `ui/{index.html,skins.css,app.js}`, `run.sh` (build, launch, `check`, `stop`), `verdict.py`, `measure.py`, `measure-all.sh`, `tools/{respkids.c,wininfo.swift,snap.swift}`, `ARTHUR.md`, `results/`.

## S2: TCC consent with the claude-open sidecar (SY-3)

**Status.** Done 2026-10-08 with Arthur's run (results below). The disclaimed sidecar works: the consent goes to the app, one Allow covers both Claude instances, and a rebuild under the same identity doesn't prompt again. The signed build's prompt named Switchyard S2 (Arthur; full text not captured). The signed builds and the identity exist only in the agent worktree (`.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/`, gitignored parts). From a fresh checkout, `build-all.sh` rebuilds them (~20 min, new identity).

### Setup

- macOS 26.7.1 (25G241), x86_64. Rust 1.98.0 (Homebrew). tauri-cli 2.12.1 (npm), tauri 2.12.1, tauri-build 2.7.1, tauri-plugin-shell 2.4.0. Swift 6.3.3. OpenSSL 3.6.5. apple-codesign (`rcodesign`) 0.29.0.
- claude-open from session-tiles tag `v0.1.0` (51ca7d3, includes c557058): `git archive v0.1.0 | tar -x`, `swift build -c release --product ClaudeOpen`; session-tiles tree untouched. **The exported copy's `Sources/ClaudeOpen/Info.plist` is patched first**: at the tag it carries Session Tiles' identity (`com.arthurcarroll.SessionTiles.claude-open`, `claude-open`, a Session Tiles usage string), identical to the installed SessionTiles.app's claude-open that ccsessiond uses daily, and it is linked into `__TEXT,__info_plist` and bound into the signature. Patched: `com.artcar12.switchyard.s2spike.claude-open`, "Switchyard S2 Open", a spike usage string.
- Spike app: Tauri 2, productName **Switchyard S2**, identifier **`com.artcar12.switchyard.s2spike`** (deliberately not the real identifier, so the spike's Automation record never attaches to the real app).
- `externalBin: ["binaries/claude-open"]`; `NSAppleEventsUsageDescription` "Switchyard S2 opens each Claude session in the Claude account that owns it."; entitlement `com.apple.security.automation.apple-events`; `hardenedRuntime: true`.
- Sidecar spawned with `ShellExt::sidecar("claude-open")` + `.env("CLAUDE_OPEN_DISCLAIMED","1")`, except in the fallback ops.
- Batch mode `switchyard-s2 --s2 [--log F] [--step S] ops…`: one JSON row per op, tagged by build (A/B/dev) and step, with argv, env flag, exit code, elapsed, claude-open's output and `processes`.
- Non-prompting probes: `info` (responsible pid via the private `responsibility_get_pid_responsible_for_pid`); `probe` (`AEDeterminePermissionToAutomateTarget(pid,'GURL','GURL', askUserIfNeeded=false)` per Claude main pid); `processes` on every sidecar row (the sidecar's responsible process and each child it spawns, re-sampled every 1 ms for 300 ms, then every 50 ms).

### Tauri bundling

Measured: `tauri build --bundles app` copies the sidecar to `Contents/MacOS/claude-open` byte-identical; with `signingIdentity: null` nothing is signed.

Read from source, not measured (`bundle/macos/app.rs`, `sign.rs`, `tauri-macos-sign/keychain.rs`): externalBin targets are signed as executables with the same entitlements and `--options runtime` as the main binary; an identity is passed as `codesign -s <identity>`; the `APPLE_CERTIFICATE` path creates a temp keychain and runs `security list-keychain -d user -s …` (changes the user search list).

### Signing: stable self-signed identity

**codesign: stopped.** Identity created in a dedicated keychain file (`setup-signing.sh`: `openssl req -x509`, CN "Switchyard S2 Local Signing", EKU codeSigning; `security create-keychain`/`import`/`set-key-partition-list` on that file only). Search list and default keychain snapshotted before and after: unchanged.

```
$ security find-identity -p codesigning signing/s2-signing.keychain-db
  DEC9D6F4… "Switchyard S2 Local Signing" (CSSMERR_TP_NOT_TRUSTED)   0 valid
$ codesign --force --keychain signing/s2-signing.keychain-db --sign DEC9D6F40F3D1EF309887045103EAD5E846BBE2A --options runtime --timestamp=none claude-open
DEC9D6F40F3D1EF309887045103EAD5E846BBE2A: no identity found
```

Fixing that needs a trust or search-list change (off limits); which of the two codesign needs wasn't isolated.

**Used instead: rcodesign with the PEM key, no keychain** (`sign-bundle.sh`): hardened runtime and the apple-events entitlement applied to the main executable and, **scoped explicitly**, to `Contents/MacOS/claude-open`. Unscoped settings alone did not reach the nested Mach-O (first signing left the sidecar at `flags=0x0(none)`, no entitlements; caught in review). The sidecar's signing identifier matches its patched plist id, `com.artcar12.switchyard.s2spike.claude-open`; the installed Session Tiles claude-open is `com.arthurcarroll.SessionTiles.claude-open` (ad-hoc, DR `cdhash H"499b6a81…"`). They differ in bundle id, signing identifier, name and signature (measured); how TCC keys a non-bundled client isn't (see below).

Verified on both builds, app and sidecar: `flags=0x10000(runtime)`, `com.apple.security.automation.apple-events`; `codesign --verify --deep --strict` valid.

| | build A | build B (same source, different `S2_BUILD_TAG`) |
|---|---|---|
| app DR | `identifier "com.artcar12.switchyard.s2spike" and certificate root = H"dec9d6f40f3d1ef309887045103ead5e846bbe2a"` | identical |
| app CDHash | `a09209bf…613c` | `e8427f0c…d0d3` |
| sidecar DR | `identifier "com.artcar12.switchyard.s2spike.claude-open" and certificate root = H"dec9d6…be2a"` | identical |
| sidecar CDHash | `e58b3343…0f5e` | **identical** |

On the current builds B satisfies A's DR explicitly, for app and sidecar (`codesign --verify -R '=<A's DR>'`). TCC stores the DR, so B should not prompt again; Arthur's run confirmed it doesn't. B tests an app rebuild only: the sidecar's CDHash is unchanged.

### Measured without any Apple Event (A and B, each via `open -n -W …app --args --s2 …`)

| op | A | B |
|---|---|---|
| `info` | parent launchd; **responsible = own `switchyard-s2`** | same |
| `probe` (Claude Work main pid) | **-1744** `errAEEventWouldRequireUserConsent` (not determined: an open will prompt) | -1744 |
| `usage` (env set) | exit 2; sidecar's responsible process = `switchyard-s2`; no child | same |
| `resolve` live work session | exit 0 → `Claude`, main pid, sessionPid (ppid walk) | same |
| `resolve` personal record | exit 0 → `Claude-personal`, pid null (Personal not running) | same |
| `resolve-dir` both data dirs | exit 0 | same |
| `resolve-fallback` ×5 (no env) | 5/5 exit 0, same routing; **a self-responsible claude-open child seen 5/5** | 5/5 |

With the env var the disclaim is skipped and the sidecar's responsible process is Switchyard S2; without it claude-open re-spawns and the child is its own responsible process. Only Claude Work was running here; Arthur's run covered routing to a running Personal instance.

### `tauri dev` (unsigned), measured from the agent shell

Unsigned binary; embedded `__info_plist` has `CFBundleName` and the usage string but no `CFBundleIdentifier`. The responsible process is whatever launched `tauri dev` (here the Claude Code CLI, where the probe returns allowed, which proves nothing). The disclaim re-spawn works under dev too. Expected from Terminal.app: a prompt naming the terminal, or none if the terminal already has Automation for Claude.

### What isn't proven yet

- The signed build's full prompt text (it named Switchyard S2; Allow led to delivery).
- How TCC keys a non-bundled client (signing identifier, embedded `CFBundleIdentifier`, or path). Neither of the spike sidecar's identities matches Session Tiles', so it can't land on that record by id.
- Which process TCC consulted: the re-spawn detector proves a self-responsible child existed, nothing more. The fallback client's consent state can't be probed on its behalf.

### Results of Arthur's run (2026-10-08, Terminal.app, both Claude instances running)

Three runs, logs under `results/run-20261008-*` in the agent worktree. In the first, at 11:51, the script stopped after A-work, because the file was edited while it ran. The full run started at 11:55. Claude Work runs with no `--user-data-dir` (the default dir), Personal with `--user-data-dir=…/Claude-personal`.

| check | result |
|---|---|
| A-work: probe before open; dialog? | First run: probe **-1744** for both instances. The open blocked 3.9 s, then delivered (`delivered: true`, exit 0). A dialog appeared and Allow was clicked. |
| A-work dialog wording | Full text not captured: the script stopped before the wording step. Arthur confirms the dialog named **"Switchyard S2"** as the app asking to control "Claude". |
| App named | **Switchyard S2** (Arthur). Consistent with the probes: after that Allow, the signed builds' own responsible process probes **0 (allowed)** for both instances, while a Terminal-responsible process still probes -1744. So the grant belongs to the Switchyard S2 identity, not Terminal. |
| A-work routing / visible | Full run: probe 0 for both instances. No dialog; open took 131 ms. `Claude`, pid = the Work main pid, `launched` false. The throwaway session showed with its window in front (f). The script logged "MISMATCH want=Claude/none" here: its expected-pid lookup still used the old Work match. The pid it got is the Work instance's, by the probe and resolve rows. |
| A-personal | Probe 0, no dialog, 110 ms, `Claude-personal`, pid = the Personal main pid, `launched` false, in front. **The one Allow covered both instances**: TCC keys the target by bundle id, and both instances share it. |
| B-work / B-personal | Probe 0. **No dialog: the rebuild (same DR, new app CDHash) didn't prompt again.** 134 / 116 ms, routed right, in front. |
| dev-pre | Responsible exe `/System/Applications/Utilities/Terminal.app/Contents/MacOS/Terminal` (parent node), `__CFBundleIdentifier` com.apple.Terminal; probe -1744 for both. |
| dev | **Separate dialog, naming Terminal**: `Terminal wants access to control "Claude". Allowing control will provide access to documents and data in "Claude", and perform actions within that app.` Buttons `Don't Allow` / `Allow`; no separate body text. Allow clicked after 135 s, then delivered, routed to Work. |
| Fallback (no `CLAUDE_OPEN_DISCLAIMED`) | Not needed: the disclaimed sidecar's prompt went to the app, and B didn't ask again. |

Left behind on Arthur's Mac (System Settings > Privacy & Security > Automation, his to remove): Switchyard S2 → Claude, and Terminal → Claude.

### Findings so far

1. **Spec §7 `setup-signing.sh` + Tauri signing conflicts with "never change security settings".** Options: (a) `tauri build` unsigned, then a post-build `rcodesign` step with a PEM key, scoping flags and entitlements to the sidecar explicitly (this spike; works, no keychain); (b) a one-time keychain search-list and/or trust change on Arthur's machine. Decision for Arthur.
2. **Sidecar identity.** Built as-is from `v0.1.0` with codesign's default identifier, Switchyard's sidecar would carry Session Tiles' identity in every field (bundle id, name, usage string), and a fallback Allow could rewrite Session Tiles' Automation record. Switchyard needs its own sidecar plist and identifier: a build-time patch (as here) or a session-tiles change (Arthur's call).
3. **`tauri dev` can't measure the release consent flow**: it inherits the launching terminal's responsibility.

## S3: Tauri on Ubuntu 24.04 GNOME Wayland (SY-4). Status: Latitude run done 2026-10-07

**Built:** a Tauri 2.12.1 app (`spikes/s3-linux/app`) with:
- a skins panel (`ui/skins.html`): **the real S1 CSS port** (`s1-skins.css`, `s1-app.js` copied unchanged) behind a small contract shim (`?skin=deck|starship|both`, `&anim=off` = S1 still mode). The earlier placeholder is `ui/skins-placeholder.html`, whose header holds the drop-in contract;
- a dashboard window (the claude-dash `web/` build on mock data);
- a tray with a menu and a waiting count;
- window probes: `--on-top`, `--pos`, `--window-test`, and tray items.

A page probe logs what the panel actually rendered: `data-skin`, `data-anim`, running CSS animations, and rAF calls per second. `cpu-all.sh` records the probe on every panel row and exits 3 on a mismatch, so a CPU row can't be mislabelled once the real S1 page is swapped in. The renderer choice (`scripts/renderer.sh`) applies to every run and is recorded in each result.

**Pre-flight (done, on Mac and Docker):**
- Mac `cargo build` is clean.
- ubuntu:24.04 Docker: release build passes (rustc 1.99.0, WebKitGTK 2.52.6). Only WebKitGTK and GTK3 are linked; appindicator is dlopened at runtime.
- Under Xvfb, with the real S1 page: both skins and the dashboard render (`results/docker/panel-deck.png`, `panel-starship.png`, `dashboard.png`); the probe reports OK for deck (11 running animations), starship (27) and static (0), matching the S1 counts.
- The probe flags a page that ignores the contract (`cpu-all-mismatch.txt`) and a stray rAF loop (`rafPerSec 61` with `--anim off` → MISMATCH).
- Software-rendered CPU, which doesn't count toward AC 2 because there is no GPU: the real deck skin is 250% of one core with the default renderer, static 0.73% (`cpu-summary.txt`). The placeholder measured 271–338% default vs about 107% with either fallback (`WEBKIT_DISABLE_DMABUF_RENDERER=1` or `WEBKIT_DISABLE_COMPOSITING_MODE=1`). The renderer choice matters.
- `setup.sh apt` installs more than spec §7 lists (pkg-config, curl, ca-certificates); a bare 24.04 failed without them. libxdo-dev isn't needed.
- With no window manager, `is_always_on_top` reads false right after `set_always_on_top(true)`, so the flag the window reports isn't evidence. AC 4 rests on Arthur's observation.

### Latitude run (2026-10-07, Arthur watching, agent driving)

Machine: Dell Latitude 5580, i7-7820HQ (4C/8T), Intel HD 630 + GeForce 940MX (hybrid), Ubuntu 24.04.4, kernel 7.0.0-34, GNOME Shell 46.0 on Wayland, WebKitGTK 2.52.6, libayatana-appindicator3 0.5.93, gnome-shell-extension-appindicator 58 enabled (Ubuntu default), Rust 1.99.0, Tauri 2.12.1, muda 0.20.0. Full list: `handback/results/env.txt`. Setup: `setup.sh apt` (sudo, by Arthur), `setup.sh rust`, first release build 2 min 10 s.

| AC | Result |
|---|---|
| 1. Both skins + dashboard render, screenshots | **Yes, default renderer** (no fallback needed). `handback/screenshots/panel-deck.png`, `panel-starship.png`, `dashboard-home.png`, `dashboard-project.png`, plus `panel-skin-menu.png`. Arthur: dashboard navigation and Ctrl+K search work, no breakage seen. One defect seen in the shots: S1's 0.5 px scanline gradient renders as uneven horizontal bands in the DJ Deck background at scale 1.0 (also in the Docker shots). |
| 2. Idle CPU over 60 s | Table below. Every panel row's probe reads OK. |
| 3. Tray appears | **Yes, nothing extra needed** (Ubuntu's AppIndicator extension is on by default). Arthur saw a "2" label beside the icon that became "3" after "Waiting count +1"; the menu works, including Quit. `handback/screenshots/tray-menu.png`. In that capture (a later run) no number is visible beside the icon; not investigated. |
| 4. Window behaviour | Native Wayland: **move no, resize yes, always-on-top no, centre no.** XWayland (`GDK_BACKEND=x11`): **all four yes.** Arthur's eyes; logs `wintest-20261007-222209.log`, `wintest-x11-20261007-222344.log`. |

**Idle CPU** (`cpu-all.sh`, default renderer, app + WebKit helpers, 60 s each, `handback/results/cpu-summary.txt`; the panel's control strip, below, was in place but static):

| Scenario | % of one core | % of machine (8 threads) | Probe |
|---|---|---|---|
| deck (DJ Deck, animated) | 17.11 | 2.14 | OK, 11 CSS animations |
| starship (animated) | 22.27 | 2.78 | OK, 27 |
| static (deck, still mode) | 0.23 | 0.03 | OK, 0 |
| dashboard | 0.57 | 0.07 | – |
| both (deck + dashboard + tray) | 20.96 | 2.62 | OK, 11 |

Starship splits 12.2% WebKitWebProcess, 10.1% the app's UI process (compositing), 0% network process. GNOME Shell's own share isn't counted.

**Renderer check** (deck, animated, 60 s, same build): default 17.11% (web 8.66 + UI 8.45); `WEBKIT_DISABLE_DMABUF_RENDERER=1` 56.56% (web 51.64 + UI 4.92); `WEBKIT_DISABLE_COMPOSITING_MODE=1` 56.59%. Both fallbacks paint on the CPU in the web process at about 3.3× the cost, so the default renderer's 17% is the floor: no renderer flag reduces it. Display 60 Hz.

**Window-behaviour detail.** On native Wayland every getter is useless as evidence: `outer_position` stays (0,0) through three `set_position` calls, and `is_always_on_top` reads false after `set_always_on_top(true)`. Under XWayland the positions are reported (move 1 landed at 66,40, not 40,40, so 26 px off in x), and `is_always_on_top` still reads false while the panel visibly stayed on top. The flag is not evidence on either backend.

**Added during the run (Arthur's request):** session-tiles' bottom control strip (`ui/strip.css`, `ui/strip.js`): show all, pinned and dormant switches, status knob, standby slider, an ANIM switch and a skin button. The skin button pops a native GTK menu (`popup_menu_at`) listing the 7 session-tiles skins, with the 5 unported ones greyed out. Spec §2/§5 and SY-8 now carry it.
- Works repeatedly (Arthur: opened both times, switched each time).
- **Trap:** muda's GTK popup runs a nested main loop until the menu closes. Called from inside WebKit's `notify::title` handler, it never returned (no "closed" log line, later clicks dead). Called from a worker thread, which tauri hands to the event loop as for a JS `menu.popup()`, it opens and closes cleanly.
- **Offset:** the position is taken relative to the GTK toplevel, which under GNOME's client-side decorations includes the shadow and title bar. The menu opened about 26 px left and 60 px above the requested point, overlapping the button. Compensate, or use an undecorated panel.
- ANIM switch: off is S1's still mode (the 0.23% row). Arthur confirmed it works.

**Tooling added:** `scripts/autoshot.sh` takes window shots with `gnome-screenshot -w`. It is allowed through GNOME Shell's screenshot interface with no prompt (`sudo apt install gnome-screenshot`). `--dash-route` opens a dashboard page directly. `crop_png.py --box` crops a rectangle.

Files: `spikes/s3-linux/` `app/`, `ui/skins.html`, `ui/strip.{css,js}`, `scripts/{setup,run,renderer,shots,autoshot,cpu-all,docker-verify}.sh`, `scripts/{cpu60,crop_png}.py`, `LATITUDE.md`, `results/docker/`, `handback/`.

## R1: opencode and agy session storage (SY-5)

Versions: opencode 1.18.32, agy 1.3.1; macOS 26.7.1 Intel, 2026-10-07. Linux not inspected.
- Details: `spikes/r1-formats/opencode.md` and `agy.md`, each ending in "Known gaps (phase 5 must handle)".
- Fixtures: `fixtures/opencode/` (12) and `fixtures/agy/` (4), each with expected results.
- `tools/check_status.py` is a reference implementation of the status rules: **42/42 cases pass**.

Revised twice after fresh-context reviews. Round 1 found the first opencode waiting heuristic unusable; round 2 found the user-shell and parallel-tool cases and misread runtime evidence.

### Result

**opencode**: one SQLite DB, `~/.local/share/opencode/opencode.db`. No live file, but status is readable from storage.
- **Bash permission wait (exact for model-issued bash):** a `running` bash part with no `state.metadata` is waiting. opencode writes `metadata.output` the moment the command starts executing.
- **User shell is the exception.** A user-typed `!cmd` has this shape:
  - a synthetic marker parent message;
  - no `step-start`, zero tokens;
  - `metadata` appears only with the first output chunk.

  That shape is **busy, never waiting**. Of 12 real running→metadata gaps over 1 s, 11 were permission waits and 1 was a user shell.
- **Parallel tools:** several parts can run at once (99 real messages overlap). Waiting is "any running part qualifies" (question > permission > busy), not "the last part".
- **Question (exact):** a `running` `question` part, or `plan_exit`. `plan_exit` is unobserved.
- **Other tools (read, write, grep, MCP…):** storage can't tell a permission wait from execution. Only the shared log can: `message=asking id=per_…`, 3–6 ms after `time.start`.
- **Crashes:** a crashed turn stays incomplete forever, even after `opencode -s`. Stale guard: the turn is dead if `message.time.created < proc_start − 2 s`.

**agy** (`~/.gemini/antigravity-cli/`):
- **Live:** the first process to open a conversation holds a flock on `presence/<uuid>.lock`. A second instance never takes it, so `live()` also matches argv `--conversation=<uuid>`.
- **Waiting:** a step with `status = 9`.
- **Busy / background shell:** `conversation_summaries.db` `status` and `not_fully_idle`.
- **After `kill -9`:** RUNNING/WAITING are left behind; reopening turns the waiting step CANCELED within 10 s.
- **Stale guard:** same 2 s rule on step creation time (`steps.metadata` field 1).

**Resume**, tested by hand in the session's cwd under a pty and after a `kill -9`:
- opencode: `opencode -s <ses_id>` in `session.directory`.
- agy: `agy --conversation=<uuid>` in `workspace_uris[0]`.

Compare all paths after `realpath`.

### SessionProvider methods per tool

| method | Claude Code (reference) | opencode | agy |
|---|---|---|---|
| `live()` | `~/.claude/sessions/<pid>.json` | **Meaningful, synthesized**: process table (argv, cwd, start time) + last message and all its running parts. Bash and question waiting exact; user shell = busy; other tools need the optional log tail. Process→session mapping by cwd (realpath) + recency; stale guard. Exact for all tools only with `--port` (localhost HTTP). | **Meaningful**: lock holder or a process with `--conversation=<uuid>`. waiting = step status 9; busy = summary RUNNING or an active step; shell = IDLE with `not_fully_idle=1`; stale guard. |
| `index(since)` | transcripts + desktop records | **Meaningful**: diff `event_sequence(aggregate_id, seq)`. Deletion = `session` row absent (no FK, no delete event; tested with `opencode session delete`). Not `event.rowid`, not `evt_` ids. | **Meaningful**: `last_modified_time >= cursor` as text, deduped. `0001-01-01` sentinel rows only on a full read. |
| `prose(id)` | transcript JSONL | **Meaningful**: `message` + `part` rows (skip `synthetic` text). | **Meaningful**: `transcript.jsonl` (ignore its stale `status`). |
| `owner(of)` | routing to a desktop instance | Not meaningful for routing; the pid folds into `live()`. | Same; the lock holder's pid folds into `live()`. |
| `resume_cmd(s)` | `claude --resume <id>` | `opencode -s <id>` in `session.directory` (resumed model unproven). | `agy --conversation=<uuid>` in `workspace_uris[0]` (settings default model unless `--model`). |
| statuses | waiting, busy, idle, error, unknown, dormant, archived | waiting, busy, idle (completed, ended, interrupted, rejected, stopped), error (`APIError`/`UnknownError` with statusCode and message; no reset time), archived, unknown (ambiguous mapping). | waiting, busy (incl. shell), idle. **error: no evidence.** No dormant/archived. |

**Trait verdict:** the trait stays as written.
- `owner()` folds into `live()` for both TUI providers.
- `live()` needs the engine's process snapshot with start times.
- agy also needs an open-files lookup or a flock probe.
- opencode can optionally use the log tail.

### Decision for Arthur: opencode "waiting" for non-bash tools

Execution times, with permission waits removed (log covers every tool part since 2026-06-16: 24 permission asks, 3 question asks):

| tool | p90 | max |
|---|---|---|
| read | 0.1 s | 21.3 s (upper bound) |
| grep | 0.2 s | 2.0 s |
| glob | 0.5 s | 16.5 s |
| write | 0.2 s | 4.3 s |
| webfetch | 9.0 s | 9.7 s |
| MCP `gemini_ask` | — | 68 s |
| task | — | 1739 s |
| bash | — | 485 s |

A "running ≥ 2 s → waiting" heuristic would have produced about 30 false waits among roughly 1,000 un-asked non-bash calls.

- **(a) Recommended: storage + log.** Bash and question are exact from storage; task is assumed exact (never seen asking). Other tools show waiting only when the log has an `asking` line.
  - Residual error: after approval a non-bash tool still shows waiting until it finishes (≤ 2 s grep, ≤ 4.3 s write, ≤ 21 s read).
  - With the log unreadable, non-bash prompts show busy (13 of 27 asks were non-bash).
- **(b) `--port N`:** exact for all tools, but only if opencode is always started with that flag, and it's a localhost HTTP call (conflicts with §3 "no network calls of its own").
- **(c) busy only:** never show waiting for opencode.

### Spec gaps (not filed)

1. `trait Platform` needs `open_files(pid)` (or a flock probe) and process start times.
2. **Reading another tool's SQLite:**
   - opencode always keeps its `-wal`, so `mode=ro` in place is safe.
   - agy deletes `-wal` on exit, so read a **private copy** (agy.md §6):
     1. Use a fresh temp dir.
     2. Stat `X.db` and `X.db-wal`.
     3. Copy `X.db` then `X.db-wal`, never `-shm`.
     4. Stat again; retry up to 3 times on any change or on `SQLITE_CORRUPT`/`NOTADB`, else keep the previous state.

     The torn-copy case is reasoned, not reproduced.
3. Summary runs (`opencode run`, `agy -p`) land in the same stores: filter by the private cwd (realpath).
4. Process matching must exclude non-session subcommands (opencode `serve`, `web`, `attach`, `acp`, `mcp`, `models`…; agy `models`, `mcp`, `remote-control`, `mic-serve`, `agentapi`, `update`…) and the delegation wrapper's `opencode-mcp-server` processes.
5. opencode writes `<repo>/.git/opencode` (the project id) into user repos.

### Throwaway data left in Arthur's stores

**opencode** (`opencode session delete <id>`):
- `ses_ee8332ecbffeu076APcF1p0Qhk`
- `ses_ee8304b82ffe39Sb6vC6Dx6VYD`
- `ses_ee817ff91ffeDr81j8xSEQWcs4`
- `ses_ee82371d3ffec3lvOngDfAeHEq` (+ child `ses_ee82335e5ffeRnKNOXpYdS0yPZ`)
- `ses_ee7fff2b7ffec3KUxgT7CMk3D0`
- `ses_ee7db46d0ffegweXRGIoJo7jTc`
- `ses_ee7d7af86ffe2iusIr0V2fxU6s`

Also left, with no CLI to remove them: two project rows and prompt-history entries.

**agy** (no delete command):
- conversations `556bfe30-006e-4e8c-aca8-3c06ee06f97e` and `cef676d6-88d7-4adc-a5c0-3535ebfcadc8`, each with:
  - `conversations/<id>.db*`
  - `brain/<id>/`
  - `presence/<id>.lock`
  - `annotations/<id>.pbtxt`
  - a summaries row
- entries in `cache/last_conversations.json` and `history.jsonl`
- **3 `trustedWorkspaces` entries in `settings.json`** (temp dirs)

## R2: Claude desktop on Linux (SY-6). Status: Latitude run done 2026-10-07

**Built:** `collect.py` (stdlib only, uploads nothing, scrubs its output). It collects:
- the `~/.config/Claude` layout and JSON key sets (no values or prompts);
- records at any depth, with the depth reported;
- the `~/.claude/sessions` live-file fields;
- `ps -ef --forest` limited to Claude lines, args scrubbed;
- the `claude://` handler.

`collect.py deeplink` sends `claude://claude.ai/epitaxy/<hostSessionId>` with `xdg-open`, detached, and records the opener's exit code, running/cold state, main-process counts, the record's `lastFocusedAt` change and Arthur's answer.

Comparison checklist: `COMPARE.md`, Mac column from ccsession + `mac-baseline/`, Linux column from `linux-snapshot/`. Section F lists the differences.

**Linux run** (Latitude, 22:49–22:55):
- Claude desktop 2.26454.2 `.deb` (no snap or Flatpak), bundled CLI 2.1.293.
- Ubuntu 24.04.5, GNOME on Wayland.
- Two desktop Code sessions open.
- Self-check found no username, hostname, home path, email or UUID; nothing redacted.

| Item | Mac | Linux |
|---|---|---|
| Data dir | `~/Library/Application Support/Claude*` (2 instances) | `~/.config/Claude` (1) |
| Records | `claude-code-sessions/<acct>/<org>/local_<uuid>.json`, depth 2 (286/286) | same, depth 2 (3/3); sessionId = file name 3/3; transcript found 3/3 |
| Record keys | — | 0 Linux-only keys; Mac-only keys are features unused in the 3 sessions |
| Live files | `~/.claude/sessions/<pid>.json` + `.key` (108 B) | same + `.key` (140 B, 0600, CLI session too) |
| Desktop `entrypoint` | `claude-desktop` 14/14 | `claude-desktop` 1/1; `hostSessionId` matches a record 1/1 |
| `procStart` | UTC asctime; matches `ps -o lstart` 15/15 | **`/proc/<pid>/stat` field 22** (starttime, clock ticks since boot, as a digit string), confirmed 3/3 for desktop and CLI (step 3). `btime + starttime/CLK_TCK` equals `ps -o lstart`. collect.py's "MISMATCH: 2" was its own parse failure |
| Main process | `…/MacOS/Claude`; `--user-data-dir` names the instance | `/usr/lib/claude-desktop/claude-desktop`, no `--user-data-dir` (helpers carry `--user-data-dir=~/.config/Claude`) |
| Owner chain | bundled `claude` → `Helpers/disclaimer` → main | bundled `<data dir>/claude-code/2.1.293/<hash>/claude` → main (one hop) |
| Helpers | renderer 7, gpu 1, utility 6 | zygote 3, gpu 1, utility 6, renderer 2; plus `cowork-linux-helper`, `chrome_crashpad_handler` |
| `claude://` handler | LaunchServices | `com.anthropic.Claude.desktop`, `Exec=claude-desktop %U` (xdg-mime and gio agree) |

**Port consequences (phase 2/4):**
- Data-dir discovery under `${XDG_CONFIG_HOME:-~/.config}/Claude`.
- **Linux liveness: `procStart` must equal `/proc/<pid>/stat` field 22 exactly** (string compare, no tolerance needed; this is what the CLI itself does). ccsession's asctime parse would drop every Linux live session as dead.
- Desktop main = argv[0] basename `claude-desktop` without `--type=`. A link-started main carries the `claude://` URL in its command line (confirmed). Its `/proc/<pid>/cmdline` read as one NUL-free string (Electron rewrites its process title), so match on the executable (`/proc/<pid>/exe`), not on argv splitting.
- No `--user-data-dir` = the default dir.
- Open on Linux is `xdg-open claude://…`, no sidecar.

**Open desktop sessions without a process:** in step 2, 1 of 2 open, idle desktop sessions had no live `claude` process. In step 3, a second session's process started when Arthur opened it. On Linux an open desktop session may have no live file until it is opened or used, so the Linux provider must not treat "no live file" as "closed" for desktop records. The Mac kept processes for all 13 idle sessions. Phase 2 should observe this further.

**Mac findings made along the way** (input to the phase 2 port):
- `postTurnSummary` has `needs_action`; ccsession reads `needs_user`, which no current record has.
- New `<pid>.<64hex>.key` files sit beside desktop live files (0600, 108 B; contents not read).
- Live files have new fields: `name`, `nameSource`, `nameSince`, `messagingSocketPath`, `peerFeatures`, `peerProtocol`, `pidDomain`, `version`, `updatedAt`, `bridgeSessionId`.
- An `archived-sessions.idx` file sits beside the records.
- 15 live files (entrypoint `claude-desktop` ×14, `sdk-cli` ×1); `procStart` matches `ps` 15/15. Owner chain: bundled `claude` → `Helpers/disclaimer` → `MacOS/Claude`.

| AC | Result |
|---|---|
| 1. Linux layout, every difference from the Mac format | **Done** (procStart format confirmed in step 3). Layout and record format match the Mac: path depth 2, file name, every key the reader uses, `entrypoint`, the `hostSessionId` join, transcript location. The differences are in the table above (`COMPARE.md` A–F). |
| 2. claude:// deep links route to the running app, exact command | **Done.** `xdg-open "claude://claude.ai/epitaxy/<HOST-SESSION-ID>"` (record `sessionId`), exit 0 in 0.0 s both runs.<br>**Running:** no new main; `lastFocusedAt` changed within 2 s, but the window wasn't raised. GNOME showed a notification chip, and clicking it opened Claude on the right session (likely Wayland focus-stealing prevention).<br>**Cold:** 0 → 1 main; Claude started and opened the session; `lastFocusedAt` changed after 10.0 s.<br>The terminal-resume fallback isn't needed for desktop sessions. |
| 3. `ps -ef --forest` snapshot saved | **Done:** `linux-snapshot/ps-ef-forest.txt` (plus `ps-tree.txt`) |

Files: `spikes/r2-linux-desktop/` `collect.py`, `COMPARE.md`, `LATITUDE.md`, `mac-baseline/`, `linux-snapshot/`, `test/`.

## R3: open the default terminal with a command in a cwd (SY-7)

**Verdict.** Both OSes pass. macOS: Terminal and iTerm. Linux (Latitude, 2026-10-07): every available launcher ran the script in GNOME Terminal with exact cwd and argv. v1 doesn't need a configurable terminal command in config.json.

### Approach (both OSes)

Switchyard never builds a shell string for the terminal. It writes a small self-deleting `/bin/sh` script that `cd`s to the session's cwd and `exec`s the resume argv, then hands the terminal one argument: the script path. This sidesteps each emulator's rules for `-e`/`-x`/`--` and cwd flags. The only escaping is POSIX single-quoting inside the script.

Generated script as tested (paths scrubbed). After review the builder was changed to delete the script only after a successful `cd`, and to wait for Return on a failed `cd` so the window doesn't vanish (see "Command builder"):

```sh
#!/bin/sh
# Switchyard resume script (generated; deletes itself when run)
rm -f -- "$0"
cd -- '<ROOT>/cwd it'\''s "q" $HOME `id` ü-日本 (x)' || { printf 'switchyard: cannot cd to %s\n' '<ROOT>/cwd it'\''s "q" $HOME `id` ü-日本 (x)'; exit 1; }
exec '<ROOT>/fake bin/fake agent' '<ROOT>/marker-default.txt' '--resume' '0f3c2a8e-1b2d-4c5e-9f00-123456789abc' 'arg with spaces' 'it'\''s' '$HOME' '*' 'ü 日本' '"dq"' '' '-p'
```

### macOS (tested 2026-10-07; macOS 26.7.1 Intel, Terminal 2.15, iTerm2 3.7.2; Ghostty not installed)

Default handlers (read-only NSWorkspace query, `handler.swift`):

| What | Handler |
|---|---|
| `.command` (UTI `com.apple.terminal.shell-script`) | **Terminal.app** |
| `public.unix-executable` | Terminal.app |
| `.sh` (`public.shell-script`) | iTerm.app |

No user overrides for these UTIs. A user changes the `.command` handler with Finder → Get Info → Open with → Change All, and `open` honours it.

Command Switchyard runs: `["/usr/bin/open", "<dir>/resume-<id>.command"]`.

Evidence caveat: the three runs below were made with an earlier revision of `mac-test.sh` (markers in `evidence-mac.txt`; the timings, window behaviour and self-delete observations are from the agent's run log and are not saved as artefacts). The handler table and versions were re-confirmed independently by the reviewer. The current `mac-test.sh` passes its windowless `direct` case (cwd ok, argv ok, y/y/y); its window cases haven't run since the fixes below.

Test inputs: cwd `cwd it's "q" $HOME \`id\` ü-日本 (x)`; the .command file in a directory with a space; args `--resume <uuid>`, `arg with spaces`, `it's`, `$HOME`, `*`, `ü 日本`, `"dq"`, an empty arg, `-p`. Full markers in `evidence-mac.txt`.

| Opener | Ran in | Agent started after | cwd | argv (11) | claude/opencode/agy on PATH | Window after exit | Script self-deleted |
|---|---|---|---|---|---|---|---|
| `open F.command` (default) | Terminal | 5 s | exact | exact | y/y/y (`claude --version` ran: 2.1.289) | stays (`[Process completed]`) | yes |
| `open -a iTerm F.command`, iTerm cold | iTerm | **~111 s** (a modal alert blocked it until dismissed; text unreadable without Screen Recording) | exact | exact | y/y/y | closes | yes |
| same, iTerm running | iTerm | 15 s | exact | exact | y/y/y | closes | yes |

- Both terminals run the file from the user's interactive login shell (`sh < -zsh < login < Terminal`; `… < iTermServer-3.7.2 < iTerm2`), so the user's PATH applies. Latency is mostly zsh startup: `zsh -l -i -c exit` takes 5.0–8.4 s on this Mac.
- The files carry `com.apple.provenance` but no `com.apple.quarantine`: no Gatekeeper prompt. Re-check on the signed build in phase 4.
- `open` returns 0 before anything runs. The self-delete gives a cheap "it started" signal.
- Optional, in `mac-test.sh`: explicit `-a Terminal`, `noexec` (mode 644, should fail), the iTerm cold-start dialog text, and `minenv` (probably identical to `default`, since `open` doesn't pass the caller's environment to the terminal). Not needed for the AC.
- Not tested: a cwd under `~/Documents` or `~/Desktop` (the terminal may need its own TCC folder permission there); terminals other than Terminal and iTerm registering for `.command`.

### Linux (tested 2026-10-07; Ubuntu 24.04.5, GNOME 46 Wayland, GNOME Terminal 3.52.0 / VTE 0.76.0, GLib 2.80.0)

Raw output: `spikes/r3-terminal/linux-result.txt`. Launchers present: `x-terminal-emulator` → `/usr/bin/gnome-terminal.wrapper` (Debian alternative), `gnome-terminal`, `gio`. Absent: `xdg-terminal-exec`, `ptyxis`, `kgx`, Flatpak. gsettings `default-applications.terminal exec` = `'x-terminal-emulator'`.

| Case | Command | Result | Start (s) | cwd | argv | claude/opencode/agy on PATH |
|---|---|---|---|---|---|---|
| `xte`, `xte-dir` | `xdg-terminal-exec …` | absent | | | | |
| `x-te` | `x-terminal-emulator -e SCRIPT` | ok | 1 | ok | ok | y/y/y |
| `x-te-argv` | `x-terminal-emulator -e AGENT ARGS…` | ok | 0 | ok | ok | y/y/y |
| `gt` | `gnome-terminal -- SCRIPT` | ok | 0 | ok | ok | y/y/y |
| `gt-argv` | `gnome-terminal --working-directory=CWD -- AGENT ARGS…` | ok | 0 | ok | ok | y/y/y |
| `gt-sessenv` | `systemd-run --user --collect -- gnome-terminal -- SCRIPT` | ok | 0 | ok | ok | **-/-/y** |
| `gio` | `gio launch X.desktop` (`Terminal=true`) | ok | 0 | ok | ok | y/y/y |
| `ptyxis`, `kgx` | | absent | | | | |

- Every case ran in GNOME Terminal; windows closed on their own after the fake agent exited; no dialogs (Arthur).
- The script path had no spaces (`$XDG_RUNTIME_DIR`), so whether the Debian wrapper shell-splits a lone `-e` argument is still untested. Switchyard's script path never contains spaces, so it doesn't matter.
- **`gt-sessenv` is the row that matters:** a terminal started from GNOME's session environment, as a GNOME-launched Switchyard would start it, has `agy` on PATH but **not `claude` or `opencode`** (both installed under nvm). This confirms spec §3 "Finding `claude`": resolve the absolute path in Switchyard (nvm locations, then `$SHELL -lc`), never rely on the terminal's PATH. The builder already puts the absolute path in argv[0].
- Spawn order for Linux stands as specified: `xdg-terminal-exec` if present (absent on stock 24.04), else `x-terminal-emulator -e SCRIPT`, else `gnome-terminal -- SCRIPT`.

### Command builder (spec-ready)

```
q(s)   = "'" + s.replace("'", "'\\''") + "'"         # POSIX single-quote; works on raw bytes
script = "#!/bin/sh\n"
       + "# Switchyard resume script (generated; deletes itself when run)\n"
       + "cd -- " + q(cwd) + " || { rm -f -- \"$0\"; printf 'switchyard: cannot cd to %s (press Return)\\n' " + q(cwd) + "; read _; exit 1; }\n"
       + "rm -f -- \"$0\"\n"
       + "exec " + join(" ", map(q, [abs_agent_path] + resume_args)) + "\n"
```

- Location: Mac `$TMPDIR/switchyard/resume-<session-id>.command`; Linux `$XDG_RUNTIME_DIR/switchyard/resume-<session-id>.sh`. Dir 0700, file 0700, O_EXCL with a counter on clash. Raw bytes (`OsStr`).
- Quote every word; reject NUL. Never `sh -c "<string>"`, never AppleScript `do script`.
- argv[0] is the absolute provider path (spec §3 "Finding claude").
- Spawn: macOS `["/usr/bin/open", script]`. Linux (tested), first on PATH: `xdg-terminal-exec script`, `x-terminal-emulator -e script`, `gnome-terminal -- script`. Measured start delays are 5 s (Terminal) to 15 s (iTerm warm) and ~111 s (iTerm cold, behind a dialog), so the script's existence is a progress signal, not a timeout: show "opening…" while it exists, never auto-retry (a retry could resume the same session twice), and only after ~2 min say "terminal hasn't started". Known blind spot: the script is gone once `exec` runs, so an agent that exits at once (bad id) looks like success.
- After the agent exits the window follows the terminal's preference (Terminal keeps it, iTerm closes it).

### config.json

- Mac: not needed; `open` honours the user's `.command` association.
- Linux: not needed; `x-terminal-emulator` follows the Debian alternative, which is how a user picks a terminal there.
- Optional (not built; spec is locked): a one-placeholder argv override, e.g. `"terminal": ["open","-a","iTerm","{script}"]`.

### Spec gaps found (listed, not changed)

- §3 doesn't say the script self-deletes, that argv[0] is absolute, or how to detect a terminal that never started.
- §6 R3's fallback says "Settings"; the ticket says config.json, which fits §2.
- First-run dialogs (the iTerm cold start) can delay a resume by minutes; phase 4's prompt-recording check should cover the terminal's own dialogs too.

Review fixes (fresh-context review): `mac-test.sh`/`linux-test.sh` compared against a cwd containing `//` (macOS `$TMPDIR` ends in `/`), which would have shown every row as cwd WRONG; fixed by normalising ROOT. The NO-RUN row crashed the table when the window-count helper was unavailable; fixed. Builder ordering changed as above.

Files: `spikes/r3-terminal/` `lib.sh` (builder, fake agent, checks), `mac-test.sh`, `linux-test.sh`, `handler.swift`, `wins.swift`, `evidence-mac.txt`, `ARTHUR.md`.

Left behind by the test: 1 Terminal window (`[Process completed]`); iTerm2 was started by the test and is still running.


## SY-35: "last used" from the last message (run 2026-10-13, Mac, Arthur clicking)

Watcher: `spikes/sy35-last-used/watch.py` polled every desktop record, live session file and transcript once a second and logged which timestamps moved (ids and times only). Arthur opened an old Code session (a `wastequip` worktree, last focused 10-01) without typing, waited, clicked away, then sent `say ok` in a new throwaway session (`claude-skills`).

### Opening an old session without a prompt (AC1)

| Field | Moved? |
|---|---|
| desktop record `lastFocusedAt` | yes, to the click (08:48:17) |
| live file appears: `pid`, `startedAt`, `status` idle, `statusUpdatedAt`, `updatedAt` | yes, all to 08:48:19 (the app starts a new process) |
| desktop record `lastActivityAt` | no |
| transcript: last entry of any kind | no |
| transcript: last real user message, last assistant message | no |

Clicking away moved only the other session's `lastFocusedAt`. So the reported bug is `statusUpdatedAt`: a live idle tile takes its standby clock from it (`liveSince` in `ui/src/panel/model.ts`: `status_since ?? last ?? started`), and opening resets it to now. Closed sessions (`last` = later of `lastActivityAt` and the transcript's last entry) were not moved by opening, in this run.

### Sending one prompt (AC2)

`lastActivityAt` moved at the send (08:48:45) and again at the reply's end (08:48:53); `latestUserFrameAt` and the transcript's last user message moved to the prompt (08:48:49); the transcript's last assistant message to the reply (08:48:52); `completedTurns` went to 1; the live file went busy then idle (`statusUpdatedAt` 08:48:49, 08:48:53); the transcript's last entry moved to a `system` entry after the reply (08:48:53).

### A field that moves only on a message (AC3)

**The transcript's last real message**: the later of the last real user prompt (not meta, sidechain, tool result or a `<…>` command/notification wrapper) and the last main-thread assistant message. Opening didn't touch it; sending moved it. It is cheap for both live and closed Claude Code sessions: the transcript scanner (`claude_code/transcript.rs`, incremental by byte offset) already classifies every entry and keeps the last user prompt's text (`last_user`), so keeping its timestamp, and the last assistant message's, is two `Option<i64>` fields on `Facts`. Desktop-only alternatives are worse: `latestUserFrameAt` exists only for desktop sessions (and only once a prompt was sent), and `lastActivityAt` also moves at a turn's end and is absent for terminal sessions.

### Recommendation (AC4)

- **New field** `last_message` (ms) on Claude Code session rows, from the scan above; serialised beside `last`.
- **STANDBY window**: an idle live tile and a dormant tile both age from `last_message`, falling back to today's values (`status_since`/`last`/`started`, `last`/`created`) only when the transcript has no message yet (a brand-new session). Busy, waiting and error tiles are unaffected (they show regardless of standby).
- **Tile clock**: busy, waiting and error keep `status_since` (time in the current status is what those show); idle and dormant show time since `last_message`.
- **Ordering**: tiles that sort by recency use `last_message` too, so opening an old session no longer moves it to the top.
- **Dashboard "last activity"**: switch to `last_message` for the same reason (a session opened and left idle isn't activity); keep `last` (any entry) for change detection and search re-indexing, which want any write.
- **opencode**: use the newest message's `time_created` from its store (the session row's `time_updated` also moves on title and metadata updates). **agy**: the newest user or model step's timestamp from its step log. Neither was clicked through in this run; check that opening them in their own UIs moves neither, when the follow-up lands.
- Default (change if wrong): a session with no message at all ages from its start, so a just-opened empty session shows for the standby window and then goes.

Follow-up: SY-39 implements this.

## SY-40: skin effects on one stepped JS ticker (measured 2026-10-13, Mac, agent shell)

What changed: every looping skin effect (blinks, chases, meters, flickers, needles) steps on one shared JS ticker (`ui/src/panel/effects.ts`) instead of running as a CSS animation; no `@keyframes` remain. The page changes only when an effect takes its next step: at most 12.5 change moments a second per skin (a UI test counts them over a minute). Measured in the dev preview (Chrome, mock data, a tile in every status, 5 s each), change moments / inline style writes per second: DJ Deck 6 / 44, Starship 10 / 96, Classic 0 / 0, Cyberpunk 12.4 / 110, Medieval Hall 7 / 28, Reactor 6.6 / 33, Retro Arcade 8.2 / 63; animations off 0 / 0.

Method: release bundles built with the dev identifier (`npm run tauri -- build --bundles app --config app/tauri.dev.conf.json`), before = 0a3fc7e (CSS animations), after = 6717503 (the ticker, before main's SY-39 merge, so only SY-40 differs). `python3 -I scripts/measure-skin-cpu.py '<bundle>' --skins dj_deck,starship,classic,cyberpunk,medieval_hall,reactor,retro_arcade`: `open -g -n`, 20 s settle, 60 s window, app plus WebKit helpers by responsible pid. `respkids` was compiled on its own (`clang -O2 tools/respkids.c -o target/tools/respkids` in `spikes/s1-mac-overlay`, the line `run.sh build` uses) rather than through the full spike build. The CLI wasn't built in this worktree, so the live tile count shows `?` (the real stores had 8-9 live sessions earlier in the day).

Full run, % of one core, total (app / WebKit = total - app). Machine busy: load average 4.4 rising to 21, WindowServer 19-77% (the screen in use); the screen was locked for the first skin only.

| Skin | Before (0a3fc7e) | After (6717503) | SY-30's run, 2026-10-12 (225251e) |
|---|---|---|---|
| DJ Deck | 4.39 (2.94 / 1.45) | 2.96 (2.68 / 0.28) | 6.60 (6.20 / 0.40) |
| Starship | 6.57 (3.94 / 2.63) | 4.09 (2.98 / 1.11) | not measured |
| Classic | 3.69 (2.46 / 1.23) | 3.21 (2.49 / 0.72) | 7.91 (6.89 / 1.02) |
| Cyberpunk | 3.06 (2.05 / 1.01) | 5.31 (2.68 / 2.63) | 2.09 (1.93 / 0.16) |
| Medieval Hall | 2.33 (1.81 / 0.52) | 5.29 (3.26 / 2.03) | 1.91 (1.91 / 0) |
| Reactor | 8.10 (4.75 / 3.35) | 4.87 (3.33 / 1.54) | 1.88 (1.88 / 0) |
| Retro Arcade | 7.34 (4.50 / 2.84) | 4.88 (2.95 / 1.93) | 2.11 (2.11 / 0) |

Interleaved rerun of the three skins with the most stepping (after, before, after, before), quieter (load 3-7, WindowServer 19-28%), but with the screen locked for all but the first two runs:

| Skin | After r1 | Before r1 | After r2 | Before r2 |
|---|---|---|---|---|
| Cyberpunk | 1.90 | 3.26 | 2.13 | 2.75 |
| Medieval Hall | 2.31 | 3.20 | 2.91 | 3.26 |
| Starship | 2.08 | 3.68 | 2.15 | 2.28 |

Findings:
- The app process (the engine) is most of the cost in every run: 1.8-4.8% of a core, moving with the machine's load, and the same with or without SY-40. Classic, which has no effects at all, measures 3.2-3.7%.
- The WebKit share is small on the Mac either way (macOS composites CSS opacity and transform animations off the main thread, so the old loops were already cheap here; SY-40's target is WebKitGTK, which painted every frame). In the busy run it fell in 4 skins and rose in Cyberpunk and Medieval Hall; in the quieter rerun the after builds were lower in all six pairs, but a locked screen lets WebKit throttle, so that rerun mostly measures the app.
- AC4 (<= 3% for every skin) is not proven: the busy run has five after-skins over 3%, mostly from the app process under load; the quiet rerun is under 3% but locked. A visible run on an idle machine, panel on screen, is in SY-12, with the Latitude check (target <= 5% of one core per skin, animations on), which is the measurement SY-40 exists for.
- Caveat, as SY-14: `open -g -n` launches in the background, so the panel may be occluded, which lets WebKit throttle; the script flags a locked screen but can't tell whether the panel was covered.

## P0: plugin runtime (SY-44.1; measured 2026-10-30, Mac, agent shell)

Design: Backlog doc-2 (then `docs/plugin-design.md`) §5 and §14. Code: `spikes/p0-runtime/`. Deno 2.9.8 (official release via `fetch-deno.sh`, sha256 `4b2f5edd…eb2c` for x86_64-apple-darwin), V8 15.0.245.2, TypeScript 6.0.3. Same Intel Mac as phase 0 (i9-9980HK, 8 cores, 16 threads). The machine was busy with other work throughout (load average 4.4 to 10.3 in the measured windows), so every CPU figure is under load; a quiet rerun and the Linux run are in SY-12. A fresh-context review of the first pass found that its plugins read files directly, which the design forbids, and that its live-tick figures were timer drift; everything below is from the corrected second pass.

### Method

Three stand-in plugins (`plugin.ts`) do today's idle work per call and nothing more, with no file access of their own: every listing, stat and read is a host-service call, as design §5 requires. The host services are batched the way a Rust host would offer them: `fs.list_stat` (a readdir plus stat walk of whole roots, one reply) and `fs.read_many` (several small files, one reply). A Claude-like plugin: `live` lists and reads 12 session files; `index` list-stats a tree sized like the real data (1,200 JSONL in 120 dirs and 500 desktop records; counts only were taken from the real dirs) and compares against the last walk. agy- and opencode-like plugins: `live` filters the process rows the host passes in; `index` list-stats 200 and 6 files. They don't do opencode's SQLite read on a matched process, so those two understate a little.

`harness.py` stands in for the engine and the host: JSON-RPC 2.0 NDJSON on stdio both ways, `live` every 500 ms and `index` every 2 s per plugin (`constants.rs`), host services answered in Python. After 10 s it takes the change in CPU time of every Deno process over 60 s (100% = one core; `ps` on macOS, `/proc` on Linux), their RSS at the end (one sample; shape A's sum counts the shared Deno binary pages three times), and its own CPU, which is the host-service work done in Python. Shape A: one `deno run --allow-read=<plugin folder>` process per plugin. Shape B: one Deno host (`--allow-read=<plugin folder> --unstable-worker-options`), each plugin in a Worker with `permissions: "none"`. Neither shape here runs `index` in a separate context from `live`, which §5 requires. For B that's a second Worker per plugin (about 10–15 MB each, judging by these runs); for A it's a second process per plugin, six in all (about 40–55 MB each), so A's real memory is roughly 250–330 MB against B's 90–125 MB, and A's CPU lead below was measured with half its processes. In B, one Python thread serves all three plugins' host calls in turn and the router parses every message, which inflates B's latencies (and maybe some of its CPU) relative to A. `run-all.sh` runs every case, the main four three times interleaved; `run-speed.sh` the corpus test.

### Idle CPU and memory

| Case (60 s, 3 rounds) | Deno, shape A | Deno, shape B | Python host stand-in | Deno RSS, A / B |
|---|---|---|---|---|
| `live` 500 ms, `index` 2 s (today's cadence) | 0.48, 0.62, 0.62% | 0.83, 0.87, 0.92% | 1.8–2.3% | 129–166 / 79–84 MB |
| `live` 500 ms, `index` only on a change (none happened) | 0.32, 0.33, 0.48% | 0.50, 0.67, 0.73% | 0.5–0.75% | 122–127 / 74–79 MB |

Round trips: `live` p50 0.5–0.8 ms (A), 1.1–2.4 ms (B); `index` p50 7–8 ms (A), 29–30 ms (B); maxima up to 55 ms under this load. The installed app's own process measured 2.0–2.6% in the same windows (engine plus Tauri main thread).

Against the budget (engine plus runtime within 2% of a core, design §14). On this busy machine the budget is missed outright: in the same windows the app process alone was 2.0–2.6%, so engine plus Deno was about 2.5–3.5%. The quiet-machine engine figure (1.0–1.4%, design §14) plus Deno measured under load gives 1.5–2.3%, mixing conditions. Today's engine already does the same walks for its built-in readers, so with plugins the host's file work stays roughly where it is; what isn't measured is the Rust host's extra cost of serializing the replies and running the pipes (about 1,800 entries every 2 s for Claude-sized data; the Python stand-in's 1.8–2.3% is a loose upper bound). And during the shadow phases (P3 to P5) the Rust readers, the host walk and Deno all run together, which can't fit the same budget. So: not shown to fit, not shown to miss on a quiet machine; the quiet-Mac rerun and Linux will narrow it, and only P2 can measure the Rust host. Indexing only on a change notification would take 0.15–0.4 points off Deno and most of the host's walk cost, but nothing in the code watches files today (FSEvents or inotify would be new host work, with its own cost).

### Cold start and size

Spawn to every `initialize` reply: A 1.5–1.9 s (three processes started together), B 0.66–0.74 s. An empty `DENO_DIR` (no transpile cache) changed nothing measurable. The `deno` binary is 98.8 MB (42.8 MB zipped; Linux zip 42.0 MB) against a 16.0 MB app today, so bundling Deno makes the app about 7 times larger (twice that for a universal Mac build). `denort`, the runtime `deno compile` uses, is 32.1 MB zipped, but whether it can load third-party TS plugins at run time wasn't tested.

### Permissions

Per-Worker permissions need the unstable flag: without `--unstable-worker-options`, Deno 2.9.8 stops with "Unstable API 'Worker.deno.permissions'. The `--unstable-worker-options` flag must be provided." A Worker with `permissions: "none"` still loads its own modules (the host loads them). `run-all.sh` records the flag error (`--shape B` without `--flag`) and the symlink probe below (`probe-symlink.sh`). Probes from a plugin, both shapes: its own data root, another plugin's root, a file outside every root, a symlink in its own root pointing outside, and `/etc/hosts` are all refused (`NotCapable`), because the plugin has no file permission at all. The first pass, which gave plugins read on their own root, showed why that matters: a symlink inside a granted root was readable, since Deno checks the path as given, not where it leads. So the design's rule stands as written: agent data only through host services, which canonicalize every path. Also seen once on the Mac, not in the raw results: with a root given through macOS's `/var` symlink, `FsFile.statSync` on a file opened through it is refused (checked against the real path), so anything the host grants must be canonicalized first.

### Speed corpus (AC #5)

`gen_corpus.py` writes the `claude_index_speed` corpus in the same shape (391.6 MB; the Rust test's is 392.2 MB because its temp path is longer, and paths appear five times a round). A Worker takes each transcript's row fields (title, cwd, turns, first and last time); it does less than Rust's full row (no project attribution from path mentions), so the comparison with Rust is a lower bound on the gap. "Skip" leaves the lines the reader never needs whole unparsed (a tool-result line, found by a string scan; the TS analogue of `pyjson::loads_wanted`). Through the host, every reply was read and encoded before the run, so those times are Deno's alone and leave out the file reads that Rust's time includes (with the lighter row work, that makes the comparison with Rust doubly a lower bound); meanwhile the main thread sends a `live` round trip through the host every 500 ms and a 256 KB prose tail every 2 s. Rust's best of 5 in the same run: 1.13 s.

| How the plugin gets the bytes | Plain `JSON.parse` | Skip | Peak RSS | Live round trip, max | Prose tail, max |
|---|---|---|---|---|---|
| Direct read (not allowed by the design; for comparison) | 1.57 s | 0.89 s | 192–215 MB (`/usr/bin/time` peak) | (no round trip) | 4.7 ms |
| Host service, file as a JSON-RPC string | 5.75 s | 4.50 s | 276–338 MB (`ps` every 200 ms) | 60–84 ms | 15 ms |
| Host service, header line plus raw bytes | 2.16 s | 1.20 s | 159–198 MB | 11–21 ms | 12 ms |

The 500 ms tick never fired more than 14 ms off its interval in any run (measured tick to tick, so timer drift doesn't add up). AC #5 holds on this machine for every row, but the JSON row's live round trip reached 84 ms of its 100 ms, and the binary rows rest on 8–13 ticks and 2–3 prose calls each, so a slower CPU (the Latitude) could cross it. File contents as JSON strings cost 2.7 times the binary frame (plain) and 3.75 times (skip), and live replies queue behind the 1 MB lines; P2 should carry bulk data as a binary frame (a header with a byte length, then the bytes, transferred to a Worker without a copy).

### Where this leaves the choice

- **Shape**: closer than either pass suggested. A (one process per plugin, two with `index` in its own context) needs no unstable Deno API and a crash loses one plugin; it measured about 0.3 points cheaper on CPU with half its processes, and would use roughly 250–330 MB against B's 90–125 MB. B (one host, Workers) starts about 1 s sooner and uses a third of the memory, at the price of `--unstable-worker-options` and one V8 for all plugins.
- **Budget**: missed on this busy machine in same-window terms, unknown on a quiet one; the Rust host's cost only P2 can measure; the shadow phases can't meet it.
- **Decided (Arthur, 2026-10-30)**: shape B; the 2% budget is judged on the quiet reruns, P2 only if B fits, shadow phases exempt (spec §12).
- **Mac only for now (Arthur, 2026-10-30)**: the Linux run moved to SY-44.9, deferred.
- **Pending**: the Linux run (Latitude, step 4 of `spikes/LATITUDE-SESSION.md`, now superseded by step 5 in SY-44.9) and a quiet-Mac rerun (SY-12). AC #3 (a shape logged in spec §12) and #6 (Linux) stay open.

### Mac rerun, 2026-11-02 (meant to be quiet; it wasn't)

`run-all.sh` with no builds or agents working (`mac-rerun-2026-11-02.jsonl`). Load was 1.87 at the start but 1.7–4.0 during the 60 s windows and 4.76 at the end, and the installed app's process measured 3.4–27% of a core in them (1.1% once the run was over), so something was driving the app during the run (the panel on screen, or the machine in use). Deno itself:

| Case (60 s, 3 rounds) | Deno, shape A | Deno, shape B | Deno RSS, A / B |
|---|---|---|---|
| `live` 500 ms, `index` 2 s | 0.52, 0.57, 0.55% | 0.82, 0.78, 0.75% | 126–146 / 76–81 MB |
| `live` 500 ms, `index` only on a change | 0.40, 0.38, 0.33% | 0.53, 0.67, 0.48% | 117–131 / 65–70 MB |

Cold start A 1.35–1.5 s, B 0.57–0.82 s; probes and the flag error unchanged. Deno's share matches the busy run (B 0.75–0.82% at today's cadence), so the runtime alone is well inside 2%, but engine plus runtime isn't measured in quiet terms yet: the app's figure in these windows is unusable. With the earlier quiet engine figure (1.0–1.4%), B comes to 1.75–2.2% at today's cadence and 1.5–2.1% indexing only on a change: on the line, not clearly inside. Gate not cleared; P2 waits on Arthur (SY-12).

## P2: plugin host idle budget (SY-44.3; measured 2026-11-02, Mac, agent shell)

Same Intel Mac as P0 (Jamf running as always). Code: `crates/core/examples/plugin_idle.rs` and `scripts/measure-plugin-idle.py`.

### Method

`plugin_idle` runs the real engine as the app does, without a window: this machine's config and agent data, live every 500 ms, index every 2 s. With the plugin, it copies `plugins/test/sy_test` to a temp folder, approves its hash, points it at 20 synthetic sessions and one live row, and loads it through the real host (one Deno process, the plugin in a Worker with permissions "none"). `--no-plugin` runs the engine alone. The script starts it, waits 15 s, then takes the change in `ps` CPU time of the engine and its Deno child over 60 s (100% is one core). Rounds alternate plugin and no plugin. It prints figures only.

### Result

| Case | Round | Engine | Deno | Total | RSS engine / Deno |
|---|---|---|---|---|---|
| sy_test | 1 | 2.01% | 0.70% | 2.71% | 117.5 / 74.8 MB |
| no plugin | 1 | 1.68% | | 1.68% | 113.3 MB |
| sy_test | 2 | 1.95% | 0.70% | 2.65% | 117.5 / 73.0 MB |
| no plugin | 2 | 1.66% | | 1.66% | 119.1 MB |
| sy_test | 3 | 1.90% | 0.68% | 2.58% | 127.5 / 73.1 MB |
| no plugin | 3 | 1.55% | | 1.55% | 122.7 MB |

Load average 2.14 at the start, 3.75 at the end (context only). A 10 s trial window had caught the engine at 10.3% while it was still priming (`sample` showed it idle after); the 15 s settle keeps that out.

### What it means

The 2% budget is missed: 2.58 to 2.71% with one plugin. The engine alone is 1.55 to 1.68%, already above P0's 1.0 to 1.4%, so most of the total is not the plugin. The plugin adds about 1.0 point: Deno 0.7% (P0's shape B measured 0.83 to 0.92% with three plugins) and 0.3% on the engine side (framing, the host services, merging rows). Index on change only, as P0 measured, would take about a third off Deno. Arthur's call before P3 (SY-12).

## P3: agy shadow idle (SY-44.4; measured 2026-11-03, Mac, agent shell)

Same Intel Mac (Jamf running as always). Code: `crates/core/examples/plugin_idle.rs --shadow` and `scripts/measure-plugin-idle.py --shadow`.

### Method

As P2, but `--shadow` loads the first-party plugins as the app does (agy in shadow state) and runs the continuous shadow beside the Rust agy reader on this machine's agy data, at the engine's cadence (live every 500 ms, index every 2 s). The counts go to a temp file and only the CPU and memory figures are printed. Rounds alternate shadow and no plugin.

### Result

| Case | Round | Engine | Deno | Total | RSS engine / Deno |
|---|---|---|---|---|---|
| agy shadow | 1 | 6.91% | 0.57% | 7.47% | 127.9 / 97.1 MB |
| no plugin | 1 | 2.36% | | 2.36% | 116.8 MB |
| agy shadow | 2 | 7.14% | 0.60% | 7.74% | 131.4 / 95.5 MB |
| no plugin | 2 | 2.35% | | 2.35% | 111.7 MB |
| agy shadow | 3 | 7.12% | 0.57% | 7.69% | 124.4 / 98.8 MB |
| no plugin | 3 | 2.38% | | 2.38% | 114.9 MB |

Load average 4.33 at the start, 3.08 at the end (context only). The first version of the plugin made one host call per transcript stat and measured 14.83 to 15.74% (Deno 6.1 to 6.5%); `fs.stat_many` brought Deno down to about 0.6%.

### What it means

The shadow phase is exempt from the 3% budget, and it costs about 5.3 points over the engine alone, nearly all on the engine side: two readers of the same store, the comparison, and the host services the plugin calls. Deno itself is 0.6%, in line with P2. When the plugin becomes authoritative the Rust reader and the comparison go, so P6 measures the plugin alone against 3%. A real-data sanity run of the shadow (counts only) was clean: 9 of 10 index passes and 59 of 60 live passes settled, no differences, no plugin errors.

## SY-44.10: where the agy shadow's engine-side CPU goes (measured 2026-11-03, Mac, agent shell)

Same Intel Mac (Jamf running as always). Code: `crates/core/examples/plugin_idle.rs` (new `--plugin-alone`: the agy plugin as the engine's agy provider through `Engine::replacing`, no Rust agy reader, no shadow), `scripts/measure-plugin-idle.py` (new `--together`: a round's cases run at the same time; `--bin`: another commit's build). Profiles: `sample <pid> 60` on the engine, call stacks bucketed by frame (symbols only, no data).

### Why `--together`

Two `sample` runs of the engine alone, one minute apart, differed 3x in the Claude index alone (1093 vs 3154 busy samples), because an active Claude session's transcript is parsed again at each 2 s index. That swing is bigger than the plugin's whole cost, so cases measured one after the other compare different minutes of the data. Run at the same time, both cases see the same changes. Per-process CPU is barely affected by the other process.

### P3's 7%, and P2 to P3's engine alone (AC #4)

Each pair ran at the same time, 3 rounds, 60 s, engine process only:

| Pair | Round 1 | Round 2 | Round 3 |
|---|---|---|---|
| shadow, P3-measured commit (c3a1660) / today's before the fix | 4.30 / 4.36% | 4.36 / 4.61% | 5.61 / 5.73% |
| engine alone, P2-measured commit (3bd5aa6) / today's | 2.62 / 2.58% | 2.65 / 2.60% | 2.78 / 2.63% |

The code didn't move either figure. The engine-only code changes since P2 are the shadow tee, and it does nothing without a shadow. P2's 1.55 to 1.68%, P3's 2.35% and today's 2.3 to 2.8% are the same code reading different minutes of this machine's Claude and agy data. The engine alone is mostly the Claude reader (index about 40%, live about 20% of its busy samples). P3's shadow figure of 7% was taken at a busier time than today's 4.3 to 5.7%.

### The split (AC #1)

The engine's busy samples over 60 s, shadow and engine alone sampled at the same time, before the fix:

| Bucket | Shadow | Engine alone |
|---|---|---|
| `fs.stat_many`: `Roots::check_in`, a `canonicalize` per transcript (about 500 every 2 s) | 631 | |
| shadow's process view: `open_files` of the matched agy processes, each live pass | 361 | |
| framing: host call and reply, service queue, pipes | 118 | |
| comparison (`compare`, `normalized`, settled checks) | 48 | 5 |
| `proc.lookup` / ancestors | 24 | |
| `fs.stat` | 16 | |
| Rust agy reader (live + index) | 514 | 496 |
| Claude reader (index + live) | 855 | 930 |
| other providers, process table, engine | 157 | 145 |
| total | 2734 | 1576 |

The shadow's extra (about 1160 samples) is 54% the stat_many root check, 31% the plugin's own `open_files` (the same call the Rust agy live read makes, made again), 10% framing and 4% the comparison. The SQLite stat/copy/stat-again and the transcript reads cost nothing at idle: the plugin copies the summaries DB only when its pair signature changes and reads a transcript only when it grew. None of these showed in the profile with agy idle. `sample` weighs syscalls more heavily than `ps` time does, so use the shares and not the absolute figures.

### The fix (AC #3)

`Roots::check_in` checks a path that starts with a granted root (as written) with one `fstatat(AT_SYMLINK_NOFOLLOW_ANY)` (macOS 11+). That call fails on a symlink in any component, and a symlink as the last component is refused by its mode. Anything else (a link, a missing file, another OS) goes through `canonicalize` as before, so the answers don't change. Each check is one lookup instead of one per component. Measured with the shadow beside the engine alone, 3 rounds at the same time:

| Case | Engine | Deno | Engine alone, same window |
|---|---|---|---|
| shadow, before | 4.45 to 4.54% | 0.61 to 0.65% | 2.59 to 2.73% |
| shadow, after | 3.99 to 4.34% | 0.61 to 0.65% | 2.48 to 2.79% |

The shadow's extra over the engine alone went from 1.78 to 1.86 points down to 1.51 to 1.57. After the fix, `check_in` takes 236 samples where the Rust reader's own stats take about 125: `fs.stat_many` still stats each path twice (the `fstatat` and then `metadata`). Returning the first stat would take about another 0.1 point. That's left for P4, since `stat_json` takes a `Metadata`.

### agy as the only agy reader (AC #2)

`--plugin-alone --together`, 3 rounds, after the fix:

| Round | agy alone: engine / Deno / total | no plugin, same window |
|---|---|---|
| 1 | 2.84 / 0.57 / 3.41% | 2.36% |
| 2 | 3.09 / 0.61 / 3.71% | 2.49% |
| 3 | 3.14 / 0.63 / 3.77% | 2.34% |

The plugin costs 1.05 to 1.43 points over the Rust reader, about half on the engine side and half Deno. Engine side, from a profile of the same run: the Rust agy reader's 409 busy samples go, and the plugin's 749 come in (`open_files` view 314, host services 338, framing 97). Engine RSS falls from about 120 to 70 MB without the Rust agy reader. Load average 1.7 to 4.8, for context only.

### What it means

Against 3% of one core, agy as a plugin measures 3.41 to 3.77%. It doesn't fit, and the reason is the baseline: the engine with no plugin at all is already at 2.3 to 2.8% on this machine's data, mostly the Claude reader's 2 s index and 500 ms live read. That leaves 0.2 to 0.7 points for every plugin, and agy alone needs 1.1 to 1.4. P4 and P5 move the opencode and Claude readers into Deno too, so P6 can't fit 3% at today's cadence with any plugin cost cut short of a design change: index on a change notification instead of every 2 s (P0 measured a third off Deno), a slower live read, or a higher budget. That's Arthur's call before P4 (SY-12). The fix above stands either way, since P4 and P5 stat through the same service.

## Night run: SY-44.11, P4, P5 idle CPU and Claude index speed (measured 2026-11-06, Mac, agent shell)

Same Intel Mac, Jamf running as always, the installed Switchyard app running (not measured), nothing building. Load average 2.2 to 3.5 during the runs (context only). Code: main at 8d6f30e, release builds, `scripts/measure-plugin-idle.py`, 3 rounds, 15 s settle, 60 s window, per-process CPU. Deno 2.9.8 from `scripts/fetch-deno.sh`, passed as `SWITCHYARD_DENO`.

A first attempt the same night didn't count: main's tree had no `target/deno`, so the host never started, every plugin case measured the engine alone, and nothing said so (Deno 0.00%, RSS 0). `plugin_idle` now stops with an error when it finds no runtime.

### SY-44.11: index on change, before (2c0b5df) and after (AC #5)

Four cases at the same time each round (`--plugin-alone --against`):

| Case | Round 1 | Round 2 | Round 3 |
|---|---|---|---|
| no plugin, before | 2.04% | 2.04% | 2.02% |
| no plugin, after | 0.65% | 0.61% | 0.66% |
| agy alone, before (engine / Deno / total) | 2.44 / 0.35 / 2.79% | 2.41 / 0.38 / 2.79% | 2.44 / 0.35 / 2.79% |
| agy alone, after | 0.75 / 0.18 / 0.93% | 0.73 / 0.20 / 0.93% | 0.73 / 0.20 / 0.93% |

Index on change takes the engine alone from about 2.0% to 0.6%, and agy as the only agy reader from 2.8% to 0.9%. Engine RSS with no plugin falls from about 120 to 85 MB.

### P4: opencode (SY-44.5 AC #2)

| Case | Round 1 | Round 2 | Round 3 | no plugin, same rounds |
|---|---|---|---|---|
| opencode shadow (engine / Deno / total) | 0.80 / 0.22 / 1.02% | 0.80 / 0.22 / 1.01% | 0.75 / 0.23 / 0.98% | 0.67 to 0.68% |
| opencode alone | 0.73 / 0.17 / 0.90% | 0.73 / 0.18 / 0.91% | 0.70 / 0.17 / 0.87% | 0.63 to 0.73% |

opencode as a plugin costs about 0.2 points over the engine alone, shadow or alone. Deno RSS about 72 to 81 MB.

### P5: Claude (SY-44.6 AC #3)

| Case | Round 1 | Round 2 | Round 3 | no plugin, same rounds |
|---|---|---|---|---|
| claude_code shadow (engine / Deno / total) | 4.73 / 9.06 / 13.78% | 4.79 / 9.34 / 14.13% | 4.61 / 8.62 / 13.23% | 0.63 to 0.68% |
| claude_code alone | 4.01 / 8.88 / 12.89% | 4.19 / 9.52 / 13.72% | 4.01 / 9.12 / 13.13% | 0.65 to 0.77% |
| all three shadows | 5.21 / 11.98 / 17.18% | 5.21 / 11.15 / 16.36% | 5.29 / 11.17 / 16.46% | 0.68 to 0.72% |

The Claude plugin alone costs about 12.5 points over the engine alone, against a 3% budget for everything: 9% in Deno and 3.4% more in the engine. RSS is the other problem: Deno 650 to 720 MB, the engine 370 to 400 MB alone (85 MB without it). agy and opencode together add about 0.5 point, so the Claude plugin is the whole gap. Where it goes isn't measured yet (SY-44.12).

### Claude index speed (SY-44.6 AC #3)

- `claude_index_speed` (Rust, synthetic): 392 MB in 400 transcripts, best of 5 full indexes 0.90 s (436 MB/s).
- One full snapshot of this machine's data, `switchyard --once --json`, 3 runs each after a warm-up, same output bytes both ways:

| Reader | real | user | sys |
|---|---|---|---|
| Rust | 7.74 to 7.86 s | 6.81 to 6.88 s | 0.87 to 0.92 s |
| TS plugin (`--plugin-reader`) | 20.16 to 20.43 s | 17.11 to 17.35 s | 5.64 to 5.75 s |

The plugin's full index is 2.6 times the Rust reader's, with 6 times the system time (host calls and reads through the framing).

## SY-44.12: the Claude plugin's idle CPU and memory (measured 2026-11-06, daytime, Mac, agent shell)

Same Intel Mac, Jamf running as always. Daytime, so the load average ran 8 to 41 during the measured runs (194 to 268 during one profile, used for shares only). Claude Code sessions were active throughout, this one included, so every window had transcripts growing. Code: release builds of `plugin_idle`. "Before" is 58796df (the night run's code), built in its own worktree and run beside the new build in the same window (`--against`). Settle time is 70 s, not 15 s: the plugin's first full index (about 580 transcripts and 540 desktop records) takes about 20 s bare and 40 s under a profiler. A 15 s settle put most of that one-time read into the 60 s window, and that is part of why the night run read 13%.

Tools (none print session data):
- `sample <pid> 60` on the engine, bucketed by frame.
- V8 `--prof` per isolate (Deno is stripped, so `sample` sees no JS).
- `ps -M` per thread.
- A stand-in for Deno on the engine's pipe that counts methods and bytes.
- `vmmap -summary` and `--trace-gc` for memory.

### The split (AC #1)

Steady state, before the fixes:

| Side | Where | Share |
|---|---|---|
| Engine, host services | `Roots::granted` on every host call: a listing of the data root for the `Claude*` glob, then a `canonicalize` of each match | about 54% + 12% of busy samples |
| Engine, host services | `fs.read` (`read_to_end` growing its buffer by doubling) | about 14% |
| Engine, framing | pipes, JSON, service queue | under 10% |
| Deno, index Worker | parsing appended transcript lines (`pyjson`: the string scanner's regex, `object`, `skip`), `TextDecoder` | 2248 V8 ticks in 58 s |
| Deno, router (`main.ts`) | JSON parse and stringify of every message | 792 ticks |
| Deno, main Worker (live) | about 19 host calls every 500 ms: `settings.get`, `fs.list`, 8 `fs.read`, `proc.lookup`, 8 `proc.matches_recorded` | 212 ticks |
| Deno, owner | `owner` for every indexed session (543, about 26 KB each way) whenever any process on the machine started or ended: about once a second | most of the main Worker's 1.6 MB/min of replies |
| Deno, GC | | negligible (index Worker 47 MB live after GC, the others about 5 MB) |

The shared-state channel costs nothing at idle: it is versioned and sent only when it changes. After the first fixes, the engine's largest item was `close()` of directory handles in `fs.list` (57% of busy samples), because the index listed every project folder on every pass. After the folder listings were kept, it was `proc.lookup`'s ancestor walk: a `sysctl` and a `kill(0)` per ancestor, for every live pid, on every live read. The live read doesn't use the chain.

### The fixes

- Host: a plugin's granted read roots are worked out at most once a second (`GRANTED_FOR`, 1 s). A path that grant leaves outside is checked again against the grant as it is now, so a new root is read at once. Every path is still checked against the file system, so no path gets through that didn't before. `roots.list` always answers as of now.
- Host: `fs.read` sizes its buffer once. `proc.lookup` takes `ancestors: false`, which the Claude live read, agy and opencode use (only `owner` walks the chain).
- Host: pid-less `owner` questions are memoised (the last 4, keyed by the plugin's hash). Their answers depend only on the owner values and the process view, which holds only matched processes and their ancestors. A question with a pid is always asked.
- Claude plugin: settings are read once per Worker (a settings change reloads the Worker).
- Claude plugin, live: the sessions folder isn't listed again and a live file isn't read again while its stat signature (inode, size, mtime ns) is unchanged and its mtime was at least 2 s older than the read (`RACY_MS`). `proc.matches_recorded` answers are kept by pid, start and recorded value.
- Claude plugin, index: folder listings are kept on the same rule (`Listings`). A folder listed from a kept parent listing is stat'ed again first, so a new desktop record two levels down is read at the next index.
- Memory: transcript tail reads ask for 4 MiB frames instead of 32 MiB. `readAll` still reads up to 32 MiB at once, so a file rewritten in place is read in one piece. The router's input buffer goes back to 64 KiB once drained.

Pipe traffic after the fixes (60 s, active sessions): live 120 calls with about 4 host calls each. The pid-less `owner` calls are gone, and the main Worker's replies fell from 1.57 to 0.33 MB a minute. The index runs once per change (14 to 17 a minute with sessions active) and stats every transcript once per pass (about 190 KB of paths each way).

### Before and after, Claude alone

`--plugin-alone --only claude_code --against <58796df> --settle 70`. The four cases (before, after, and no plugin for each) ran at the same time:

| Run | Before: engine / Deno / total | After: engine / Deno / total | No plugin, before / after | Load |
|---|---|---|---|---|
| A, 1 (before only, `--together`) | 11.74 / 5.40 / 17.14% | | 2.31% | 8 to 15 |
| B, 1 (glob, settings, live and matches fixes) | 16.25% total | 4.36 / 4.15 / 8.51% | about 2.2% | 20 to 27 |
| B, 2 | 22.70% total | 5.63 / 4.94 / 10.58% | about 2.5% | |
| C, 1 (plus listings, live folder skip) | 11.98 / 6.34 / 18.32% | 3.20 / 2.31 / 5.50% | 2.13 / 2.17% | 28 to 41 |
| C, 2 | 11.06 / 5.78 / 16.84% | 3.20 / 1.90 / 5.10% | 2.16 / 2.20% | |

The before build reads 17 to 23% at 70 s in the daytime. The night run's 13% had a quieter machine. After run C, the plugin costs about 3 points over the engine with no plugin, against about 15 before.

### Claude, agy and opencode alone together (AC #2)

`plugin_idle --plugin-alone --only claude_code,agy,opencode` (new: `--only` takes a list, and `Engine::replacing_all` replaces each Rust reader). Run with `--together --settle 70 --rounds 3`, after the owner memo and before `ancestors: false`:

| Round | Three plugins alone: engine / Deno / total | No plugin | RSS engine / Deno |
|---|---|---|---|
| 1 | 2.36 / 1.98 / 4.34% | 2.16% | 229 / 635 MB |
| 2 | 2.43 / 1.85 / 4.27% | 2.14% | 218 / 629 MB |
| 3 | 2.11 / 1.43 / 3.54% | 1.71% | 220 / 533 MB |

Load average fell from 53 to 4 over the run. The engine side now costs about what the Rust readers did: 2.1 to 2.4% against 1.7 to 2.2% for the engine with its Rust readers. Deno adds 1.4 to 2.0 points. That is over 3% in the daytime, but the baseline is too: the engine alone reads 1.7 to 2.2% now against 0.65% at night. Most of the remaining Deno cost is the index parsing lines that active sessions append, which the Rust reader does too, in Rust. The `ancestors: false` change came after this run, and a later profile at load 200+ couldn't measure it. AC #2 needs a night run of the same command. Whether it fits is decided there (see SY-12).

### Memory (AC #3)

| Process | Before (night run, 15 s settle) | After |
|---|---|---|
| Deno RSS | 650 to 750 MB | 530 to 635 MB (168 MB under memory pressure) |
| Deno physical footprint (`vmmap`) | | 156 to 220 MB (peak 226) |
| Engine RSS | 370 to 485 MB | 218 to 294 MB |

The cause of the 650 MB is not the JS heap. The V8 heaps hold about 140 MB resident (the index Worker about 47 MB live after GC, most of the rest young space). Most of Deno's RSS is `MALLOC_MEDIUM` pages that are resident but clean: about 150 MB of them, with under 8 MB dirty. They are freed buffers from the startup index's large read frames, which malloc keeps and macOS counts in RSS until it needs the memory back. One run under heavy memory pressure read 168 MB for the same process. The engine had the same pattern from `read_to_end` doubling its buffer. The fixes (4 MiB frames, pre-sized reads, the router buffer reset) took Deno's RSS down about 100 MB and the engine's about 200 MB. Physical footprint is the figure that counts against the machine, and it is 156 to 220 MB for Deno. Whether to budget RSS or footprint, and at what figure, is Arthur's call (SY-12). Spec §12 records the default.

### Parity (AC #4)

- `switchyard plugin test`: Claude reader cases 24/24, divergences 5/5, agy 7/7, opencode 1/1 and its R1 pairs 12/12.
- New tests:
  - a root that appears inside the grant cache's second is read at once;
  - `proc.lookup` with and without the chain;
  - the owner memo (asked once per view; a pid always asked);
  - a new desktop record under an account folder listed long ago is read at the next index.

  The last test fails without the `globDirs` re-stat, which a fresh-context review found missing.
- `scripts/diff-ccsessiond.sh --reader ts` and `--reader rust` both give "clean apart from documented differences" (N8 and N13, about the same counts on both, run one after the other with sessions active).

### SY-44.12 AC #2: all three plugins as the only readers, after the fix (measured 2026-11-06 11:21, Mac, agent shell)

Main at 482e361, release build, `measure-plugin-idle.py --plugin-alone --only claude_code,agy,opencode --together --settle 70 --rounds 3`. Load average 21 falling to 3.5 (context only). Daytime: the engine alone read 1.28 to 1.50% here against 0.65% at night, so the agent data was busier than at night and the figures are an upper bound.

| Round | claude_code, agy, opencode alone: engine / Deno / total | no plugin, same window |
|---|---|---|
| 1 | 1.66 / 0.96 / 2.63% | 1.50% |
| 2 | 1.45 / 0.73 / 2.18% | 1.28% |
| 3 | 1.58 / 0.91 / 2.49% | 1.44% |

Inside 3% in every round, about 1 point over the engine alone. RSS: engine 185 to 216 MB, Deno 549 to 586 MB (footprint is lower; see SY-44.12 above).

Full index after SY-44.12 (`switchyard --once --json`, this machine's data, 3 runs each after a warm-up, load 9 falling to 5): Rust 9.09 to 9.63 s real (user 8.0 to 8.4 s), TS plugin (`--plugin-reader`) 19.85 to 22.16 s real (user 18.0 to 19.3 s, sys 5.3 to 6.2 s). The plugin's first full index is still about 2.2 times the Rust reader's. It's a startup cost only: live rows come from the prime snapshot first, and after it the index runs on change.
