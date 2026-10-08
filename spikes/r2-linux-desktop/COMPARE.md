# R2: Mac vs Linux desktop format, checklist

Mac column: what ccsession's reader (`ccsession/reader.py`, `owner.py`, `daemon.py`) relies on, from the code and HISTORY.md §6, checked against this Mac on 2026-10-07 (`mac-baseline/`, collected with `collect.py`: Claude.app 2.26454.0, CLI 2.1.289). Linux column: from `linux-snapshot/` (Latitude, 2026-10-07 22:49–22:55: Claude desktop 2.26454.2 `.deb`, bundled CLI 2.1.293, Ubuntu 24.04.5, GNOME on Wayland) and its deep-link files. "Reader impact" says what changes in the Rust port if Linux differs.

Linux cells: **same**, **differs: …**, **absent** (looked for, not there) or **not observed** (nothing in the Linux sample exercised it). The Linux sample is small (3 records, 2 live files, one of them a desktop session), so most Mac-only keys are **not observed**, not missing.

## A. Where things live

| # | Item | Mac (pre-filled) | Linux | Reader impact if different |
|---|---|---|---|---|
| A1 | Desktop data dir(s) | `~/Library/Application Support/Claude` (default instance) and `Claude-personal` (second instance). `discover_data_dirs()` globs `Claude*` that contain `claude-code-sessions/` | **differs:** `~/.config/Claude` (one dir; contains `claude-code-sessions/`, `local-agent-mode-sessions/`, bundled CLI under `claude-code/`) | data-dir discovery per platform (`$XDG_CONFIG_HOME/Claude*`) |
| A2 | Second instance possible | yes, `--user-data-dir=<dir>` from a launcher app (`open -na`) | **not observed:** one main process; no second data dir. Not tried | owner resolution may collapse to "the one instance" |
| A3 | Code session records | `<data dir>/claude-code-sessions/<acct-uuid>/<org-uuid>/local_<uuid>.json` (193 + 93 here); depth 2 below `claude-code-sessions/` | **same:** `claude-code-sessions/<ACCT>/<ORG>/local_<uuid>.json`, depth 2 for 3/3 | glob in `read_desktop_index` (make it recursive if Linux differs) |
| A4 | Other files beside records | `scheduled-tasks.json`, `archived-sessions.idx`, a uuid-named file, `backlog/*.json` under `<acct>/<org>/` (reader ignores them) | **same** for `scheduled-tasks.json` and 2 uuid-named files. `archived-sessions.idx`, `backlog/`: **not observed** (0 archived records, no backlog use) | none, unless `archived-sessions.idx` now matters for archive (see B5; worth a look on the Mac too) |
| A5 | Cowork records | `<data dir>/local-agent-mode-sessions/<acct>/<org>/local_<uuid>.json`, plus a `local_<uuid>/` folder with `.claude/projects/...` transcripts | **not observed:** `local-agent-mode-sessions/` exists (`scheduled-tasks.json`, `rpm/`, `skills-plugin/`), no `local_*.json` (no Cowork session made). `cowork-linux-helper` runs as a child of main | `_cowork_dir` transcript glob |
| A6 | Account folder | account id; no field inside the record equals it (here). Reader's `account` = folder name | **same:** `<ACCT>/<ORG>` folders. (Linux-only `os-entry-points.json` holds `{account, org, enabled}`; not needed) | none |
| A7 | Live files | `~/.claude/sessions/<pid>.json` (shared by CLI and desktop). **New since HISTORY:** `<pid>.<64 hex>.key` beside each desktop live file (0600, 108 B; contents not read) | **same** path. `.key` files 2/2 live files (the CLI one too), 0600, **140 B** (Mac 108 B) | ignore `*.key` in the live glob (`*.json` already does) |
| A8 | Transcripts | `~/.claude/projects/<slug>/<cliSessionId>.jsonl`; slug = cwd with non-alphanumerics → `-` (matched 149/192 and 64/93 here; worktree and renamed cwds differ, reader doesn't depend on it: it globs `projects/*/<id>.jsonl`) | **same:** 3/3 records have a transcript; slug(cwd) 3/3. Transcript entries carry `entrypoint='claude-desktop'`. No Linux-only transcript keys | none |
| A9 | `CLAUDE_CONFIG_DIR` | unset; reader honours it for `~/.claude` | **same:** unset | none |

## B. Record fields (desktop `local_<uuid>.json`)

| # | Field the reader uses | Mac (pre-filled) | Linux | Reader impact |
|---|---|---|---|---|
| B1 | `sessionId` | `local_<uuid>`, equals the file name (286/286); = live file `hostSessionId` | **same:** 3/3 = file name; 1/1 desktop live file's `hostSessionId` matches | join key live ↔ record |
| B2 | `cliSessionId` | uuid, = transcript file stem (285/285 with a transcript) | **same:** uuid 3/3, transcript found 3/3 | join key record ↔ transcript |
| B3 | `title` | string | **same:** str 3/3 | |
| B4 | `cwd` / `originCwd` | absolute paths; reader prefers `originCwd` | **same:** both abs paths 3/3 | project attribution |
| B5 | `isArchived` | bool, exactly one occurrence (archive rewrites that one flag) | **same** type (bool 3/3, all false). Single occurrence and archive behaviour **not observed** (nothing archived) | `set_archived` |
| B6 | `lastActivityAt`, `createdAt`, `lastFocusedAt` | int epoch ms | **same:** int epoch ms 3/3. `lastFocusedAt` changed on both deep-link runs (E5) | `to_ms` |
| B7 | `completedTurns` | int | **same:** int 3/3 | |
| B8 | `postTurnSummary` | `{needs_action, status_category, status_detail, summarizes_uuid}`. **Note:** reader reads `needs_user`, which no current Mac record has (`needs_action` replaced it): a ccsession drift to fix in the port, not a Linux difference | **same** 4 keys (1/3); `needs_user` absent here too | |
| B9 | `prs[]` | `{prNumber, url, repo, state, branch, baseRef, host, provider, own, ...}` | **not observed** (no PRs in the 3 sessions) | |
| B10 | `writtenBranches[]` | strings (branch fallback) | **not observed** | |
| B11 | `initialMessage`, `userSelectedFolders` | cowork records only | **not observed** (no Cowork records, A5) | |
| B12 | Full key set | `mac-baseline/keys.txt` `[record keys: ...]` | **same:** 0 record keys only on Linux. Mac-only keys (`prs`, `branch`, `sourceBranch`, `writtenBranches`, `worktree*`, `spawnedFrom*`, `peerReceipts`, `rewindEdges`, `isStarred`, `error`/`errorAt`, `priorErrorMark`, `bridgeSessionIds`, `cliBinaryPin`, …) are features the 3 Linux sessions didn't use: **not observed**. Value kinds of shared keys match | diff the two lists; list every key only on one side |

## C. Live file fields (`~/.claude/sessions/<pid>.json`)

| # | Field | Mac (pre-filled) | Linux | Reader impact |
|---|---|---|---|---|
| C1 | `entrypoint` for desktop sessions | `"claude-desktop"` (14/14); CLI `"cli"`; SDK `"sdk-cli"` | **same:** `"claude-desktop"` (1/1 desktop); terminal CLI `"cli"` (1) | consumers filter on it |
| C2 | `kind` | `"interactive"` | **same:** 2/2 | |
| C3 | `hostSessionId` | `local_<uuid>` on desktop sessions, matches a record (14/14) | **same:** `local_<uuid>` on the desktop session, matches a record 1/1; absent on the CLI one | live ↔ record join; without it Linux desktop sessions look like CLI |
| C4 | `procStart` | UTC asctime, `Aaa Aaa  9 99:99:99 9999` (`time.asctime(gmtime)`); matches `ps -o lstart` within 2 s (15/15) | **differs:** a digit string (keys.txt `str:numeric`, 2/2, desktop and CLI, CLI 2.1.293). Not asctime, so `same_start` can't parse it: summary's "procStart MISMATCH: 2" is a parse failure, not a pid reuse. Most likely `/proc/<pid>/stat` field 22 (start time in clock ticks since boot), unconfirmed | `same_start`; Linux platform layer reads `/proc/<pid>/stat` + btime instead of `ps`. ccsession as written would drop every Linux live session as dead |
| C5 | `status` / `waitingFor` | idle, busy, waiting (`waitingFor: "input needed"` seen; HISTORY: "permission prompt"), `shell` (CLI only) | **same** for `busy` (desktop) and `idle` (CLI). `waiting` / `waitingFor` **not observed** | `live_status` |
| C6 | Timestamps | `startedAt`, `statusUpdatedAt`, `updatedAt`, `nameSince`: int epoch ms | **same:** int epoch ms 2/2 | |
| C7 | Fields new since HISTORY | `name`, `nameSource`, `nameSince`, `messagingSocketPath`, `peerFeatures[]`, `peerProtocol`, `pidDomain`, `version`, `updatedAt`, `bridgeSessionId` | **same** set except `bridgeSessionId` (**not observed**). `messagingSocketPath` on 2/2 (CLI too). `pidDomain` str on 2/2; value not saved | `pidDomain` may matter if Linux pids live in another namespace |

## D. Processes and owner (`owner.py`)

| # | Item | Mac (pre-filled) | Linux | Reader impact |
|---|---|---|---|---|
| D1 | Desktop main process | `/Applications/Claude.app/Contents/MacOS/Claude`; `owner.MAIN_EXE` matches args ending in `/Contents/MacOS/Claude` without `--type=` | **differs:** `/usr/lib/claude-desktop/claude-desktop` with no `--type=` (1 main; parent `gnome-shell` when started from the shell). `.desktop` `Exec=claude-desktop %U`, so a main started by a link likely has the `claude://` URL as argv[1] (not captured: the ps snapshot predates the deep-link runs) | Linux `MAIN_EXE` equivalent; match argv[0] (or `/proc/<pid>/exe`), not the whole args prefix |
| D2 | Data dir of an instance | `--user-data-dir=<dir>` on the main process; absent = default `Claude` | **differs:** main has no `--user-data-dir`; every helper (`--type=…`) carries `--user-data-dir=~/.config/Claude` (Chromium passes it down) | `main_data_dir()` default per platform |
| D3 | Chain from live pid | `claude` (bundled CLI at `<data dir>/claude-code/<ver>/<hash>/claude.app/Contents/MacOS/claude`) → `Contents/Helpers/disclaimer [--pgroup] -- <cli> <args>` → `Claude` main | **differs:** bundled `~/.config/Claude/claude-code/2.1.293/<hash>/claude` (plain binary, no `.app`) → `claude-desktop` main, one hop, no `disclaimer`. Terminal CLI: `claude` → bash → terminal → systemd, never reaches a main | ppid walk depth; a missing `disclaimer` hop is fine (walk stops at main) |
| D4 | Helpers | `--type=renderer / gpu-process / utility` children of main | **differs:** adds `--type=zygote` (3; renderers and gpu hang under the zygotes, not main). Also `resources/cowork-linux-helper` (child of main, no `--type`) and `chrome_crashpad_handler` (child of systemd). Counts: zygote 3, gpu 1, utility 6, renderer 2 | must not be taken for mains (rule: basename `claude-desktop` and no `--type=` excludes all of them) |
| D5 | CLI flags from desktop | `--output-format stream-json --input-format stream-json --permission-prompt-tool stdio --setting-sources ... --resume=<uuid>` etc. | **same** shape (`stream-json` in/out, `--permission-prompt-tool stdio`, `--setting-sources=user,project,local`, `--permission-mode auto`, …); `--resume` not visible (args scrubbed) | none (informational) |
| D6 | Snapshot | `mac-baseline/ps-tree.txt` | `linux-snapshot/ps-ef-forest.txt` and `ps-tree.txt` saved (AC 3) | |

Observed but unexplained: Arthur opened 2 desktop sessions, but only 1 had a live `claude` process at 22:49 (the busy one). On the Mac, idle desktop sessions keep their process (13 idle). One run can't tell whether Linux reaps idle sessions or the second session never started its CLI.

## E. Open

| # | Item | Mac (pre-filled) | Linux | Consequence |
|---|---|---|---|---|
| E1 | Link format | `claude://claude.ai/epitaxy/<hostSessionId>` (`daemon.DEEP_LINK`) | **same** link works (both runs) | |
| E2 | Handler registration | LaunchServices | **differs:** `xdg-mime query default x-scheme-handler/claude` → `com.anthropic.Claude.desktop` (`gio mime` agrees); `Exec=claude-desktop %U`; in both `/usr/share/applications` and `~/.local/share/applications`, plus `mimeapps.list`. The CLI separately owns `claude-cli://` (`claude-code-url-handler.desktop`, `--handle-uri`); unrelated | |
| E3 | Plain link, app running | goes to whichever process LaunchServices picks; no single-instance forwarding, so it can misroute between the two instances | **differs (works, not raised):** `xdg-open` exit 0 in 0.0 s; no new main (forwarded to the running instance); record `lastFocusedAt` changed within 2 s (1 s polling). The window did **not** come to the front: GNOME showed a notification chip at the top of the screen, and clicking it brought Claude up on the right session. Likely Wayland focus-stealing prevention (GNOME's "is ready" notice); not verified | if it routes: Linux Open = `xdg-open <link>` |
| E4 | Plain link, app not running | (Mac uses `claude-open` to cold-start the right instance) | **works:** 0 → 1 main; record `lastFocusedAt` changed 10.0 s after sending; Arthur: opened that session | |
| E5 | Proof it landed | record `lastFocusedAt` changes | **same** signal, both runs. On Linux it proves routing, not that the window is visible (E3) | |
| E6 | Fallback | n/a | not needed: E3/E4 route. Terminal resume (R3) stays the path for CLI sessions | spec §6 R2 "if it fails" |

## F. Differences that matter to the Linux provider

1. Data dir: `${XDG_CONFIG_HOME:-~/.config}/Claude`, one instance; not `~/Library/Application Support/Claude*`.
2. `procStart` is a digit string, not UTC asctime; liveness must compare it against `/proc/<pid>/stat` (format to confirm, see C4), else every live session reads as dead.
3. Desktop main is `/usr/lib/claude-desktop/claude-desktop` (no `--type=`); match on argv[0] / `/proc/<pid>/exe`, since a link-started main may carry the URL as an argument.
4. Main has no `--user-data-dir`: absent means the default data dir (helpers carry it, if ever needed).
5. Owner chain is one hop (bundled `claude` → main), no `disclaimer`; bundled CLI is a plain binary under `<data dir>/claude-code/<ver>/<hash>/claude`.
6. `--type=zygote` helpers, `cowork-linux-helper` and `chrome_crashpad_handler` exist; the main-process rule must exclude them.
7. Open = `xdg-open "claude://claude.ai/epitaxy/<hostSessionId>"`: routes running and cold, no sidecar needed; on GNOME Wayland the window isn't raised when the app is already running (notification chip instead).
8. `.key` files are 140 B (Mac 108 B); reader ignores them either way.

Same as the Mac: record path depth and file name, every record and live-file key the reader uses, `entrypoint="claude-desktop"`, `hostSessionId` ↔ `sessionId` join, transcript location. Preference-file differences (`claude_desktop_config.json` UI/simulator/Chrome-extension prefs, `config.json` updater/quit keys, `git-worktrees.json` pools, Linux-only `os-entry-points.json`, Mac-only `vm-support-probe.json`, `chrome-import-sites.json`) are irrelevant to the reader.
