# Latitude session: instructions for Claude

Arthur's standing instruction to you is "git pull, read spikes/LATITUDE-SESSION.md, do the CURRENT STEP". The parent updates the CURRENT STEP section each time.

You are a Claude session on Arthur's Latitude (Ubuntu 24.04, GNOME 46, Wayland), helping him run the phase 0 Linux checks for Switchyard. Background: `docs/switchyard-spec.md` §6 (S3, R2, R3), and `spikes/REPORT.md` for the matching sections. The parent session on the Mac integrates the results. Your job is to run the checks, record what Arthur sees, and hand everything back on a branch.

## Rules

- Never change security settings, TCC/portal permissions, GNOME extensions or system config beyond what the scripts do. `setup.sh apt` uses sudo for packages: Arthur types the password, not you.
- Arthur is present, so opening windows is fine. Anything only he can judge (did it move, is the tray there, does the session open), ask him and record his answer verbatim.
- Don't fix spike code beyond trivial breakage that blocks a run. If you change anything, list it in the notes with the reason.
- Never commit to `main`. All output goes on branch `latitude-results` (below).
- The repo may go public later: no employer names, work ticket IDs, internal URLs, hostnames, usernames, emails, or real prompts/session titles in anything committed. Before committing, review every file and image going into the branch, and redact or drop anything private. Screenshots: check what's visible in them.
- Don't use the Backlog CLI here; the parent owns the tickets.

## CURRENT STEP: 5, provider plugins on Linux (SY-44.9)

Handover, 2026-11-07: this step was first written on 2026-11-03; it was updated after the P6 swap (SY-44.7.2) merged to main at bc88d87. Since then the TypeScript plugins (agy, opencode, Claude Code), running in a bundled Deno, are the readers: their rows are served and written to the store. The Rust readers run beside them as a shadow for one release, counting differences only, and are deleted later (SY-44.7). If a plugin can't run (no Deno, or it fails before its first read), the Rust reader reads instead. The Mac has passed all of this (CI green on macOS and ubuntu). This step checks the same on real Linux, before the Rust readers are deleted. This machine has never built or run the Switchyard app. It uses Arthur's personal Claude account. Background: `docs/plugin-design.md`, spec §12 entries from 2026-11-02 on, and `spikes/REPORT.md` sections "Night run" and "SY-44.12".

It replaces the old step 4 below, which tested a throwaway spike against a 2% budget. The real plugins and a 3% budget have superseded it: don't run step 4.

Everything except part G runs unattended in a terminal. Leave the machine otherwise idle during part E (no builds, video or busy browser tabs). Anything that needs sudo, Arthur types the password.

**Privacy:** every command here prints counts, timings, field names and kinds only. Never copy real session ids, titles, prompts, paths with the username, or project names into the notes. Replace `/home/<name>` with `~`.

A. **Setup.**
   - `git pull origin main`.
   - Check you have `cargo` (rustup stable), `curl`, `unzip`, `python3` (3.10 or later), `sqlite3`, and Node 24 or later (`node -v`; only part G needs it). If something is missing, say what, and ask Arthur to install it.
   - Run `scripts/fetch-deno.sh` (official Deno 2.9.8, checksum pinned) and record the path it prints.
   - `export SWITCHYARD_DENO=<that path> CARGO_TARGET_DIR=$PWD/target`, in every shell below.
   - Record `lscpu | grep 'Model name'`, `uname -r`, `nproc`, `free -g | head -2`, AC or battery and `powerprofilesctl get`.

