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

## CURRENT STEP (step 3), set by the parent after reviewing step 2

Steps 1–2 are reviewed and merged into `main`. Stay on `latitude-results` (`git pull origin main` first). No Backlog, spec or spike-code edits. This is a small step: about 5 minutes.

**Why:** on Linux, the `procStart` field in `~/.claude/sessions/<pid>.json` is a string of digits, but on the Mac it is a date. Switchyard uses it to tell a live session from a stale one, so the parent needs to know exactly what the number is.

1. Make sure at least one Claude desktop Code session is open, then run this from any directory. It prints pids and numbers only, with no titles or paths:
   ```sh
   btime=$(awk '/^btime/{print $2}' /proc/stat); hz=$(getconf CLK_TCK)
   for f in ~/.claude/sessions/*.json; do
     pid=$(basename "$f" .json); [ -r "/proc/$pid/stat" ] || continue
     ps=$(python3 -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d.get("procStart"), d.get("entrypoint"))' "$f")
     st=$(sed 's/.*) //' "/proc/$pid/stat" | awk '{print $20}')
     echo "pid=$pid procStart+entrypoint=$ps stat22=$st btime=$btime hz=$hz stat22_epoch=$((btime + st / hz)) lstart_utc=$(LC_ALL=C TZ=UTC ps -o lstart= -p "$pid")"
   done
   ```
2. Check whether the desktop main process carries a `claude://` URL in its arguments (it was started by the cold deep link in step 2). This prints only yes/no and the argument count:
   ```sh
   for p in $(pgrep -x claude-desktop); do a=$(tr '\0' '\n' < /proc/$p/cmdline); case "$a" in *--type=*) continue;; esac; n=$(printf '%s\n' "$a" | wc -l); case "$a" in *claude://*) u=yes;; *) u=no;; esac; echo "main pid=$p args=$n has_claude_url=$u"; done
   ```
3. Ask Arthur: in step 2 he opened 2 desktop sessions, but only 1 had a live `claude` process. Had he closed or stopped one of them, or were both still open and idle? Then, with two desktop sessions open now (one idle), run `ls ~/.claude/sessions/*.json | wc -l` and record how many live files exist.
4. Paste the outputs and Arthur's answer into `spikes/latitude-notes.md` under a new "Step 3" heading. Commit, push to `latitude-results`, tell Arthur it's pushed, and stop.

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
