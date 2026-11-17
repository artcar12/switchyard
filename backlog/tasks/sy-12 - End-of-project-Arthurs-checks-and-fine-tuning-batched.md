---
id: SY-12
title: 'End of project: Arthur''s checks and fine tuning (batched)'
status: To Do
assignee: []
created_date: '2026-10-08 04:15'
updated_date: '2026-11-17 01:05'
labels: []
dependencies: []
priority: low
ordinal: 16000
---

## Description

<!-- SECTION:DESCRIPTION:BEGIN -->
Arthur decided on 2026-10-08 to batch his manual checks and the fine-tuning items at the end of the project, and to have agents implement everything that doesn't need him first. This ticket collects them. Agents append to the list as phases finish; Arthur runs it once at the end. Each item names the command, what to look at, and the result to record.
<!-- SECTION:DESCRIPTION:END -->

## Acceptance Criteria
<!-- AC:BEGIN -->
- [ ] #1 Every pending Arthur check from spec §5 phases 1–7 is listed here with its command and what to look at
- [x] #2 S2 run-arthur.sh (TCC prompt wording, rebuild re-prompt, tauri dev) is run and recorded in spikes/REPORT.md, then SY-3 and SY-1 close
- [ ] #3 Each fine-tuning item deferred during the project is listed with its source (ticket or spec §12) and either done or explicitly dropped by Arthur
<!-- AC:END -->

## Implementation Notes

<!-- SECTION:NOTES:BEGIN -->
Initial list (2026-10-08):
- S2 (SY-3): ~/Projects/switchyard/.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/run-arthur.sh from Terminal.app, both Claude instances open (10 min). Keep that worktree.
- Phase 3 Mac panel: title-bar click must not activate the app (S1 finding; spec §12). Spaces waived.
- SY-10 (lighter Linux animations) stays parked unless Arthur picks it up.
- Cleanup Arthur listed for himself: opencode test sessions, agy test conversations and trustedWorkspaces entries, leftover Terminal window and iTerm instance from phase 0.

Phase 1 (SY-11), on the Mac and the Latitude: with Node 24 on PATH, run `npm ci && npm run tauri build` from the repo root (or install the bundle from target/release/bundle/), then launch. Look for: dashboard and panel windows appear; tray icon shows; tray menu Show panel, Open dashboard and Quit each work; a second launch focuses the first. The Mac tray title is hidden at 0 (tooltip says "0 waiting").

Phase 3 Mac overlay and tray (SY-14.3, SY-14.4): turn Overlay on in Settings > Appearance, panel visible, Finder frontmost. Click the panel's top bar, drag the panel by it, click a tile: the menu bar must still say Finder after each. Drag a Finder window over the panel: the panel stays on top. Turn Overlay off: a normal titled window returns. With a session waiting, the menu-bar number appears within 2 s and is gone at 0. Latitude: the tray label shows the waiting count.

Phase 2 (SY-13 AC4): with both Claude desktop instances running, from the repo root run: cargo build --release -p switchyard-cli && target/release/switchyard --prime-only --json | python3 -c 'import json,sys,collections as c; s=json.load(sys.stdin); n=c.Counter((r["account"], r["owner"] is not None and r["owner"].get("pid") is not None) for r in s["sessions"] if r["kind"]!="cli"); print(dict(n))'. Look for: each account label has its rows with True (pid set). Only counts are printed.

Correction to the phase 2 owner pid command above: use this one instead. cargo build --release -p switchyard-cli && target/release/switchyard --once --prime-only --json | python3 -c 'import json,sys,collections as c; s=json.load(sys.stdin); print(c.Counter((r["instance"], r["owner"] is not None and r["owner"].get("pid") is not None) for r in s["sessions"] if r["kind"]!="cli"))'. Look for: each desktop instance's rows counted under True (pid set). Today Claude-personal shows False because it wasn't running.

Phase 3 panel (SY-14.1, 14.2, SY-8, SY-9), Mac and Latitude, real app: both skins render live tiles; the skin menu opens next to its button and switches skin (on GNOME Wayland too); ANIM off and nothing moves (Latitude starts with it off); the knob and wheel turn the right way with natural scrolling; the close button hides the panel and tray > Show panel brings it back; with Overlay on, dragging the header moves the panel and the header buttons still click. Then the spec §5 phase 3 day of use: statuses match what the sessions do, waiting shows within 2 s; then turn on autostart.

Addition to the phase 3 overlay check: after clicking a tile and after dragging the panel's top strip, type a few characters. They must still go to the app you were typing in (Terminal or an editor), not to the panel. S1 only checked activation; this checks keyboard focus.

Phase 4 sidecar (SY-15.2), Mac, once: run scripts/setup-signing.sh (creates the PEM key under ~/.local/share/switchyard-build/signing and installs rcodesign 0.29.0 there; no keychain or trust change; a few minutes). After that, npm run tauri build gives a signed bundle with claude-open inside. The S2 TCC run (SY-3, run-arthur.sh) is still the check that matters for consent wording.

