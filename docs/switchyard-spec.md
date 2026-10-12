# Switchyard: spec (DRAFT for Arthur's review, 2026-10-07, revised after the architecture reviews)

Status: **approved by Arthur, 2026-10-07.** Any change to scope, stack or phases needs his OK and a dated entry in §12. Each phase still needs its own go (§9). The canonical copy lives in the switchyard repo at `docs/switchyard-spec.md`; the claude-dash copy is the history record.

Built from:
- `docs/history/HISTORY.md` (what we learned)
- `docs/history/switchyard/plan-v3-tauri-rust.md` (the architecture this reuses)
- `review-3-tauri-plan.md` (its findings, applied here)
- the 10-07 stack decisions
- the four architecture reviews of this spec (`.agent-runs/switchyard-spec-review{,-opencode,-agy,-agy-pro}.md`) and Arthur's decisions on them (§12, 10-07 afternoon)

## 1. What it is

Switchyard is one desktop app that shows every coding-agent session on the machine it runs on:
- a **panel**: tiles you can see at a glance, which is the main tool;
- a **dashboard**: search, summaries, project pages and history, and Needs-you.

It runs on macOS and Linux and is built from source. It replaces session-tiles, ccsessiond and ccdash-uplink on Arthur's machines.

**Who it's for:** Arthur first. Others might run it from source; support is minimal. It isn't a product: no signed installers, no updater, no onboarding polish.

**Why a rewrite:** the current stack (3 repos, Swift + Python + TS, a Linode) grew as needs came up, and it serves one Mac across the internet. Now the needs are known:
- the panel is the main tool;
- each machine runs on its own;
- it has to work on Mac and Linux;
- more agents than Claude.

## 2. Scope

### v1 (in)

