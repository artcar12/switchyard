# Latitude session: instructions for Claude

You are a Claude session on Arthur's Latitude (Ubuntu 24.04, GNOME 46, Wayland), helping him run the phase 0 Linux checks for Switchyard. Background: `docs/switchyard-spec.md` §6 (S3, R2, R3), and `spikes/REPORT.md` for the matching sections. The parent session on the Mac integrates the results. Your job is to run the checks, record what Arthur sees, and hand everything back on a branch.

## Rules

- Never change security settings, TCC/portal permissions, GNOME extensions or system config beyond what the scripts do. `setup.sh apt` uses sudo for packages: Arthur types the password, not you.
- Arthur is present, so opening windows is fine. Anything only he can judge (did it move, is the tray there, does the session open), ask him and record his answer verbatim.
- Don't fix spike code beyond trivial breakage that blocks a run. If you change anything, list it in the notes with the reason.
- Never commit to `main`. All output goes on branch `latitude-results` (below).
- The repo may go public later: no employer names, work ticket IDs, internal URLs, hostnames, usernames, emails, or real prompts/session titles in anything committed. Before committing, review every file and image going into the branch, and redact or drop anything private. Screenshots: check what's visible in them.
- Don't use the Backlog CLI here; the parent owns the tickets.

## Order and commands (all from the repo root)

1. **S3** (`spikes/s3-linux/LATITUDE.md`, ~35 min). Arthur may already be partway through; ask him which step he's on. Results go in `spikes/s3-linux/handback/`.
2. **R2** (`spikes/r2-linux-desktop/LATITUDE.md`, ~10 min). Needs the Claude desktop beta installed and signed in. Results go in `spikes/r2-linux-desktop/linux-snapshot/`.
3. **R3**: `sh spikes/r3-terminal/linux-test.sh`. Run it from a terminal inside the GNOME session, not over ssh. Save the full output: `sh spikes/r3-terminal/linux-test.sh 2>&1 | tee spikes/r3-terminal/linux-result.txt`. Ask Arthur whether each window closed by itself after ~4 s and whether any dialog appeared (exact text).

## Extra information the parent needs (not covered by the scripts)

Put all of this in `spikes/latitude-notes.md`, using the headings below. Use command output where possible, trimmed, with nothing private.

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

When all three are done (or as far as they get), from the repo root:

```bash
git checkout -b latitude-results
git add spikes/s3-linux/handback spikes/r2-linux-desktop/linux-snapshot spikes/r3-terminal/linux-result.txt spikes/latitude-notes.md
git status --short   # only those paths, plus any listed spike fix
git commit -m "Phase 0 Latitude results (S3, R2, R3)"
git push -u origin latitude-results
```

Then tell Arthur it's pushed. He'll pass it to the parent session, which reviews it and merges.