Phase 4 open and resume (SY-15.1), throwaway sessions only. Mac, signed build with the sidecar: click a desktop tile from each Claude instance and confirm the right account opens; record the Automation prompt wording verbatim. Click an ended Claude CLI session: Terminal opens in its cwd running claude --resume, the .command file is gone from $TMPDIR/switchyard, config.json gains provider_paths.claude_code. Settings > Open config file opens it in TextEdit. Latitude: open a desktop tile (expect GNOME's notification chip), resume a CLI session, open the config file (note which app xdg-open picks for .json). DECISION for Arthur: clicking a live CLI tile shows "already running" instead of opening a second resume (spec §12); keep or change.

Phase 5 opencode (SY-16.1): start an opencode TUI in a throwaway dir. Its tile shows busy while it works, waiting when it asks (a bash permission, a question, and a non-bash permission such as write), idle when done; after quitting, the row shows as ended. Resume from the dashboard opens opencode -s <id> in its cwd.

Phase 5 agy (SY-16.2): start an agy session in a throwaway dir. Its tile shows busy while it works, waiting when it asks for approval, idle when done; after quitting, the row shows as ended. Resume from the dashboard opens agy --conversation=<id> in its workspace.

Phase 4 opening state (SY-15.3): with iTerm closed, click a CLI tile; it shows a dashed outline and 'Opening…'. Leave it for 2 minutes; a hint says the terminal didn't start.

Phase 6 dashboard (SY-18.3), by eye, light and dark: the session drawer's conversation (You/Agent runs, 'N earlier turns not shown', '(cut)'); a project page's timeline and branches; the 'N quiet idle hidden' note on the dashboard; the Start at login switch in Appearance (release build: toggles the login item; turn it back off if you don't want it).

Phase 6 config and flip (SY-18.2), Mac: with the app running, create or edit config.json (Settings has an 'Open config file' button) and change work_repos; tiles' classes change within about 2 s. Save a typo; the dashboard shows a red banner naming the problem; fix it and the banner clears. Flip a project to W/P on its page, restart the app, and the flip is still there. Run 'switchyard doctor' after the typo: it names the problem and exits 1.

Phase 7 summaries (SY-19.1), Mac: on one project's page tick Summaries, click Re-run, wait (up to 5 min), read the summary and its provider, model and date. Default is claude only, run with no tools and no saved session (claude -p --output-format json --tools "" --no-session-persistence --strict-mcp-config). Check: no new session tile or project appears for the run, and no new transcript under ~/.claude/projects for it. opencode and agy summaries are off unless you write their template in config.json (plan-mode examples in spec §12; their tool limits are unverified and opencode's plan mode still allows read and webfetch). Decide: keep claude-only as the default?

Phase 2 leftover (SY-13 AC4 / SY-13.4 AC3): with both Mac Claude instances open, I run the owner count again (counts only) — just leave both open once and tell me.

Arthur's decisions, 2026-10-08: D1 keep (a live CLI tile answers already_running); D2 add opencode and agy default summary templates (done: plan mode, agy also --sandbox); agy is the default summary provider, running every summary while its template is set (done: summaries::PREFERRED); D3 keep the last good config across restarts; D4 no changes to the spec §12 defaults.

M2 passed. 2026-10-08, M2 (Arthur, Mac, release build, both Claude desktop instances running): live desktop rows 11 of 11 have owner pid and data_dir set; 10 resolve to the default-dir instance and 1 to the --user-data-dir instance, matching the claude processes' ppid chains (10 and 1). Counts only, from switchyard --once --json.

M3 passed (Arthur, Mac, release build): both skins render live tiles, skin menu opens by its button and switches, ANIM off stops motion, knob and wheel turn the right way with natural scrolling, close hides and tray > Show panel restores. Closes SY-14.1 AC3.

M4 passed (Arthur, Mac, release build): overlay non-activating on top-bar click, drag and tile click; keystrokes go to the frontmost app; panel stays on top; Overlay off restores the titled window. Closes SY-14.3 AC1.

M5 passed (Arthur, Mac, release build): waiting count appears within 2 s and clears on answer. SY-14.4 AC3 still needs the GNOME tray (L1).

S0 and M1 passed (Arthur, Mac). Closes SY-11.3 AC2; SY-11 AC2/AC3 need L1.

M6 passed. 2026-10-08, Arthur's M6 on the Mac (release build, signed claude-open inside): a desktop tile from each Claude instance opened the right account's window on that session. No Automation prompt wording was reported.

M7 passed. 2026-10-08, Arthur's M7 on the Mac (release build): Open on an ended Claude CLI session in the dashboard opened Terminal in its cwd running claude --resume. Note: the panel shows live sessions only, so ended sessions are resumed from the dashboard (checklist wording corrected).

M8 dropped: on the Mac .command opens in Terminal, which runs the script at once, so the 2 min stall can't be produced; the stall hint is covered by core and ui/src/opening.test.ts tests and isn't in spec §5. M9 and M10 passed (Arthur, Mac): opencode and agy tiles show busy, waiting, idle and ended, and resume works from the dashboard. Closes SY-16.1 AC2 and SY-16.2 AC3.

M11 passed (Arthur, Mac, light and dark): drawer, project timeline and branches, quiet-idle note, ⌘K search.

M12 passed. 2026-10-08, Arthur's M12 on the Mac (release build): Settings > Open config file opened config.json; adding a repo to work_repos reclassified its tiles within about 2 s; an invalid edit (unquoted array item) showed the red banner 'config.json has problems and wasn't applied: not valid JSON: expected value at line 9 column 18' with the last good config still in use, and fixing it cleared the banner; a per-project flip survived quit and reopen.

M13 passed. 2026-10-08, Arthur's M13 on the Mac (release build): with the agy template 'agy --mode plan --sandbox -p "Read the file prompt.txt …"' (7c411c0), Re-run produced a summary showing provider agy, model and date; no new tile or project appeared for the run. Two earlier attempts failed with exit 2 (agy took --mode as the prompt; then 'flag needs an argument' for a trailing -p), fixed in cab633d and 7c411c0.

M14 (Start at login, log out and in) deferred by Arthur on 2026-10-08. Phase 8 step 1 (stop ccsessiond and ccdash-uplink on the Mac) was gated on it; it needs M14 or Arthur's explicit waiver first.

S2 run done 2026-10-08: SY-3 AC1/3/4 met. Signed-prompt wording not captured (AC2), so that waits on Arthur. Automation grants left on his Mac: Switchyard S2 -> Claude, Terminal -> Claude.

2026-10-08: C1 (opencode/agy phase-0 test sessions and agy trustedWorkspaces entries) and C2 (leftover Terminal window, iTerm instance) done by Arthur. SY-3 and SY-1 closed.

Phase 8 step 1 done 2026-10-08 (Mac): Arthur waived M14 for this step (M14 itself stays open). scripts/cutover/mac-remove-old.sh --apply stopped com.github.artcar12.ccsessiond and com.github.artcar12.ccdash-uplink and moved both plists to ~/Library/LaunchAgents.switchyard-cutover/; nothing deleted. Switchyard (release build in /Applications) was running throughout. The run exited 1: ccdash-uplink still showed loaded right after bootout; a recheck seconds later showed both loaded=no and no old processes. The script now waits up to 5 s for bootout before its final check. Undo: move both plists back to ~/Library/LaunchAgents/ and run launchctl bootstrap gui/$(id -u) <plist> for each.

SY-26 check: in the app, switchyard project page > Re-run summary. Dashboard Needs-you should show one switchyard row (count, decisions, +N more); click an item's text and its session drawer opens; project page Open items show Session buttons. Record: rows grouped yes/no, items with session links n of total.

Phase 8 step 2 done 2026-10-09 (Linode), verified 2026-10-12 without sudo. Arthur ran ssh -t git@45.56.115.225 'sudo bash linode-disable.sh --apply' on 2026-10-09 at 12:13:50 UTC (a 6 s login; /etc/systemd/system/multi-user.target.wants changed at 12:13:55), right after the dry run. State on 2026-10-12: ccdash-server and cloudflared both LoadState=loaded ActiveState=inactive UnitFileState=disabled; no ccdash or cloudflared processes. Fingerprints readable without root match the dry run: /etc/cloudflared files=2 bytes=675 newest=1791384918, /opt/ccdash files=2196 bytes=46736157 newest=1791389006. The apply output itself wasn't saved anywhere, so the exit code and the 'fingerprint changed' note can't be read back. dash.homelifeintelligence.com still answers 302 to the Cloudflare Access login (Access sits at the edge, ahead of the tunnel). Undo: ssh -t git@45.56.115.225 'sudo systemctl enable --now ccdash-server cloudflared'.

Optional Arthur check for step 2 (read-only, a dry run changes nothing): ssh -t git@45.56.115.225 'sudo bash linode-disable.sh'. Look for: both units active=inactive enabled=disabled; /var/lib/ccdash files=8 bytes=5569301 newest=1791479213 and /etc/ccdash files=1 bytes=279 newest=1791384914 (the Oct 9 dry run's values; these two paths need root). Record: match yes/no.

Phase 8 checklist (spec §5) as of 2026-10-12: step 1 (Mac: ccsessiond, ccdash-uplink) done 2026-10-08; step 2 (Linode: ccdash-server, cloudflared) done 2026-10-09; step 3 (archive ccsession and session-tiles on GitHub with a README pointer) not started, needs Arthur's go; step 4 (claude-dash stays private and frozen) nothing to do. Phase 8 gate still open: Switchyard autostarts on both machines (M14 deferred; Latitude not checked) and switchyard doctor passes.

S2 note 2026-10-12: the agent worktree agent-ab5c302efcacf1d3b (signed builds, identity, results/run-20261008-*) no longer exists; a re-run would rebuild from scratch with build-all.sh. run-arthur.sh's default-data-dir mismatch (probe label '(default) Claude' vs the full Work path) is fixed on branch fix/s2-default-data-dir. It didn't change the recorded S2 results: REPORT.md already read the preprobe and pids from the raw rows.

SY-22 check (Mac, build from main after 81b7687): in a Claude Code session, ask Claude to run a 2-minute background command (e.g. 'run sleep 120 in the background and tell me when it finishes'). After its reply, the tile shows BUSY (not IDLE) until the command finishes, then IDLE. Record: busy while running yes/no, idle after yes/no.

SY-27..29 check (Mac, build from main after 4f15ddc; Latitude later): show the panel, click the palette button at the right end of the bottom strip (under SKIN). The menu has Skin, Tile size (S M L), Text size (100 115 130 150%) and Font. (1) DJ Deck, click S: three columns at the default width, shorter tiles; title, status, project, tags and clock readable and inside each tile. (2) Starship, S then L: the same; a busy tile's ENGAGED and lights stay inside the tile. (3) 150% in both skins at S/M/L: long titles stop at 3 lines with an ellipsis, the strip may wrap to two rows, the header doesn't change. (4) Font: Geist, Geist Mono, System, Serif, Monospace in both skins, then Skin default restores today's look. (5) Make the panel window as small as it goes, 150%, open the menu: it stays inside the window and every choice can be clicked. (6) Settings > Appearance: change all three, Save, the open panel updates. (7) Quit and relaunch: choices kept. Record: per step ok / what's wrong. Note: a busy Starship tile with two source tags at the default size now hides its chase lights rather than pushing its tags past the tile edge (accepted change).

SY-30 Classic (by eye): pick CLASSIC in the skin menu; tiles, header and strip look like session-tiles' Classic in both light and dark (System appearance and the app's Theme setting); every status is told apart; the skin menu's group separators show in light mode; animations off changes nothing visible (Classic has none); S/M/L and the largest text size don't overflow. Also check Starship at 150% text for overflow (possible pre-existing).

SY-23 tag legend (by eye): with sessions from two Claude instances or accounts, open TAGS in the strip: each tag listed once with what it stands for, in the tile's colour (try Classic too, light and dark); hover a tagged tile: the Tags: line names each tag and the second line no longer repeats the letters; dashboard Settings > Panel tags shows the same list with the report time; hide the panel for over 10 minutes and the dashboard says the report is old (closed, hidden or not running), and is current again straight after showing it.

SY-24 classes move (Arthur, on the Mac, after installing a build from main 57ff491 or later): run `switchyard classes migrate` (dry run: counts only), then `switchyard classes migrate --apply`; check the 2 stored flips' projects keep their class in the dashboard and that ~/.config/project-classes.json gained only the expected work keys, its other entries unchanged and in order. Then `switchyard doctor` notes the move ran. Then tick SY-24 AC3 and close SY-24. SY-25 (by eye): a tooling project shows the tooling mark; Projects Work tab has All/Tooling/No tooling; PR chips say finished / awaiting merge as the rule says.

Wave 3 skins (by eye, each from the skin menu; compare with session-tiles if it's still to hand): Cyberpunk (SY-31): neon halos at gap 8, rain repeat, SF condensed title, orange error vs pink waiting, header at 280 px keeps close and counters with waiting tiles (Starship's header got the same fix). Medieval Hall (SY-32): wall seams on a large panel, crisp gold trim on the diagonals, torch glow on a waiting banner, the drawn icons at 11 px, the fleur-de-lis as a gold glyph, dim banners readable, murrey error vs gules waiting. Reactor (SY-33): dial and needle with the red arc 40-60, lamp glow not clipped, screws and seams, header at 280 px, which instruments drop at S/M/L with tags and 150% text, error/warning banners readable on the green, dashboard tag chips readable for every skin in light and dark. Retro Arcade (SY-34): stepped corners and inner ring at 1x/2x, crisp starfield, title glow, 1UP and INSERT COIN blinks in step, the status row at S with tags and 150% text. All: animations off stops everything; S/M/L and 150% text don't overflow at 280 px; the legend chips look right.

Skin CPU, visible: with the panel on screen and uncovered, run python3 -I scripts/measure-skin-cpu.py 'target/release/bundle/macos/Switchyard Dev.app' (build it first: npm run tauri -- build --bundles app --config app/tauri.dev.conf.json) and check each skin stays near DJ Deck's figure; the agent's background run (SY-30..34 notes) may have been throttled by occlusion.

SY-39 last used (by eye, Mac, build from main after the SY-39 merge): (1) Panel at the default 1h standby, DORMANT on. In the Claude app, open a Code session last used days ago and type nothing: its tile doesn't appear (or, with standby ∞, appears with a clock of days, not 00:00) and doesn't jump to the top; the dashboard's live card says days ago. (2) Send it a short prompt: the tile shows (busy, then idle with a clock from the reply); record whether it vanished for a second right after the reply (known lag up to 2 s, spec §12 SY-39). (3) Same for a terminal session: `claude --resume` an old session without typing; then, in a running terminal session, `/resume` another old one: neither moves to the top. (4) opencode: open an old session in opencode's own UI (TUI) without sending anything; its row in Sessions keeps its old age. (5) agy: open an old conversation in agy without sending anything; same. Record per step: ok / what moved.

SY-40 (skin effects on one stepped JS ticker, 2026-10-13):
- Mac CPU, visible rerun: on an idle machine (no builds, load < 2), panel on screen and not covered, screen unlocked, run python3 -I scripts/measure-skin-cpu.py on a release dev bundle for all seven skins with --skins dj_deck,starship,classic,cyberpunk,medieval_hall,reactor,retro_arcade; animations on. Target (SY-40 AC4, Arthur 2026-10-30: the skin's own WebKit share): what each skin adds over the Classic baseline, i.e. its total minus Classic's total in the same run (Classic has no effects), <= 3% of one core per skin; the app process's own CPU doesn't count against it. The agent's runs couldn't prove it: one was under load 4-21 with the screen in use (there the after-skins added -0.3 to 2.1% over Classic, but noise is that size), the quieter rerun had the screen locked (spikes/REPORT.md, SY-40).
- Latitude check: each of the seven skins with the animation switch turned on, 5 live tiles incl. busy and waiting, 60 s, app plus WebKit helpers; target <= 5% of one core per skin (was 17-22% with CSS animations, SY-10). Linux still defaults the switch to off.
- By eye, Mac and Latitude: each skin's stepped effects still read as that skin. Defaults (spec §12, change if wrong): blinks hard on/off at session-tiles' half-period (DJ 0.4/0.5 s, Starship 0.4/0.5 s, Reactor 0.45 s); chases step 0.1 s (Starship), 0.08 s (Cyberpunk), 0.12 s (Retro Arcade); DJ meters take a new level every 200 ms; Cyberpunk neon flicker 160 ms a value (2.88 s loop, was 2.6 s); Retro Arcade attract 0.48 s on/off (was 0.5); Reactor needles step every 150 ms (waiting 0.75 s loop, busy 3.15 s); Medieval torch holds each value 140 ms (was eased). Also check the glows on Cyberpunk's neon, Medieval's torch, Starship's LED, Reactor's lamp and DJ's CUE LED look unchanged (they're on their own layers while stepping).
- Seen in passing, not SY-40: in Medieval Hall at 400 px wide, long titles look clipped and overlap the 'House …' line (dev preview with mock data; .hb .name CSS unchanged by SY-40).

SY-42 held sessions (Mac, Switchyard.app built from main 7710951 or later; install the app before using the CLI, which moves the store to v6):
(1) Panel: hover an idle tile, click the pause badge (beside pin), type "CI", press Enter: the tile shows held with "CI" within about 1 s, sorts after the idle tiles, and stays when you drag STANDBY to its lowest stop. Repeat with the Hold button instead of Enter. Click the badge again: idle. Also with the Mac Overlay setting on: after the badge click, do your keystrokes land in the note box or in the app behind it?
(2) Cycle all seven skins with a held tile showing: each shows its held word and the note (Classic "Held: CI", Starship "HOLD · CI", DJ Deck "PAUSE · CI", Cyberpunk "ON HOLD · CI", Medieval Hall "Abiding: CI", Reactor HOLD, Retro Arcade PAUSED).
(3) Send the held session a prompt from the Claude app: the hold clears (the tile goes busy, then plain idle, not back to held). Hold it again, then interrupt a reply with Stop: the hold should stay; record whether it does.
(4) Dashboard: open a session drawer, type a note, click Hold: a "held · note" chip shows in the drawer and on its live card. Edit the note, Save, then Unhold.
(5) Install the CLI: cargo install --path crates/cli. From a terminal: switchyard hold <session id> --note x, and the panel shows it within about 2 s; switchyard hold <id> --clear clears it.
(6) Ask a Claude Code session to run switchyard hold --self --note test: it prints "held <id>" and its tile shows held. If it fails with the sandbox hint, record that.
(7) agy: hold an agy session, approve a permission prompt in it: the hold should stay. Record yes/no.
Record per step: ok / what is wrong.

SY-44.1 P0 plugin runtime (2026-10-30):
- Latitude: deferred to SY-44.9 (Arthur, 2026-10-30, Mac only for now); its step (now the SY-44.9 plan) is on hold.
- Mac, quiet rerun: with the machine idle (no builds or agents working, load < 2), run spikes/p0-runtime/run-all.sh > ~/p0-quiet.jsonl, then send the parent that file and the output of uptime. The agent's run was under load 4-13, and the app process alone measured over 2% then.

SY-43 linked sessions, open and archive (Mac, Claude desktop 4.4212.0 or note yours; Switchyard.app built from main at or after the SY-43 commit). Setup: in the Claude app, have a session P start a side session C (it shows nested under P in Claude's sidebar). Both have tiles in the panel.
(1) Open (AC3): click C's tile in the panel: Claude comes forward with C selected, not P. Click P's tile: P selected. Do the same once from the dashboard (Sessions, the session's drawer, Open). Then stop C's turn so it goes dormant (or use an older linked session with no live process) and click its tile: Claude opens C. Resume in a terminal is CLI-only, so there is nothing to check for it here.
(2) Archive a child (AC4): on C's tile click the archive badge (box icon): C shows archived in Switchyard within about 2 s; P's tile is unchanged. Quit and reopen Claude: C is in Claude's archived list, P is still listed with its other children. Unarchive C with the same badge.
(3) Archive a parent (AC4): archive P from its tile: P shows archived, C does not, in Switchyard. Quit and reopen Claude: record where Claude shows C (still nested under the archived P, at top level, or archived too). If Claude archived C too, Switchyard should show C archived after its next read; record whether it does. Unarchive P (and C if needed).
(4) Same as (3), but archive P from Claude's own sidebar: record whether Claude also archives C, and whether Switchyard's tiles match Claude within about 2 s.
Record per step: ok / what is wrong.

SY-44.2 provider registry (P1), Mac, Switchyard.app built from main after the SY-44.2 merge. The first start moves config.json and the store (backups config.json.pre-plugins and switchyard.db.pre-plugins in the data folder). Visible changes to accept or change:
(1) Agent tag rule: with more than one agent on (Claude Code plus opencode or agy), every panel tile carries an agent tag, Claude Code tiles included (CC); before, Claude tiles had none. With only Claude Code on, no agent tags. Keep?
(2) Wording from agent metadata: the TAGS legend's agent rows read "Sessions run by <agent>." and the tag guide's kinds line reads "Agent: CC, OC, AGY". Claude instance and account tags read as before. Hover a tile that can't be opened from here: "Can't be opened from here".
(3) After the upgrade the dashboard's Settings > Panel tags report says it is old until the panel has been shown once (the report format changed).
(4) Turning an agent off (plugins.<id>.enabled false in config.json) hides its tiles, sessions, search hits, facets and pins; turning it back on brings them back.
(5) Pins, holds, notes and tags made before the upgrade are still there, on the same sessions. Run switchyard doctor: it lists the config keys that moved, both backups, and the counts line (moved, copied, kept bare). Only counts are printed.
(6) Summaries: an upgraded install has summary_provider agy in config.json, so summaries still run on agy.
Record per step: ok / what is wrong.

SY-45 linked sessions (Mac, Switchyard.app built from main after the SY-45 merge). Setup: in the Claude app, session P starts a side session C (nested under P in Claude's sidebar); keep both open.
(1) Panel, every skin: C's tile sits right after P's and shows ↳ in its tag row; hovering C says 'Started from: <P's title>'. While C works, P shows its own status (idle if P is idle) plus '1 running' in its tag row; when C asks for permission it reads '1 waiting'; when C is idle the count goes. Cycle the seven skins (SKIN menu) and check P's project name and status word stay readable at medium tile size; note any skin where the count crowds them out.
(2) Archive P (archive badge): C's tile stays and shows as a normal tile (no ↳). Unarchive P.
(3) Dashboard: C's live card says 'Started from' with P's title; click it: P's drawer opens and lists C under 'Sessions it started' with C's status; click C there: C's drawer opens with 'Started from' P. P's live card shows the same '1 running' count while C works.
(4) Is the display right: grouping after the parent plus ↳, and the count wording? Keep or change.
Record per step: ok / what is wrong.

SY-45 (1) addendum: in classic, DJ deck and medieval hall a crowded tag row wraps to a second visible line and the tile grows; note whether that's fine or the count should give way first there too.

2026-11-02: the SY-44.1 quiet rerun item is closed: run by the agent (not quiet), and Arthur chose to start P2 anyway (spec §12).

2026-11-02: benchmark rule (Arthur): the Mac always has Jamf and other managed agents running; no check needs a quiet machine. CPU budgets are per-process (Switchyard's app plus Deno), panel hidden.

SY-44.3 plugin host (P2), Mac, Switchyard.app built from main after the SY-44.3 merge. The first start copies the store to switchyard.db.pre-p2. Setup: copy plugins/test/sy_test from the repo into <data folder>/plugins/sy_test, and give it a data folder in config.json: plugins.sy_test.settings.data_dir set to an empty folder of yours (it reads sessions/*.json there; synthetic only).
(1) Settings > Plugins lists sy_test as Needs approval, with what approving grants (reads under that folder, the pid-lookup line, runs sy-test-agent to resume sessions). Is the wording clear enough to decide on?
(2) Approve: it turns On within a second or two and its rows appear in Sessions once a file is in sessions/ (one line like {"id": "a", "title": "hello"}). Revoke: it goes back to Needs approval and its rows hide.
(3) Change any file in <data folder>/plugins/sy_test (add a blank line to plugin.ts): within 30 s, or on opening the tab, it shows Changed since approved and is not loaded; Approve again brings it back.
(4) switchyard doctor lists the plugin runtime, sy_test's state and the pre-p2 backup.
(5) Accept the idle budget result (spec §12, 2026-11-02 P2 budget entry) or decide what to change.
Record per step: ok / what is wrong.

SY-44.3 (6), a decision rather than a click: cli.program is checked against a denylist of shells, interpreters and launchers (spec §12, 2026-11-02 entry), which can't be complete, so the approval screen naming the program is the real check. Before third-party plugins are announced: keep that, or switch to an allowlist of agent CLIs, or make resume arguments a fixed shape.

2026-11-03: SY-44.3 (5) answered: Arthur raised the idle budget to 3% (spec §12); P3 started.

SY-44.4 agy shadow soak (AC #4 of SY-44.4), Mac. Setup: build Switchyard.app from main after the SY-44.4 merge, with scripts/fetch-deno.sh run in that checkout first (the app needs Deno to run the shadow; it reads the agy plugin from the source tree). Start it; the app log has '[plugins] agy: shadow running, counts in <file>'. Use agy as usual for 3 days, at least 20 agy sessions in that time.
After 3 days run: switchyard doctor, and read the line 'plugin agy shadow:'. It is good when: it starts with 'clean'; index and live both say 0 differ; index 'most rows' is at least 20; the run time is near 72 h (it only counts while the app runs); plugin errors and panics are 0 or close to it. 'no settled passes yet' means nothing was compared (Deno missing, or the app hardly ran). If it says DIFFERS, paste that line back (counts and field names only, no session data). 'counts are for an earlier version' or a reset 'since' date means the plugin's files changed (a new build of main does that), which starts the counts again.
Then tell the agent: soak ok, or the doctor line. That checks SY-44.4 AC #4.

2026-11-03, SY-44.10 decision (blocks P4): agy as a plugin alone measures 3.41-3.77% against the 3% idle budget. The engine with no plugin is already 2.3-2.8% on this machine's data (mostly the Claude reader's 2 s index). Pick one: index on change notification, a slower cadence, or a higher budget. Read spikes/REPORT.md, section SY-44.10, 'What it means'. Record the choice in spec §12.

2026-11-05: SY-44.10 decision answered: index on change (spec §12), SY-44.11, before P4.

SY-44.5 opencode shadow soak (AC #4 of SY-44.5), Mac. It can run together with the agy soak: the app now runs one shadow per first-party plugin. Setup: build Switchyard.app from main after the SY-44.5 merge, with scripts/fetch-deno.sh run in that checkout first (the app needs Deno for the shadows). Start it; the app log has '[plugins] opencode: shadow running, counts in <file>'. Use opencode as usual for 3 days, at least 20 opencode sessions indexed in that time.
After 3 days run: switchyard doctor, and read the line 'plugin opencode shadow:'. Good means the same as for agy: it starts with 'clean'; index and live both say 0 differ; index 'most rows' is at least 20; the run time is near 72 h; plugin errors and panics are 0 or close to it. If it says DIFFERS, paste that line back (counts and field names only, no session data). A live difference on a project you open through a symlink (other than /tmp, /var, /etc) is expected: the plugin compares paths without resolving links (spec §12, SY-44.5).
Then tell the agent: soak ok, or the doctor line. That checks SY-44.5 AC #4.

SY-44.6 claude_code shadow soak (ACs #4 and #5 of SY-44.6), Mac, 7 days. It runs together with the agy and opencode soaks: the app runs one shadow per first-party plugin. Setup: build Switchyard.app from main after the SY-44.6 merge, with scripts/fetch-deno.sh run in that checkout first. Start it; the app log should have a '[plugins] claude_code: shadow' line.
After 7 days run: switchyard doctor, and read the line 'plugin claude_code shadow:'. Good means: it starts with 'clean'; index and live both say 0 differ; index 'most rows' is at least 200, with desktop and CLI sessions both in use during the week; the run time is near 168 h; plugin errors and panics are 0 or close to it. If it says DIFFERS, paste the line (counts and field names only).
Then tell the agent: soak ok, or the doctor line. That checks SY-44.6 ACs #4 and #5.

2026-11-06 night run, for Arthur: the Claude plugin is far over budget (13% of a core alone, Deno 650-720 MB RSS; agy and opencode about 0.2 point each; index on change brought the engine alone from 2.0% to 0.6%). SY-44.12 is the fix and P6 now waits on it. Soak cost: an app built from main runs all three shadows, measured 16.4-17.2% of a core and about 1.2 GB RSS, for the whole 7-day Claude soak. Either accept that for the soak, run only the agy and opencode soaks now (3 days, about 0.5 point together) and the Claude soak after SY-44.12, or wait.

2026-11-06, soak choice answered (Arthur): Claude soak after SY-44.12. To run the agy and opencode soaks now: build Switchyard.app from main (scripts/fetch-deno.sh first), and before starting it add to config.json: "plugins": {"claude_code": {"shadow": false}} (merge into an existing plugins entry). Claude itself keeps working; only its plugin shadow is off. Then follow the SY-44.4 and SY-44.5 soak steps above. The app log should show agy and opencode shadow lines and no claude_code one. When SY-44.12 lands, remove that setting and start the 7-day Claude soak (SY-44.6 steps above).

Correction to the line above: the config is ~/Library/Application Support/com.artcar12.switchyard/config.json, and the installed build's config is still in the pre-P1 shape (no plugins key), so start the new build once to migrate it, quit, then add claude_code shadow false under plugins and start it again. Or ask the agent to add the setting after that first start.

2026-11-06, SY-44.12 (blocks P6): the Claude plugin's cost is cut. Daytime, side by side, Claude alone went from 17-18% to 5.1-5.5%. Claude, agy and opencode alone together measure 3.5-4.3%, against 1.7-2.2% for the engine with its Rust readers in the same window. Whether that fits 3% needs the night run. Command: scripts/fetch-deno.sh, then cargo build --release --locked -p switchyard-core --example plugin_idle, then python3 -I scripts/measure-plugin-idle.py --plugin-alone --only claude_code,agy,opencode --together --settle 70 --rounds 3. Good means total at most 3% in all 3 rounds. If it doesn't fit, the remaining Deno cost is the index parsing what active sessions append, and the options are: a faster pyjson string scan, parsing only the keys the reader needs, or a higher budget for P6. Also Arthur's call: an RSS budget. Deno RSS is 530-635 MB, but that is mostly freed malloc pages macOS reclaims (168 MB under pressure). Its physical footprint is 156-220 MB. Spec §12 judges memory by footprint with no budget set (default, change if wrong).

2026-11-06: SY-44.12 is Done (all three plugins alone 2.2-2.6% of a core). The Claude soak can start now: remove plugins.claude_code.shadow false from config.json if you set it, build the app from main (482e361 or later, scripts/fetch-deno.sh first), and follow the SY-44.6 soak steps above (7 days). All three shadows then run together.

2026-11-06, decision for Arthur (SY-44.6 AC #3): after P6 the Claude plugin does the startup full index. On this Mac it takes 20-22 s against 9-10 s for the Rust reader. Live sessions still show at once from the quick first snapshot; only the full history list fills in later. Accept 20 s at startup, or make index speed its own task before P6.

2026-11-06: startup index decision answered: Arthur accepted 20 s (spec §12). SY-44.6 AC #3 checked.

2026-11-06, P6 decision (Arthur, via a side session): soaks no longer block P6. Plugins become authoritative with the Rust readers as their shadow for one release (SY-44.7.2, after the Latitude run SY-44.9); the soak checks become post-release reads of the reversed shadow (SY-44.13); deleting the Rust readers (SY-44.7) follows a quiet stretch. The earlier soak instructions above (agy, opencode, Claude, and the claude_code shadow false setting) no longer need running before P6.

SY-44.7.2 (P6 swap), Arthur checks once it is on main and the app is rebuilt:
- switchyard plugin doctor: agy, opencode and claude_code each say the plugin reads and the Rust reader is its shadow; the counts line names the Rust reader shadowing the plugin, and old soak counts show as kept from when the Rust reader read.
- Settings, Plugins tab: the three first-party plugins show the Reader pill and the role line naming the rollback key.
- Rollback: set plugins.agy.reader to "rust" in config.json, confirm agy rows stay and doctor shows the plugin as the shadow again; remove the key to go back.
- Night run: cargo run -p switchyard-core --example plugin_idle -- --paired, to price the plugin plus Rust shadow pair (not measured yet).

SY-44.7.2: if config.json still has plugins.<id>.shadow: false from before P6 (no reader key), the Rust reader keeps reading that agent and doctor says so; remove the key to have the plugin read with the Rust shadow.

2026-11-16 (SY-46): the 'Mac, quiet rerun' items above are superseded by the CLAUDE.md CPU benchmark rule (Arthur, 2026-11-02): the Mac is never quiet, so benchmarks measure Switchyard's own processes and never gate on load. Deferred measurements go into one night run.
<!-- SECTION:NOTES:END -->