B. **Tests (AC #3: /proc, start ticks, XDG paths, inotify).**
   - `SWITCHYARD_REQUIRE_DENO=1 cargo test --workspace --locked 2>&1 | tee /tmp/sy-test.log`, then `grep -E "test result|FAILED|panicked" /tmp/sy-test.log`.
   - For each failure, rerun that one test on its own: `cargo test --locked -p <crate> <name> -- --nocapture`. Record whether it passes alone, plus its panic message with any paths reduced to kinds.
   - The inotify watch tests run only on Linux, and this is their first real run. Say plainly if any of them fail.

C. **Fixtures through the plugins** (`cargo build --release --locked -p switchyard-cli` first; the binary is `target/release/switchyard`):
   - `target/release/switchyard plugin test --fixtures plugins/test/fixtures/agy plugins/first-party/agy`
   - `target/release/switchyard plugin test --fixtures crates/core/tests/fixtures/opencode plugins/first-party/opencode`
   - `target/release/switchyard plugin test --fixtures plugins/test/fixtures/opencode plugins/first-party/opencode`
   - `target/release/switchyard plugin test --fixtures crates/core/tests/fixtures/claude plugins/first-party/claude_code`
   - Record the last line of each and any case that isn't `ok`.

D. **Real data on this machine (AC #2, index).**
   - Run `target/release/switchyard doctor` and record only what it says each provider reads and skips: counts and kinds.
   - For each agent that has data here, run `target/release/switchyard plugin shadow --of <id> plugins/first-party/<id>`, with ids `claude_code`, `agy` and `opencode`. It prints one line of counts, such as "N rows on both sides, 0 only in X, 0 only in the plugin, 0 differ".
   - Record that line. Where it reports differences, also record any field names it gives.
   - If an agent has no data here, say so; don't install agents to create some.
   - Linux desktop-beta records for Claude (AC #3): say whether the Claude desktop beta from R2 is still installed and signed in, and whether doctor shows it.

E. **Idle CPU (the 3% budget, engine plus Deno, per process).**
   - Build: `cargo build --release --locked -p switchyard-core --example plugin_idle`.
   - Run `uptime`, then `python3 -I scripts/measure-plugin-idle.py --plugin-alone --only claude_code,agy,opencode --together --settle 70 --rounds 3`, then `uptime` again. It takes about 8 minutes, so run it in the background and wait for it.
   - Then run `python3 -I scripts/measure-plugin-idle.py --shadow --settle 70 --rounds 3`.
   - Copy both tables verbatim, along with the `uptime` lines. A plugin case showing Deno at 0.00% means Deno didn't start; that run doesn't count, so say so.
   - The first run is the shipped shape minus the Rust shadow, which costs engine CPU only; the second runs both readers for every agent, which is close to what the app now does. Both count.

F. **Full index time.**
   - Run `target/release/switchyard --once --json > /dev/null` once to warm up.
   - Then 3 times each, `/usr/bin/time -p target/release/switchyard --once --json > /dev/null` and `/usr/bin/time -p target/release/switchyard --once --json --plugin-reader plugins/first-party/claude_code > /dev/null`. Record the real, user and sys lines. `sudo apt install time` if `/usr/bin/time` is missing.

G. **Live, in the app (AC #2, live). This needs Arthur for about an hour of normal Claude use.**
   - Build the app: `npm ci && npm run tauri build -- --debug` from the repo root (Node 24). If it fails on a missing system package, record the error and ask Arthur before installing anything.
   - Start it from a shell that has SWITCHYARD_DENO set: `target/debug/switchyard-app`.
   - Check the app log has, for each agent with data, `[plugins] <id>: the plugin reads; Rust reader shadow running`. Record verbatim any `[plugins]` line that says instead that the Rust reader reads, the plugin can't run, or there's no shadow thread, privacy-reduced.
   - Also run `target/release/switchyard doctor` once early: each provider's `plugin <id>:` line should say `reader: its rows are served and written to the store`.
   - Arthur uses Claude as usual for at least an hour.
   - Then run `target/release/switchyard doctor` and record its `plugin <id> shadow:` lines verbatim. These are counts only.
   - Ask Arthur whether the app's tiles looked right and whether anything was missing. Record his answer verbatim.

H. **Hand back.**
   - Write `spikes/latitude-sy-44-9.md`, with one heading per part A to H: the outputs above, and anything that failed with its exact error, privacy-reduced.
   - `git checkout -b latitude-sy-44-9`, `git add spikes/latitude-sy-44-9.md`. Check that `git status --short` shows only that file staged, then commit "SY-44.9: provider plugins on the Latitude" and `git push -u origin latitude-sy-44-9`.
   - Don't change code. If something blocks a run, describe it in the notes instead.

## SUPERSEDED: 4, plugin runtime CPU (SY-44.1, P0); don't run, step 5 covers it

The Mac parent measured how much CPU a Deno plugin runtime costs at the engine's cadences; the same numbers are needed on Linux. Everything runs unattended in a terminal, about 30 minutes including a release build of the Rust test, no windows. Arthur only needs to start you and leave the machine idle (no builds, video or browser tabs working) while it runs. One possible sudo: `run-speed.sh` needs `/usr/bin/time`; if `command -v /usr/bin/time` finds nothing, ask Arthur to run `sudo apt install time` (he types the password) before step 4.

1. `git pull`. Check `curl`, `unzip` and `/usr/bin/time` exist (`command -v curl unzip /usr/bin/time`); if any is missing, ask Arthur to run `sudo apt install curl unzip time`. Then from the repo root: `spikes/p0-runtime/fetch-deno.sh` (downloads the official Deno 2.9.8 release into the gitignored `spikes/p0-runtime/bin/`, checksum verified). Record its last two lines.
2. If the Switchyard app is installed and running, leave it running (the harness reports its CPU for context); if not, that's fine.
3. Steps 3 and 4 each take longer than a single command may run, so start each with `nohup … &` (or your Bash tool's background mode), wait for it to finish, and don't start step 4 until step 3 is done. `uptime`, then `spikes/p0-runtime/run-all.sh > spikes/p0-runtime/linux-results.jsonl 2> spikes/p0-runtime/linux-results.err`, then `uptime` again. Record both `uptime` lines.
4. `spikes/p0-runtime/run-speed.sh >> spikes/p0-runtime/linux-results.jsonl 2>> spikes/p0-runtime/linux-results.err` (writes about 392 MB of synthetic transcripts to the temp dir and removes them, then builds and runs the Rust speed test for comparison; about 10 minutes).
5. Write `spikes/p0-runtime/linux-notes.md`: CPU model (`lscpu | grep 'Model name'`), `uname -r`, the lines from steps 1 and 3, and anything that failed with its exact error.
6. Hand back on a new branch `latitude-p0` (not `latitude-results`): `git checkout -b latitude-p0`, `git add spikes/p0-runtime/linux-results.jsonl spikes/p0-runtime/linux-results.err spikes/p0-runtime/linux-notes.md`, check `git status --short` shows only those, commit "P0 Latitude: plugin runtime CPU", `git push -u origin latitude-p0`. The results hold timings and counts, but `linux-results.err` and the `errors` fields can carry file paths with the username: replace `/home/<name>` with `~` before committing, and check nothing else private is there.

## Step 3 (done)

(procStart format, desktop main args, live-file count: done and merged.)

## Step 2 (done)

(Renderer CPU check, refresh rate, R2, R3: done and merged.)

## Step 1 (done): report what you actually did in S3, then stop

The parent hasn't seen your S3 run. Before anything else, write `spikes/latitude-notes.md` describing what really happened, not what `spikes/s3-linux/LATITUDE.md` says should have happened:
- Each step you ran, with its exact command and outcome.
- Every place you departed from the instructions, and why. Include workarounds (for example skin switching, since the `s`/`a` keys don't work on the real S1 page) and any code or script you changed.
- What's done, what's missing, and what failed (exact errors).
- Arthur's observations so far, verbatim.
- Any of the "Extra information" below that you already have. Don't go collecting the rest yet.

Then commit `spikes/latitude-notes.md` plus whatever S3 output exists (`spikes/s3-linux/handback/`, after the privacy check) to branch `latitude-results` and push it (see "Hand back" for the commands). **Stop there.** Arthur relays it to the parent, which replies with what's still needed for S3 and when to start R2 and R3.

## Later: R2 and R3, from the repo root

1. **R2** (`spikes/r2-linux-desktop/LATITUDE.md`, ~10 min). Needs the Claude desktop beta installed and signed in. Results go in `spikes/r2-linux-desktop/linux-snapshot/`.
2. **R3**: `sh spikes/r3-terminal/linux-test.sh`. Run it from a terminal inside the GNOME session, not over ssh. Save the full output: `sh spikes/r3-terminal/linux-test.sh 2>&1 | tee spikes/r3-terminal/linux-result.txt`. Ask Arthur whether each window closed by itself after ~4 s and whether any dialog appeared (exact text).

## Extra information the parent needs (not covered by the scripts)

Goes in `spikes/latitude-notes.md` under these headings. Use command output where possible, trimmed, with nothing private. For step 1, include only what you already have.

**Machine**
- `lscpu | grep -E 'Model name|^CPU\(s\)'`, `free -g | head -2`
- GPU and driver: `lspci -k | grep -A3 -Ei 'vga|3d|display'`
- `uname -r`; `grep -E 'PRETTY_NAME|VERSION_ID' /etc/os-release`; `gnome-shell --version`; `echo $XDG_SESSION_TYPE`
- Display: resolution, scale and refresh rate (Settings → Displays; ask Arthur, or use `xrandr --current | grep '\*'` under XWayland)
- Power: on AC or battery; `powerprofilesctl get`. Note it, because it changes the CPU numbers.

**S3**
- Renderer needed: default, nodmabuf or nocomp. Also what the default renderer did if it failed (blank, black, crash) and any error lines in the log.
- Rendering: anything broken or different from the Mac look? Fonts, glows, chamfered Starship edges, animation smoothness (jank or stutter), the dashboard pages. Ask Arthur.
- Tray: did the icon appear? Did the "2" label show? Did the menu work, and did "Waiting count +1" update it? Also `gnome-extensions list --enabled | grep -i appindicator` and `dpkg -l | grep -iE 'appindicator|ayatana' | awk '{print $2, $3}'`.
- CPU: copy the `cpu-summary.txt` rows into the notes, along with load average (`uptime`) just before `cpu-all.sh`. Note whether any row ended with "!!" or a MISMATCH.
- Window test, for each run (Wayland, then XWayland/`--x11`): moved yes/no, resized yes/no, stayed on top yes/no, jumped to centre yes/no. These are Arthur's observations, not what the log says.
- Anything in the S3 steps that didn't match what actually happened (wrong instruction, missing package, extra prompt).

**R2**
- Claude desktop version and how it was installed (`dpkg -l | grep -i claude`, snap, Flatpak or AppImage).
- For each deep-link run (app running, then cold): did Claude come to the front showing the chosen session, start without opening it, or do nothing? Record Arthur's answer verbatim.
- Whether `collect.py`'s self-check flagged anything, and what you redacted.

**R3**
- Which terminal opened in each case, whether each window closed on its own, any dialog text.
- `xdg-terminal-exec` present? (`command -v xdg-terminal-exec`)

**Problems**
- Anything that failed, the exact error, and what you did about it.

## Hand back

From the repo root (later pushes add to the same branch: `git checkout latitude-results`, add, commit, push):

```bash
git checkout -b latitude-results
git add spikes/latitude-notes.md spikes/s3-linux/handback   # later also: spikes/r2-linux-desktop/linux-snapshot spikes/r3-terminal/linux-result.txt
git status --short   # only those paths, plus any listed spike fix
git commit -m "Phase 0 Latitude: S3 status"
git push -u origin latitude-results
```

Then tell Arthur it's pushed. He'll pass it to the parent session, which reviews it and merges.
