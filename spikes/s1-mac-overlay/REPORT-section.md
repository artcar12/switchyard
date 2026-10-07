## S1: Mac overlay panel in Tauri (SY-2)

**Verdict.** The panel works with **tauri-nspanel**; objc2 wasn't needed. Every panel property checkable without permissions matches session-tiles' FloatingPanel; the click and Space-switch test is an Arthur check. Idle CPU: DJ Deck **0.08%** (target ≤ 3% met). Starship as first ported **6.5%** (missed), caused by one effect, the LED chase; a fix is in place but **not yet measured** (the screen locked mid-session). Recommendation: keep the Mac panel plan, don't simplify the skins, build looping effects only from compositor-friendly CSS.

**Premise correction.** claude-dash `web/` has no DJ Deck or Starship CSS (grep over web/src and index.html: no dj, deck, starship, skin, @keyframes or animation; styles.css is dashboard tokens only). The skins exist only in Swift (session-tiles `Skins/DJDeckSkin.swift`, `StarshipSkin.swift`, `LayerEffects.swift`). Both were ported to CSS (`ui/skins.css`) with the same colours, periods, lows and easing:
- Blink (opacity 1 → low, ease-in-out, alternate): DJ Deck CUE LED 0.4 s / 0.25, waiting pad 0.5 s / 0.55; Starship alarm LED 0.4 s / 0.15, outline 0.4 s / 0.3, status text and RED ALERT 0.5 s / 0.25 and 0.2.
- Level meter: 4 bars, scaleY 0.25 ↔ 1, periods 0.23 / 0.31 / 0.19 / 0.27 s.
- LED chase: 10 segments, 0.1 s step, tail 1 / 0.55 / 0.3 / 0.12.
- Every loop phase-aligned to the wall clock (like `LayerClock`); static glows, gradients, scanlines, grid, ruler, chamfers; clock text refreshed every 5 s.

**Versions.** tauri 2.12.1 (macos-private-api, custom-protocol), tauri-build 2.7.1, tauri-runtime-wry 2.12.1, wry 0.57.0, tao 0.37.1, **tauri-nspanel 2.1.0** (crates.io), objc2 0.6.5, objc2-app-kit 0.3.2, objc2-foundation 0.3.2, block2 0.6.2. Rust 1.98.0, plain `cargo build --release`. WebKit 21624.5.1.11.3; macOS 26.7.1 (25G241); Intel i9-9980HK, 16 logical CPUs, 32 GB; Retina 3072×1920 at DPR 2.

**Panel configuration** (`src/main.rs`): `PanelBuilder::<_, TilesPanel>` (NSPanel subclass: canBecomeKey true, canBecomeMain false, isFloatingPanel true); `.style_mask(titled|resizable|nonactivatingPanel|fullSizeContentView)`; `.collection_behavior(canJoinAllSpaces|stationary|fullScreenAuxiliary)`; `.level(Custom(NSFloatingWindowLevel))`; `.hides_on_deactivate(false)`; `.becomes_key_only_if_needed(true)`; `.no_activate(true)`. Window: overlay title bar, hidden title and traffic lights, `accept_first_mouse(true)`, built invisible then `orderFrontRegardless`. `ActivationPolicy::Accessory`; bundle has LSUIElement.

**What didn't work or needed care:**
- `PanelLevel::Floating` in tauri-nspanel 2.1.0 is 4, but `NSFloatingWindowLevel` is 3: use `PanelLevel::Custom(NSFloatingWindowLevel as i32)`.
- `add_style_mask` keeps Tauri's Closable|Miniaturizable bits; `style_mask(...)` replaces the mask exactly.
- The `tauri_panel!` macro emits `use` lines that clash with the caller's imports: put it in its own module.
- KVO swaps the runtime class to `NSKVONotifying_TilesPanel` after show (harmless).