| Area | Requirement |
|---|---|
| Machines | macOS and Linux (Arthur's Mac and the Latitude: Ubuntu 24.04, GNOME 46 on Wayland). Each machine runs on its own; nothing syncs between them. |
| Agents | **Claude Code**: desktop app (Mac: both instances, `Claude` + `Claude-personal`; Linux: desktop beta in `~/.config/Claude`) and the CLI. **opencode** and **agy**: their TUIs and runs. Behind a provider layer so more agents can be added later. |
| Status | waiting, busy, idle, error, unknown, with every current ccsession rule: proc-start check (2 s tolerance), subagents count as busy, background shell (`shell`) counts as busy, API error with reset time, interrupts, dormant, archived. |
| Panel | Live tiles, at a glance. DJ Deck and Starship skins in CSS. Pins, a dormant switch, archive, status and standby filters, and a **close button**. The filters and a skin button sit in a bottom control strip laid out as in session-tiles (show all, pinned and dormant switches, status knob, standby slider, animation switch, skin); the skin button opens a menu of skins. The animation switch stops every skin animation (S3: animated skins cost 17–22% of one core on the Latitude, still 0.2%). On Linux the switch defaults to off (SY-9); the Mac default is on. On Mac an Overlay setting (non-activating panel, always on top, all Spaces). On Linux a normal window; always-on-top isn't required. |
| Open | **Claude desktop sessions**: in the owning instance (Mac: route to the right account's process through the `claude-open` sidecar, never an unrouted fallback; Linux desktop beta: per research R2). **CLI sessions** (Claude, opencode, agy): open the system default terminal in the session's cwd, running that agent's resume command. |
| Dashboard | Needs-you strip, live sessions, project list and project pages with history, session drawer, ⌘K search (SQLite FTS5 over metadata, titles, prompts and summaries). Pins, tags, notes and done marks are stored per machine. |
| Classification | work/personal, **project first**: a repo in `work_repos` is work, anything else is personal, whichever account ran it. Account only decides when there's no project. One override: a per-project flip, either way. That's all: no `class_source`, no ticket extraction, no probe-dropping. The rule's inputs (`work_repos`, instance → account map, default class) live in the local config file; defaults are generic and Arthur's rules never enter the repo. |
| Summaries | Opt-in. Only through CLI providers (`claude -p`, opencode, agy); no API keys. A command template per provider, a **Re-run** button on the project page, the text and date stored. No nightly run, no monthly budget, no per-project cap in v1 (one plain "max input chars" value in the config file). They run in a private cwd and never get counted as user sessions. |
| Settings | Stored locally. Two tabs in the UI: **Appearance** (skin, overlay) and **Live status** (stale threshold, hide idle). Everything else (classification rules, summary templates and provider paths, tag definitions) lives in one hand-edited config file; the UI has an "Open config file" button and reloads on change. No revisions, no machines. |
| Tray | Tray icon with a waiting count; menu: show panel, open dashboard, quit. On Linux it needs the AppIndicator extension (enabled on the Latitude). |

### Explicitly out of v1
- Notifications.
- Sending a message to a session.
- Remote or phone view.
- Windows.
- Syncing across machines.
- Signed or notarized builds, installers, the updater.
- Skins other than DJ Deck and Starship.
- Migrating data from session-tiles or the Linode (start fresh).
- An HTTP server.
- Nightly summaries, token budgets and per-project caps.
- Ticket extraction (ServiceNow-style regexes, "top tickets" on project pages).
- Settings forms for classification, summaries and tags (they're in the config file).

### v2 candidates (not designed now beyond the seams in §3)
- Phone view through an in-process HTTP server plus a tunnel.
- Notifications.
- Send-a-message.
- Windows.
- More agents.
- More skins.

## 3. Stack and architecture

**Languages:** Rust for the core and app, TypeScript for the UI. Swift only in the `claude-open` sidecar (macOS Open), built from a session-tiles tag. No Python at runtime.

```
switchyard/                      private repo artcar12/switchyard (public later, if someone asks), MIT, Backlog.md prefix SY
  crates/core/                   no Tauri; builds and tests on macOS and Linux
    model/                       Session (+ provider, machine, class), Topic, UserMeta, Settings, Config
    providers/                   trait SessionProvider { live(), index(since), prose(id), owner(of), resume_cmd(s) }
      claude_code/               port of ccsession reader.py + owner.py (function names kept, PORTING.md py→rs map)
      opencode/                  from research R1
      agy/                       from research R1
    platform/                    trait Platform { is_alive, start_time, process_table, parent_pid, arguments }
                                 macos (sysctl/proc_pidinfo, KERN_PROCARGS2), linux (/proc + btime)
    constants.rs                 same_start_tolerance_s = 2, LIVE_POLL 0.5 s, INDEX_POLL 2 s, PROCS_POLL 10 s,
                                 title clip 120, prompt clip 280, min_path_mentions
    classify/                    the project-first rule + per-project flip, nothing else
    summaries/                   command template per provider, run, store; no scheduler, no budget
    store/  api/  engine/
  crates/cli/                    `switchyard --once --json` (diff harness), `switchyard doctor` (incl. a CLI Test per provider)
  app/                           Tauri 2: tray, single-instance, autostart, panel and dashboard windows,
                                 commands api(method,path,body), open(id), archive(id,flag); `changed` events;
                                 externalBin claude-open (macOS)
  ui/                            Preact + TS, copied from claude-dash web/ (no history), multi-machine parts removed
  fixtures/                      reader fixtures (from ccsession + generated by the oracle), provider fixtures
  scripts/diff-ccsessiond.sh     oracle diff (phase 2 only)
```

**Main design points:**
- **Engine** (as in ccsessiond `daemon.py`):
  - live files every 0.5 s and transcripts every 2 s;
  - process table re-read when the live id set changes, or every 10 s (owner resolution);
  - a cold index scan off the live path, with `prime()` first, so the first snapshot comes within 2 s;
  - snapshots published on a watch channel.
- **Store:** rusqlite `bundled` (FTS5), tokenizer `unicode61 tokenchars '-_'`. One DB per machine in Tauri's `app_data_dir()`.
- **App identifier:** `com.artcar12.switchyard` (decided). TCC and the data dir key off it.
- **Transport seam (hybrid):** the UI calls a `transport` interface. v1 implements it with Tauri IPC only. v2 can add HTTP for a phone view without redesigning the UI.
- **The UI is owned here, not shared.** claude-dash is frozen, so `web/` is copied and edited directly. This removes review 3's H2 and H3 coupling.
  - Out: machines grouping, the uplink probe, `viewerStore`, settings revisions and 409, Diagnose, the command queue, Privacy, "Viewing from", the brand.
  - TS types are generated from the Rust model (`ts-rs` or `specta`); Upload v1 goes away.
- **Open on macOS:** the core resolves the owner (ppid walk + `KERN_PROCARGS2`, as `owner.py`), then spawns session-tiles' `claude-open` as a Tauri `externalBin` with `CLAUDE_OPEN_DISCLAIMED=1`, so the Switchyard bundle stays the TCC-responsible process. The bundle carries `NSAppleEventsUsageDescription` and the apple-events entitlement (Tauri applies them to the sidecar too), and builds are signed with a **stable local self-signed identity** (rcodesign post-build, §7) so a rebuild doesn't re-prompt. Exit codes map as in `daemon.OPEN_ERRORS`. `claude-open` is built in CI from a session-tiles tag that includes the disclaim fix (§8). Sending the Apple Events from Rust via objc2 is a later optimisation, not v1.
- **Config file:** `config.json` next to the DB in `app_data_dir()`: classification inputs, summary templates and provider paths, tag definitions, `max_input_chars`. Hand-edited; the app watches it and reloads; `doctor` validates it.
- **Resume in a terminal:**
  - macOS: a generated `.command` file opened with `open`, so the user's default handler runs it.
  - Linux: `xdg-terminal-exec` if present, else `x-terminal-emulator`, else `gnome-terminal`.
  - Per research R3.
- **Archive:** only for Claude desktop records. Port `set_archived` exactly: exactly one flag, keep the file mode, fsync, rename. Force an index re-read afterwards.
- **Finding `claude` and the other CLIs:** PATH, then known locations (`~/.local/bin`, `/opt/homebrew/bin`, `/usr/local/bin`, `~/.nvm/versions/node/*/bin`, `~/.npm-global/bin`), then `$SHELL -lc 'command -v X'` (no `-i`, 5 s timeout). The result is stored in the config file; `switchyard doctor` runs `X --version` for each provider as the Test.
- **Privacy:** no network calls of its own. The only outbound traffic is the user's own summary CLI.

## 4. Python as test oracle, not runtime

ccsession v0.5.1 is the reference for Claude reader behaviour.

1. **Fixtures:**
   - Copy ccsession's 14 reader fixtures and the session fixtures.
   - Generate fixtures for the 9 rules that have none by running ccsession over crafted inputs: worktree folding, mentions attribution, a record with no transcript, title precedence plus the 120 clip, the `branches[-1]` fallback, `last = max(record, transcript)`, the 280 prompt clip, `_same_session`, and `TranscriptScan.stale()`.
   - These fixtures live in switchyard; there are no ccsession releases.
2. **Conformance:** the fixtures run on the real platform (placeholders `{{PID}}`, `{{PROC_START}}`, `{{DEAD_PID}}`), in CI on macOS (self-hosted runner) and Linux (§12, 2026-10-08 CI minutes).
3. **Diff:** `scripts/diff-ccsessiond.sh` compares normalised `switchyard --once --json` against ccsessiond's `/v1/live` + `/v1/sessions` on the Mac (already running). The diff runs during phase 2 only. **Mac only:** ccsession has never run on Linux against the desktop beta, so a diff there would prove nothing. Linux correctness comes from the fixtures in CI (real `/proc` platform), research R2 and daily use.
4. **After a clean diff on the Mac**, ccsession is archived. Never run both long-term.
5. opencode and agy have no oracle. Their fixtures come from research R1 and real sessions, scrubbed.

## 5. Phases

Each phase has **automated gates**, which an agent runs and must pass, and **Arthur checks**, which are listed explicitly and kept short. A phase isn't done until both pass. No phase starts without Arthur's go.

| # | Phase | Automated gates | Arthur checks |
|---|---|---|---|
| 0 | **Spikes + research** (throwaway code under `spikes/`; nothing kept by default) | S1–S3 and R1–R3 reports written to `spikes/REPORT.md` with measurements | Read the report; approve the plan changes it implies (§12) |
| 1 | **Bootstrap**: repo, Cargo workspace, `tauri init`, `ui/` copied and stripped, transport seam, Backlog, CI (macOS + Linux: build, test, `cargo clippy`, `npm run build`) | CI green; the app opens an empty panel and dashboard on both OSes | Launch on Mac and Latitude: two windows appear, tray icon shows |
| 2 | **Claude reader + engine**: platform layers, Claude provider, engine with `prime()` | All fixtures pass on both OSes; schema validation; `diff-ccsessiond` clean on the Mac; first snapshot ≤ 2 s cold; owner pid set for both Mac instances | none |
| 3 | **Panel**: tiles, both skins, control strip with skin menu, filters, pins, dormant, archive, close button, Mac overlay, tray waiting count | UI tests on panel state; idle CPU measured with 5 live sessions (target ≤ 3% Mac) | Use it for a day: statuses match what the sessions are doing; waiting shows within 2 s. Then autostart it on the Mac and keep using it |
| 4 | **Open + resume**: Mac routing through the sidecar (both instances running, and a cold start of a quit instance), Linux desktop beta per R2, terminal resume for CLI sessions | Routing unit tests; exit-code mapping tests; resume command builder tests per provider | On throwaway sessions: open a work tile, a personal tile, a quit-instance tile, a CLI tile on each OS. Record the consent prompt wording |
| 5 | **opencode + agy providers** | Provider fixtures pass; tiles appear for live TUI sessions on both OSes | Start one of each; tiles show the right status; resume works |
| 6 | **Dashboard**: store, FTS search, projects and history, Needs-you, session drawer, the two settings tabs, config file + reload, classification | Golden tests per `/api` route; search finds by title, prompt and summary words; a config edit is picked up without restart | Click through each screen on Mac and Linux in light and dark |
| 7 | **Summaries**: command template per provider, Re-run, opt-in | Prompt/reply fixtures per provider; summary runs don't show up as sessions | Turn on for one project, Re-run, read the summary |
| 8 | **Cutover** | Switchyard autostarts on both machines; `doctor` passes | Approve each removal step |

**Phase 8 steps, each one confirmed by Arthur:**
1. Stop and remove the ccsessiond service and the ccdash-uplink service on the Mac. (SessionTiles.app is already gone, see §8.)
2. Write and run the Linode disable script: stop and disable `ccdash-server` and `cloudflared`, keep data and config, keep the hardening.
3. Archive ccsession and session-tiles on GitHub with a README pointer.
4. claude-dash stays private and frozen as the history record.

## 6. Spikes and research (phase 0)

| ID | Question | Pass looks like | If it fails |
|---|---|---|---|
| S1 | Mac overlay in Tauri: non-activating NSPanel (`tauri-nspanel` or custom AppKit via objc2), always on top, all Spaces, doesn't steal focus. CPU of the DJ Deck and Starship CSS animations in WKWebView | Behaves like today's panel; idle CPU ≤ 3% | Simplify the skin animations; if the panel behaviour itself fails, rethink the Mac panel only |
| S2 | TCC consent with the `claude-open` sidecar: a self-signed Tauri build spawns it with `CLAUDE_OPEN_DISCLAIMED=1`. Who is asked for consent, and what does the prompt say? Does a stable self-signed identity survive a rebuild? Does `tauri dev` (unsigned) prompt separately? | One prompt naming Switchyard; none after a rebuild with the same identity; routes to the right instance | Spawn the sidecar without `CLAUDE_OPEN_DISCLAIMED` so it is its own responsible process (today's session-tiles behaviour); the prompt then names `claude-open` |
| S3 | Linux: WebKitGTK 4.1 renders both skins and the dashboard; CPU on the Latitude; tray via AppIndicator on GNOME 46 Wayland | Renders correctly, acceptable CPU, tray shows | Lighter skin effects on Linux |
| R1 | opencode (`~/.local/share/opencode`) and agy (`~/.gemini`): where sessions, transcripts and any live state are stored; how to tell running from idle from waiting; resume command and cwd | A written format spec plus 2–3 scrubbed fixtures each | If there's no live state, status comes from process + transcript activity (document what's possible) |
| R2 | Claude desktop beta on Linux: record layout in `~/.config/Claude`, live-file entrypoint, whether `claude://` deep links route, and how its process tree looks | Format matches the Mac's, or the differences are documented; open works or is ruled out | Linux desktop sessions open in a terminal resume instead |
| R3 | Opening the system default terminal with a command in a cwd: macOS `.command` handler, Linux `xdg-terminal-exec` / `x-terminal-emulator` / Ptyxis or gnome-terminal on 24.04 | A command opens in the right cwd on both | Configurable terminal command in Settings |

## 7. Build from source (README)

- **macOS:** Xcode Command Line Tools (also builds the Swift sidecar), rustup, Node 24. One `scripts/setup-signing.sh` creates the local self-signed signing key as a PEM file (no keychain, trust or search-list change). `tauri build` runs unsigned; a post-build step signs the bundle with `rcodesign` and that key, applying hardened runtime and the apple-events entitlement to the app and, scoped explicitly, to `Contents/MacOS/claude-open` (S2). `scripts/build-claude-open.sh` builds `claude-open` from the pinned session-tiles tag into `app/binaries/`, first patching its embedded Info.plist to a Switchyard-owned bundle id, name and usage string so it never carries Session Tiles' identity (S2).
- **Linux (Ubuntu 24.04):**
  - `build-essential`, `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`, `libssl-dev`, rustup, Node 24.
  - The Latitude already has the runtime libraries, build-essential and Node; it still needs rustup and the `-dev` packages.
- **Both:** `npm ci && npm run tauri build`. Install from the build output. Autostart is toggled in Settings.

## 8. Interim (until phase 8)

- **SessionTiles.app can be removed now.** Arthur isn't using it in its current form, so nothing waits for phase 8. The new panel becomes his panel as soon as phase 3 passes (autostart on the Mac from then on). Nothing else changes until phase 8: Switchyard only reads Claude's files (plus the archive flag), so it coexists with ccsessiond and the uplink.
- The Mac keeps running ccsessiond and ccdash-uplink as they are. The Linode dashboard is frozen, not developed.
- The loose-ends chip (session-tiles disclaim commit, DASH-11) is now **required before phase 4**: the sidecar is the primary Open path, and `claude-open` is built from a tag that must include the disclaim fix. Commit, tag, then pin.
- No new claude-dash, ccsession or session-tiles features. Fixes only if something breaks.

## 9. Working rules for this project

- Nothing starts without Arthur's explicit go. Each phase gets its own go.
- The spec is locked. Gaps an agent finds are listed in its report, never filed or built unasked.
- Agents work in worktrees, never push, and run the phase gates. The parent merges and pushes after each step.
- Each phase ends with a short report:
  - what changed;
  - gate results;
  - the Arthur checks to run, as click-by-click steps;
  - open issues.
- Private repo for now; noreply email anyway, so it can go public later with a history check. The no-work-names rule applies only to the public session-tiles tag.

## 10. Risks

- **Undocumented formats change:** Claude Code, opencode and agy can change their files at any time. Mitigation: fixtures for every rule, `doctor` reports parse warnings, the provider layer isolates them.
- **Rust is new to Arthur:** mitigations are function names kept from Python, `PORTING.md`, and a small core.
- **The Mac overlay depends on a third-party crate** (`tauri-nspanel`) or custom objc2 code (S1). This is the one spike whose failure changes the architecture, so S1 runs first.
- **Mac Open depends on session-tiles:** `claude-open` is built from a pinned tag of a public repo Arthur also maintains. Bounded: 109 lines of Swift, frozen except for fixes.
- **GNOME/Wayland:** no always-on-top (accepted). The tray depends on an extension (present).
- **One app hosts both panel and dashboard:** a crash takes down both. Mitigation: autostart + single-instance + a restart on crash.

## 11. Resolved items

1. App identifier: `com.artcar12.switchyard`.
2. License: MIT.
3. `FINISH-PLAN.md` and Backlog doc-1 now point to this spec. The remaining DASH tickets close as won't-do at cutover.
4. Stack confirmed after four independent reviews (two for Tauri + Rust, two for keeping Python + Swift): Tauri 2 + Rust core + TS UI, scope trimmed as below.
5. Mac Open: the Swift `claude-open` sidecar is primary; objc2 Apple Events are a later optimisation.
6. Transport seam (REST-shaped `api(method, path, body)` over IPC behind a `transport` interface) stays.
7. Repo starts private.

## 12. Change log

- 2026-10-07: draft. §11 resolved (identifier, MIT, old plan docs replaced by pointers).
- 2026-10-07 (afternoon), after the four architecture reviews, decided by Arthur:
  - Mac Open: sidecar primary, S2 rewritten around it; DASH-11 disclaim commit is now a phase-4 prerequisite (§2, §3, §6, §8, §10).
  - Summaries v1: template + Re-run + stored text; nightly, budget and per-project cap out (§2, §3, §5 phase 7).
  - Settings: two tabs (Appearance, Live status) plus a hand-edited config file; classification/summaries/tags forms out (§2, §3, §5 phase 6).
  - Classification: rule + per-project flip only; `class_source`, ticket extraction and probe-dropping out (§2, §3).
  - Oracle diff on the Mac only; the Latitude diff is dropped (§4, §5 phase 2).
  - SessionTiles.app is removed now, not at phase 8; the new panel autostarts after phase 3 (§5, §8).
  - Repo private until someone asks (§3, §9).
  - Kept as is: the transport seam, the FTS5 store, TS types from Rust, one process for panel and dashboard, the provider trait as written.
- 2026-10-07 (evening): **approved.** Repo `artcar12/switchyard` created (private); phase 0 tickets SY-1.. filed in its Backlog.
- 2026-10-07 (night), **phase 0 findings** (`spikes/REPORT.md`). These are plan changes the findings imply. They are proposed only: the sections above are unchanged until Arthur approves. S3, R2 and the Linux half of R3 wait on the Latitude run; S1 CPU and S2 prompts wait on Arthur's Mac checks.
  - §7 signing (needs a decision): with the identity off the keychain search list and untrusted, `codesign` refuses it ("no identity found"), and fixing that is a security-setting change. Proposed: `tauri build` unsigned, then a post-build `rcodesign` step with a PEM key. That step applies hardened runtime and the apple-events entitlement to the app and, scoped explicitly, to `Contents/MacOS/claude-open`. Unscoped settings don't reach the nested binary.
  - §7/§8 sidecar identity (needs a decision): `claude-open` at the session-tiles tag embeds Session Tiles' bundle id, name and usage string in `__TEXT,__info_plist`, which is bound into the signature. Switchyard's copy needs its own, either through a build-time plist patch in `build-claude-open.sh` or through a session-tiles change.
  - §3 `trait Platform`: add `open_files(pid)` (or a flock probe) and process start times, which the opencode and agy `live()` need. Add process-matching exclusions for non-session subcommands.
  - §3 terminal resume (R3 confirmed on both OSes; Linux: `x-terminal-emulator -e <script>` → GNOME Terminal on stock 24.04, `xdg-terminal-exec` absent): write a self-deleting `/bin/sh` script that runs `cd` and then `exec` with an absolute argv[0], with every word single-quoted. Pass the script as the terminal's only argument: Mac `open <script>.command`, Linux per R3. While the script exists, show "opening…"; never auto-retry; only after ~2 min say the terminal hasn't started. No config.json terminal override on either OS. A terminal started from GNOME's session environment lacks nvm-installed `claude`/`opencode` on PATH, so §3 "Finding `claude`" is required, not optional.
  - §3 providers: read agy's SQLite through a private copy (stat, copy, stat again, retry), and read opencode's `mode=ro` in place. Filter summary runs by their private cwd. opencode non-bash "waiting": storage + log (decided 10-08).
  - §5 phase 3 (Mac panel):
    - Set `Builder::activate_ignoring_other_apps(false)` and the Accessory policy before `run()`. tao activates a Regular app before `setup`.
    - Use `PanelLevel::Custom(3)`, not `Floating`, which is 4.
    - A click in the native title-bar strip activates the app (S1 check, 10-08); tile clicks don't. Draw the title strip in the page with no title-bar hit area (or handle that mouse-down without activating), and repeat the title click in the phase 3 check. Spaces checks are waived (Arthur doesn't use Spaces).
    - Skin CPU is open: if S1's pending rows still miss 3%, simplify Starship's effects, pause animations when occluded or idle, or render the tiles natively. The S1 runs decide which.
  - §7 Linux: `setup.sh` also needs `pkg-config`, `curl` and `ca-certificates`. The WebKitGTK renderer fallback (`WEBKIT_DISABLE_DMABUF_RENDERER` / `WEBKIT_DISABLE_COMPOSITING_MODE`) may be needed. R3/S3 decide. S3 (Latitude): not needed there; default renderer fine.
  - §5 phase 3 (Linux panel), from S3: animated skins cost 17–22% of one core on the Latitude (still 0.23%), so the skin-CPU question applies on Linux too; the animation switch is the floor. Native Wayland ignores move, centre and always-on-top (resize works); XWayland honours them, if on-top is ever wanted there. The tray needs nothing beyond Ubuntu's default AppIndicator extension. A native popup menu must not be opened from inside a WebKit signal handler (nested GTK loop never returns); its position is relative to the decorated toplevel.
  - §5 phase 2 port: the desktop records' `postTurnSummary` now uses `needs_action`; ccsession still reads `needs_user`. Live files have new fields, listed in R2.
  - §3/§5 phase 2 Linux Claude provider (R2): records and live files match the Mac format. Differences: data dir `${XDG_CONFIG_HOME:-~/.config}/Claude` (one instance); `procStart` is `/proc/<pid>/stat` field 22 (starttime in ticks since boot; confirmed), so the Linux proc-start check is an exact compare with that field; an open, idle desktop session may have no live process until used, so "no live file" isn't "closed"; main process `/usr/lib/claude-desktop/claude-desktop` without `--user-data-dir`; one-hop owner chain. Linux Open for desktop sessions is `xdg-open claude://claude.ai/epitaxy/<id>`, which routes running and cold. On GNOME Wayland, a running app isn't raised (a notification chip appears), so phase 4's Arthur check should expect that.
- 2026-10-07 (night), decided by Arthur during the Latitude S3 run: the panel keeps session-tiles' bottom control strip and its skin button with a drop-down menu (§2 Panel row, §5 phase 3). S3 tries a native popup menu for it on Wayland. Same night: an animation on/off switch in the strip, after S3's Linux CPU numbers.
- 2026-10-08, decided by Arthur on the phase 0 report: (1) signing is `tauri build` unsigned + `rcodesign` post-build with a PEM key, no keychain or trust change (§7, §3); (2) Switchyard's `claude-open` gets its own identity by a build-time Info.plist patch in `build-claude-open.sh`, no session-tiles change (§7); (3) opencode "waiting" for non-bash tools comes from storage plus the shared log (bash and question exact from storage; other tools only on a log `asking` line). session-tiles `v0.1.0` (51ca7d3) is pushed and is the pinned tag.
- 2026-10-08, decided by Arthur: on Linux, skin animations default to off (SY-9); the skins stay as they are otherwise. Making animations cheaper is parked with findings and options in SY-10.
- 2026-10-08, phase 1 defaults picked where the spec was silent (change if wrong): config gains `projects_root` (default `~/Projects`, ccsession's project rule: first path segment under it) and `claude_dir` (default `~/.claude`, honouring `CLAUDE_CONFIG_DIR`); settings gain `autostart` (default off), since §7 toggles it in Settings but §2 didn't list it. Overrides are per project (`POST /api/override {key, class}`), per §2. Open, summary re-run and "Open config file" go through the same `api` seam (`POST /api/sessions/{id}/open`, `/api/projects/{key}/summary`, `/api/config/open`). Types are generated from Rust with ts-rs (stable; specta's per-command typing doesn't help a single string-routed command). S1 CPU: both skins 0.08% on the quick check, so the phase 3 skin-CPU question is now Linux-only (SY-10).
- 2026-10-08, decided by Arthur: his per-phase checks and fine-tuning items are batched at the end of the project (SY-12); agents keep implementing phases on the automated gates meanwhile and append each pending check to SY-12.
- 2026-10-08, phase 1 review: one seam for actions. Open, archive and config-open are api routes (`POST /api/sessions/{id}/open|archive`, `/api/config/open`), not separate Tauri commands; routes that need the app (sidecar, shell) are served through a host trait the app implements and passes into `api()` (phase 4). Dev builds use their own identifier (`com.artcar12.switchyard.dev`) so they never share the installed app's single-instance lock, login item or TCC identity. External links in the UI need an opener (phase 6).
- 2026-10-08, phase 2: the oracle diff (`scripts/diff-ccsessiond.sh`, its own throwaway ccsession v0.5.1 on a temp port and temp state; the installed ccsessiond is down and untouched) is clean on the Mac: 327/327 sessions and 4/4 live rows, 0 field differences beyond the documented normalisations. Real desktop records carry `postTurnSummary.needs_action` as text ("" or the action wording), not a boolean: `needs_user` = non-empty text or true, and the text is kept as `needs_action_text`. `switchyard --once --json` waits for the full index; `--prime-only` gives the fast first snapshot.
- 2026-10-08, phase 2 closed on its automated gates: after the engine review fixes the oracle diff is still clean (327/327 sessions, 4/4 live; `needs_user` differs on 126 rows, all N8, text `needs_action`); `--prime-only` 0.21–0.77 s; idle engine CPU 1.3% of one core (index stat/readdir 0.45%, process table 0.2%, live reads 0.1–0.2%), within phase 3's 3% budget, so the Claude scan stays as is. Owner pid for Claude-personal waits for that instance to run (SY-12).
- 2026-10-08, phase 3 default (change if wrong): the store's settings and user-meta tables are pulled forward from phase 6, because the panel's skin, overlay, animation switch and pins have to survive a restart. Phase 6 adds the index and FTS5 to the same DB.
- 2026-10-08, phase 3 defaults (store and archive; change if wrong): the api takes a context, `api(&Ctx, method, path, body)` with `Ctx { snapshot, store, host }`; `Host` is the trait phase 4 extends (open, open config), and today it only asks the engine for an index re-read. Pins list longest-pinned first. Archive errors outside ccsession's set (permissions, other I/O) answer 500 `archive_failed`; a record that isn't UTF-8 (BOM, UTF-16/32) is refused as unreadable, as the reader decodes it; the re-read is requested even when the flag was already set, as ccsessiond does. `autostart` is stored, but the login item stays its source of truth. The Mac overlay follows the stored setting (read on the main thread at launch and after each settings save), never a GET answer.
- 2026-10-08, phase 3 panel defaults (change if wrong): the skin menu is HTML, not native (S3: a GTK popup opened from a WebKit handler hangs and is offset on Wayland); the strip's filters persist per window in localStorage (Settings has no field for them); the panel's standby slider is its own, separate from `hide_idle_after_s`; error tiles are magenta and sort after busy; a provider tag shows only when more than one agent is present; clicking a tile calls open, a stub until phase 4.
- 2026-10-08, phase 4 defaults (change if wrong; the first is for Arthur to confirm): clicking a live CLI tile doesn't start a second resume (it would share the transcript and Switchyard can't raise the existing terminal); it answers 409 `already_running` and the panel shows a notice. A session Switchyard just resumed is refused for 20 s (up to 2 min while its script waits). `OpenResponse` is `{ok, via: desktop|terminal, instance, launched, pending}`; `pending` is a token for a terminal resume, and `GET /api/opens/{token}` answers `waiting`, `started` (the script is gone) or `stalled` (still there after 120 s), 404 for an unknown token (SY-15.3). Found agent paths are stored in config.json under `provider_paths`, rewritten in place keeping the file's key order; a stale path is searched again. claude-open is run with `--data-dir <owner> [--pid] --url claude://claude.ai/epitaxy/<id>` and `CLAUDE_OPEN_DISCLAIMED=1`, 60 s limit; without an owner, 409 `not_openable` (no unrouted fallback); a missing sidecar answers 503 `claude_open_missing`.
- 2026-10-08, phase 5 opencode defaults (change if wrong): config gains `opencode_dir` (default `${XDG_DATA_HOME:-~/.local/share}/opencode`) and `summary_dir` (default `<app data dir>/summaries`, the private cwd summary runs use, phase 7). opencode's SQLite is opened `mode=ro&readonly_shm=1`: plain `mode=ro` let SQLite rebuild the wal-index inside opencode's `-shm` (it did once, on the first real-data run; the db and -wal were untouched). The placeholder title "New session - …" counts as no title; `turns` counts user messages; non-session subcommands are R1's list plus `auth`, `upgrade`, `uninstall`, `import`, `completion`, `agent`. With opencode installed the process table is read every 2 s (its live detection needs it), which takes the engine's idle cost from about 1.3% to 2.4% of one core on the Mac. SY-17 cut the read to about 1 ms (median of 51, release): one sysctl or /proc stat pass gives every process's pid, ppid, start and kernel name, and argv, exe and cwd are read only for names in `AGENT_NAMES` (Claude, claude-desktop, opencode, opencode.exe, agy, node, bun). Any other process gets one argv read the first time a table sees it, cached per (pid, start, name), which catches symlinks and `exec -a`; a process that renames its argv[0] to an agent's name after that first look is missed. Idle engine CPU with opencode installed is then 1.0–1.4% (was 2.8–3.2%, 60 s, release harness, 4 live).
- 2026-10-08, phase 5 agy defaults (change if wrong): config gains `agy_dir` (default `~/.gemini/antigravity-cli`); agy's index re-reads every summaries row when its DB changes and diffs them (deletions become removals); `created` is the transcript's first line, `status_since` is when the provider first saw the status; an unreadable steps DB that never was readable shows `unknown`; `--conversation` in argv names a session only for a process holding no presence lock. Both CLI providers drop summary runs by `Config::summary_dir` (one dir for all providers, phase 7 runs there). Not built: R1 §4.5 (a live sub-agent counts as busy for its parent; never observed).
- 2026-10-08, phase 6 dashboard defaults (change if wrong): a project's class, latest session and last activity come from its most recently active session, where a live session's activity is the latest of `last`, `status_since` and `started`; live sessions with no index row count toward their project, and stale live rows give no live counts. PRs are one PR when their urls or their repo and number match. `GET /api/sessions/{id}?provider=&prose=0` is the drawer's session: `provider` picks between two agents' sessions with the same id (400 if unknown), `prose=0` skips the transcript read. Turns: the newest 200, each cut at 4,000 characters, 60,000 in all, `prose_omitted` counting the rest; Claude and agy transcripts are read on from where the last read stopped (rewrites detected by a hash of the first 4 KiB and the 256 bytes before the cached offset), lines over 4 MiB are skipped and counted; a missing transcript is no turns, not an error. The drawer re-reads turns only when its session's own row changes. `hide_idle_after_s` hides idle, unpinned sessions from the dashboard's live list ("N quiet idle hidden"); the panel keeps its own standby setting. Appearance gains a Start at login switch (`autostart`, spec §7).
- 2026-10-08, phase 6 search defaults (change if wrong): store migration 2 adds `search_session`, `search_fts` (FTS5, `unicode61 tokenchars '-_'`, kept in step by triggers) and `search_state`; a missing table or older search version is rebuilt from the snapshot. Indexed text: title, first and last prompt, project, branch, summary, and the user meta's tags and note (a project's note finds the project); account and provider are facets only. Control characters are stripped on insert. Every query word must match, the last also as a prefix; ranking is bm25 (title and project weighted highest), then recency; the user's words are quoted, so FTS syntax never errors. Snippet marks are U+0002/U+0003. `limit` defaults to 50 (max 200), project hits at most 8; without a store both routes answer empty. The app syncs the index on its own thread from each changed snapshot, diffed by (provider, id) and hashed; it removes rows only for providers that have merged a full scan (`FullIndex`, set after the snapshot swap), so a failing provider never blocks another's removals. A sync that changes text, class or account emits `changed("search")`. The store runs in WAL with `synchronous=NORMAL` (a power cut can lose the last commits, not corrupt the DB). The app log records api routes without their query string. Timing: worst query about 12 ms on 1,000 invented sessions (release); real data 474 sessions, index built in 25 ms, worst query 2.6 ms.
- 2026-10-08, phase 6 config file and class flip defaults (SY-18.2; change if wrong):
  - Reload: the engine stats `config.json` every `INDEX_POLL` (2 s; mtime, size, inode) and applies an edit that checks out at its next tick, without a restart. Class keys reclassify in place. A change to a key the providers read (paths, account labels) builds new providers in one job on the index thread (their constructors stat the new paths, so a hung mount can't stall the live tick), which also runs their full scan; the old ones keep the live reads and rows meanwhile, and the merge swaps the new ones in, handing over each live session's `status_since`. A build that panics keeps the old providers and is tried again after 4 s, doubling to 5 min; a newer provider-key edit tries at once. A scan still running past the index timeout (60 s) when a newer provider-key edit's build can start (not paused) is abandoned with its thread, so reverting a bad path never waits for a restart; one abandoned thread at a time (while it runs, a later stuck scan is waited for and reported in the engine's errors), and the scan after an abandoned one is a full one, since the abandoned scan took the providers' scan state. `provider_paths` rebuilds nothing: the providers are built without it, and the opener reads it from the file at each open, so Switchyard's own writes there cause one re-read and no loop.
  - Fallbacks: an edit with problems keeps the last config that checked out; an engine started again after a panic starts from that one. Each text that checks out is copied to `config.last-good.json` beside `config.json` (written atomically, removed when `config.json` is gone), and a cold start over a file with problems starts from that copy (the defaults when there is none), with the banner showing the problems. A missing file is the defaults, but only when it is still missing at the next poll (an editor's save by rename leaves a moment with no file). A file with problems whose mtime is under 1 s old is read again at the next poll before its problems count (an in-place truncate-and-write save). A symlink to a missing file is a problem.
  - Errors: the problems (one line, joined by "; ") are logged once per distinct text, with an "ok again" line when fixed, and `GET /api/live` carries them as `config_error` (absent when none); the dashboard shows a banner with "Open config file".
  - `switchyard doctor [--config FILE]` checks `config.json` in the app's data dir, and the dev build's (`com.artcar12.switchyard.dev`) too when it exists, printing each path, and runs the provider checks with the first of them that exists (named); it names each problem on its own line (JSON, keys set twice at any depth, unknown keys with a typo hint, types, enum names, relative paths, empty names, repo names with a slash, tag colours, `max_input_chars` 0) and exits 1 when there are any; a provider failure still exits 0. The config has no regex or glob fields.
  - Override: `POST /api/override {key, class}` stores the flip in the store's `class_override` table (one row per project key, per machine; `class: null` deletes the row) and hands the whole set to the engine (just this change on the engine's set, when the set can't be read back), which applies it over the base rule at its next tick (`classify::class_of`; a session with no project is never flipped). The app loads the stored flips at launch, so they survive a restart; when that read fails it is reported and the engine tries it again every 2 s. `/api/projects`, `/api/projects/{key}` and `/api/sessions/{id}` classify with the stored flips over the engine's current config, so a flip set or cleared shows (`override`, and the class) at once, before that tick; when the flips can't be read they answer the engine's class. Without a store the request is accepted and not kept, as settings.
  - `switchyard --once` reads with the default config, not the file: it is the oracle diff harness.
- 2026-10-08, phase 7 summaries defaults (change if wrong): the opt-in switch is per project and lives in the store (migration 4, `project_summary`: `enabled`, off by default, and the stored topic), set with `PUT /api/projects/{key}/summary {enabled}` from a Summaries switch on the project page; turning it off keeps the stored summary, refuses new runs (409 `not_enabled`) and drops the project's open items from Needs-you. `POST /api/projects/{key}/summary` answers at once with `SummaryStatus {enabled, running, started, failure}` and runs on its own thread, never on the async runtime or the engine thread; a second POST while one runs answers 409 `already_running` and starts nothing. Run state is kept in memory per project (running since, or the last failure `{code, error, at}` until the next run), shown in `ProjectDetail.summary`; a run's end emits `changed("summary")` and the project page also polls every 2.5 s while one runs. Templates (`summary_templates` in config.json, read at each run): one line split like a simple shell command with no shell and no expansion (single quotes literal, `\"` and `\\` inside double quotes), `{prompt_file}` and `{dir}` as whole words, each filled as one argv entry; the prompt always goes on stdin too. Built-in templates, merged in for providers the file leaves out and written into a new config file, taken from each CLI's `--help` and never run by the tests: `claude -p --output-format json --tools "" --no-session-persistence --strict-mcp-config` (no built-in tools, no MCP servers, no transcript saved; the quoted `""` is one empty argument), `opencode run --pure --agent plan` and `agy --mode plan --sandbox -p "Read the file prompt.txt in the current directory and do what it says. …"` (agy's `-p` always takes a value and agy then doesn't read stdin, so agy reads the prompt file from its run dir with its read tool; session text stays out of argv. Arthur's M13 runs failed with exit 2 on `agy -p --mode plan --sandbox`, where agy took `--mode` as the prompt, and on a trailing valueless `-p`, 'flag needs an argument'; the instruction form passed M13 on 2026-10-08). An empty template means off everywhere (the run, `check_config`, `doctor`); a non-empty one that doesn't parse is a config problem. agy runs every summary whenever its template is set, whatever provider the project's sessions use (`summaries::PREFERRED`; Arthur's pick, 2026-10-08, replacing a Claude-only default); only with agy's template emptied does a run fall back to the newest session's provider with a template, then any with one. The risk of the opencode and agy templates: plan mode leaves those agents their read and web-fetch tools, opencode documents no `run` flag that denies bash, and both restrictions are unverified until a first real run, so a session's text could talk the agent into reading files or fetching URLs (the prompt's "don't use tools" is the only other guard; an inline-config env var was not relied on, as it can't be checked without a run). Those two also still save each run's session in their own stores (Claude's runs don't); Switchyard hides them by `summary_dir` and leaves them in place. The prompt is the newest 30 sessions' details and newest turns within `max_input_chars`, marked as data, not instructions (`<session` tags inside session text are defused). The reply asked for is one JSON object `{summary, highlights, open_items[{text, kind, waiting_on, since}], decisions}`; Claude's JSON envelope is unwrapped (model from its own `model` field, else the `modelUsage` entry with the most output tokens; `is_error` or an `error…` subtype is 502 `provider_error`, with or without a `result`), a code fence or prose around the object is tolerated (an object followed by trailing text too), a null list or a plain-string open item is read leniently, plain prose becomes the summary, anything else is 502 `unparsable_reply`. Runs read the engine's current config (the one its providers drop summary runs by; a `summary_dir` edit rebuilds them). Each run gets a fresh `<summary_dir>/switchyard-runs/run-<pid>-<seq>-<n>` (0700, the prompt file 0600) as its cwd, holding a `.switchyard-run` marker file; `switchyard-runs/` is Switchyard's own, so a `summary_dir` shared with other things never has its entries touched. The run dir is removed after every run, failed ones included, because it holds session text; failures keep their code and a stderr excerpt instead. Dirs left by a crash are removed once their marker is older than twice the limit; only real dirs named `run-*` that hold the marker are ever removed (not links, not unmarked dirs), and never a dir one of this process's runs still holds (kept in memory, whatever the marker's wall-clock age). The program runs in its own process group; when it ends, after a normal exit too, what is left of the group gets SIGTERM, 2 s, then SIGKILL. That reaches the group only: a process that calls `setsid` escapes. The 300 s limit covers the whole run (prompt, program search and program; the program gets what is left, then its group is killed: 504 `timeout`). A run still "running" 60 s past the limit outside its program (a hang before the program started, or in the store) counts as a 504 `timeout` failure and a new run may start; while its program runs it is never given up, so a new run can't start beside a live program. Both limits run on the monotonic clock, which on macOS stands still while the machine sleeps. A given-up run's result is not recorded once a newer run has started, and saves are serialised, so it can't store over the newer summary. Other codes: 503 `binary_missing` (the program isn't found; for the preferred provider (agy) the message says to set `summary_templates.agy` to `""` to use another provider, rather than falling back on its own, so a missing agy is noticed: the provider's own program is found as Open finds it; another name, a wrapper, is searched for the same way but never stored in `provider_paths`; the program's dir goes first on the run's PATH so an npm CLI finds node), 503 `not_executable` (found, but permission denied), 500 `start_failed` (any other spawn error), 502 `exit_nonzero`, 502 `reply_too_large` (the reply reached the shared 64 KiB output cap: the spawner keeps at most that much, so a reply of exactly 64 KiB can't be told from a cut one and counts as too large), 409 `no_template`, 500 `template_invalid`/`config_invalid`/`run_failed`/`store_failed`, 501 `summaries_unavailable` without the app. The project page shows a refused Re-run or switch inline with its code, as it shows run failures. The Claude provider now drops sessions whose cwd is under `summary_dir` too (index and live), as opencode and agy already did.
- 2026-10-08, CI minutes (SY-20): the account's Actions allowance (GitHub Free, shared by its private repos) ran out and builds won't be paid for. CI's macOS leg now runs only on a manual `workflow_dispatch` (both legs); pushes to `main` and PRs run Ubuntu only, and docs/backlog/spikes-only changes skip CI. Every check is kept. A PR no longer proves macOS; the manual run (before a release, after macOS, sidecar or bundling changes) and local Mac builds do. A self-hosted runner on the Mac would restore per-PR macOS at no cost; not set up.
- 2026-10-08, CI self-hosted Mac (SY-21), asked by Arthur: the macOS leg runs on a self-hosted runner on his Mac (LaunchAgent, label `switchyard`, its own HOME) on every push and PR again, at no Actions minutes. A manual run can pick GitHub's `macos-latest` when the Mac is away. The Mac must be on and logged in, or the macOS job waits. Per-PR macOS is x86_64 (Intel Mac); arm64 only on a hosted manual run. The runner runs repo code as his user; its own HOME/CFFIXED_USER_HOME redirects default paths but is not a boundary. Fine while the repo is private with no fork PRs; revisit before it goes public.
- 2026-10-08, one CLI login (Arthur): the Claude Code CLI can be logged in to one account at a time, and on Arthur's machines it is always his personal account. So all CLI sessions share one `cli_account` label and one `claude_dir`, and class comes from the project (`work_repos`), not the account. Resuming a CLI session runs `claude --resume` under the account the CLI is logged in to now, whatever account the session first ran under: a work-repo CLI session continues on the personal account. Switchyard can't tell or route this (transcripts don't record the account), and doesn't try; only desktop sessions are routed to their own account (the owning instance, via `claude-open`).
- 2026-10-09, open items name their sessions (SY-26), asked by Arthur: a Needs-you open item only linked to its project, and the project page's items opened nothing. The summary prompt now asks each open item for `"sessions": [n…]`, the prompt's own session numbers; the parser maps them to `{id, provider}` of the sessions sent (newest first, each once; numbers that name no session sent, non-integers and other values are dropped), stored as `TopicItem.sessions` (`serde(default)`, so summaries stored before read with none). Needs-you shows one row per summarised project, not one per item (Arthur: "shouldn't list the same project 7 times"): its wait is the oldest dated item's, it shows the item count, the decision count and the first decision (else the first item), and a `+N more` toggle lists the rest. Defaults (change if wrong): an item's text opens its newest named session in the drawer; on the project page each item gets up to three Session buttons; undated project rows sort after dated ones, those with a decision first.
- 2026-10-12, asked by Arthur: the panel gains a tile size setting (S/M/L, SY-27), a text size setting (SY-28) and a font choice (SY-29), and the five remaining session-tiles skins come forward from the v2 list, one ticket each (Classic SY-30, Cyberpunk SY-31, Medieval Hall SY-32, Reactor Control Room SY-33, Retro Arcade SY-34). This replaces §2's "Skins other than DJ Deck and Starship" exclusion.
- 2026-10-12, asked by Arthur: SY-35 spikes basing the panel's "last used" (standby window, tile clock) on the last message instead of process or focus times.