**Verified without permissions** (`run.sh`, app log `target/s1.log`, `lsappinfo front`, `tools/wininfo` = CGWindowListCopyWindowInfo, no titles):
- After show: `class=TilesPanel (super NSPanel) styleMask=0x8089 [Titled|Resizable|NonactivatingPanel|FullSizeContentView] collectionBehavior=0x111 [CanJoinAllSpaces|Stationary|FullScreenAuxiliary] level=3 isFloatingPanel=true becomesKeyOnlyIfNeeded=true hidesOnDeactivate=false canBecomeKey=true canBecomeMain=false activationPolicy=1`.
- No focus stolen at launch: frontmost was Claude before launch and after show (`appActive=false panelKey=false`); `lsappinfo front` unchanged.
- Window server: `S1Overlay layer=3 onscreen=1 380x420`, identical to `Session Tiles layer=3 onscreen=1`.

**Not verified (Arthur check):** click into the panel then another app; switching Spaces; full-screen apps. Synthesising input needs Accessibility. The app logs NSApplicationDidBecomeActive (a failure), NSWorkspaceDidActivateApplication, panel key changes, occlusion changes and NSWorkspaceActiveSpaceDidChange with isVisible/isOnActiveSpace; `run.sh verdict` turns that into PASS/FAIL.

**Idle CPU method.** `measure.py skin <mode>`: launch, wait 15 s, sample cumulative CPU time (`ps -o time`, user+sys) of every attributed process at t0 and t0+60 s; CPU% = Δcpu / wall × 100 (100% = one core). Attribution: the app pid plus every `com.apple.WebKit.*` XPC helper that appeared after launch with the same responsible pid as the app (`tools/respkids.c`); all exited with the app. WindowServer sampled as context only. Validity: all animations `running` with currentTime advancing > 0.9 s/s, page `visibility=visible`, panel `occlusionVisible=true`; `measure.py` refuses to sample while the screen is locked.

| Run (5 tiles: 2 waiting, 2 busy, 1 idle) | app | WebKit GPU | WebContent | Networking | **Total** | WindowServer | load avg at start |
|---|---|---|---|---|---|---|---|
| blank page (WKWebView baseline) | 0.03 | 0.00 | 0.03 | 0.00 | **0.07%** | 34.5% | 106 |
| DJ Deck (11 animations) | 0.02 | 0.03 | 0.03 | 0.00 | **0.08%** | 43.7% | 18.7 |
| Starship, chase with `step-end` (27 animations) | 1.60 | 2.05 | 2.88 | 0.00 | **6.52%** | 37.4% | 10.9 |
| Both skins in one 380×760 page, `step-end` chase (38) | 1.88 | 2.10 | 4.01 | 0.00 | **7.99%** | 40.3% | 22.3 |
| Starship, chase as near-step linear ramp (current default) | pending | | | | | | |
| Starship no chase / DJ Deck still / SessionTiles baseline | pending | | | | | | |

Pending rows: the screen locked at ~15:35; with loginwindow frontmost WebKit pauses and every run read 0% (discarded). `measure-all.sh` (~10 min, screen unlocked, top-right corner uncovered) fills them. Load during valid runs was heavy and falling (parallel rustc builds from other agents; a security extension at ~180%).

**Diagnosis.** DJ Deck uses only linear/ease opacity and transform loops and costs the same as a blank page: its effects run in the compositor without waking the app or web process (the same rule as session-tiles' LayerEffects.swift). Starship's extra ~6.4% comes with its 20 LED-chase segments, the only effect using `step-end` (discrete) keyframes, which WebKit evaluates on the main thread at frame rate. **Effect to change:** the Starship LED chase. Now expressed with linear keyframes holding each value (`0%, 9.9% {1} 10%, 19.9% {.55} …`), same look; fallback a single translating highlight, or drop the chase. **Rule for phase 3:** looping skin effects use only opacity/transform with linear or cubic timing, never `steps()`, never filter or box-shadow on an animating element. Nothing points to rethinking the Mac panel.

Files: `spikes/s1-mac-overlay/` `src/main.rs`, `ui/{index.html,skins.css,app.js}`, `run.sh` (build, wrap in a minimal LSUIElement .app, launch; `stop`, `verdict`), `measure.py`, `measure-all.sh`, `tools/{respkids.c,wininfo.swift,snap.swift}`, `ARTHUR.md`.
