# R2: Mac vs Linux desktop format, checklist

Mac column: what ccsession's reader (`ccsession/reader.py`, `owner.py`, `daemon.py`) relies on, from the code and HISTORY.md §6, checked against this Mac on 2026-10-07 (`mac-baseline/`, collected with `collect.py`: Claude.app 2.26454.0, CLI 2.1.289). Linux column: fill from `linux-snapshot/` (the reviewed copy of `out-linux/`) and its deep-link files. "Reader impact" says what changes in the Rust port if Linux differs.

Mark each Linux cell **same**, **differs: …** or **absent**.

## A. Where things live

| # | Item | Mac (pre-filled) | Linux (pending) | Reader impact if different |
|---|---|---|---|---|
| A1 | Desktop data dir(s) | `~/Library/Application Support/Claude` (default instance) and `Claude-personal` (second instance). `discover_data_dirs()` globs `Claude*` that contain `claude-code-sessions/` | expected `~/.config/Claude` (spec §2) | data-dir discovery per platform (`$XDG_CONFIG_HOME/Claude*`) |
| A2 | Second instance possible | yes, `--user-data-dir=<dir>` from a launcher app (`open -na`) | ? (only one expected) | owner resolution may collapse to "the one instance" |
| A3 | Code session records | `<data dir>/claude-code-sessions/<acct-uuid>/<org-uuid>/local_<uuid>.json` (193 + 93 here); depth 2 below `claude-code-sessions/` | collector searches any depth and reports it | glob in `read_desktop_index` (make it recursive if Linux differs) |
| A4 | Other files beside records | `scheduled-tasks.json`, `archived-sessions.idx`, a uuid-named file, `backlog/*.json` under `<acct>/<org>/` (reader ignores them) | | none, unless `archived-sessions.idx` now matters for archive (see B5; worth a look on the Mac too) |
| A5 | Cowork records | `<data dir>/local-agent-mode-sessions/<acct>/<org>/local_<uuid>.json`, plus a `local_<uuid>/` folder with `.claude/projects/...` transcripts | | `_cowork_dir` transcript glob |
| A6 | Account folder | account id; no field inside the record equals it (here). Reader's `account` = folder name | | none |
| A7 | Live files | `~/.claude/sessions/<pid>.json` (shared by CLI and desktop). **New since HISTORY:** `<pid>.<64 hex>.key` beside each desktop live file (0600, 108 B; contents not read) | | ignore `*.key` in the live glob (`*.json` already does) |
| A8 | Transcripts | `~/.claude/projects/<slug>/<cliSessionId>.jsonl`; slug = cwd with non-alphanumerics → `-` (matched 149/192 and 64/93 here; worktree and renamed cwds differ, reader doesn't depend on it: it globs `projects/*/<id>.jsonl`) | | none |
| A9 | `CLAUDE_CONFIG_DIR` | unset; reader honours it for `~/.claude` | | none |

## B. Record fields (desktop `local_<uuid>.json`)

| # | Field the reader uses | Mac (pre-filled) | Linux (pending) | Reader impact |
|---|---|---|---|---|
| B1 | `sessionId` | `local_<uuid>`, equals the file name (286/286); = live file `hostSessionId` | | join key live ↔ record |
| B2 | `cliSessionId` | uuid, = transcript file stem (285/285 with a transcript) | | join key record ↔ transcript |
| B3 | `title` | string | | |
| B4 | `cwd` / `originCwd` | absolute paths; reader prefers `originCwd` | | project attribution |
| B5 | `isArchived` | bool, exactly one occurrence (archive rewrites that one flag) | | `set_archived` |
| B6 | `lastActivityAt`, `createdAt`, `lastFocusedAt` | int epoch ms | | `to_ms` |
| B7 | `completedTurns` | int | | |
| B8 | `postTurnSummary` | `{needs_action, status_category, status_detail, summarizes_uuid}`. **Note:** reader reads `needs_user`, which no current Mac record has (`needs_action` replaced it): a ccsession drift to fix in the port, not a Linux difference | | |
| B9 | `prs[]` | `{prNumber, url, repo, state, branch, baseRef, host, provider, own, ...}` | | |
| B10 | `writtenBranches[]` | strings (branch fallback) | | |
| B11 | `initialMessage`, `userSelectedFolders` | cowork records only | | |
| B12 | Full key set | `mac-baseline/keys.txt` `[record keys: ...]` | `linux-snapshot/keys.txt` | diff the two lists; list every key only on one side |

## C. Live file fields (`~/.claude/sessions/<pid>.json`)

| # | Field | Mac (pre-filled) | Linux (pending) | Reader impact |
|---|---|---|---|---|
| C1 | `entrypoint` for desktop sessions | `"claude-desktop"` (14/14); CLI `"cli"`; SDK `"sdk-cli"` | **the R2 "live-file entrypoint" answer** | consumers filter on it |
| C2 | `kind` | `"interactive"` | | |
| C3 | `hostSessionId` | `local_<uuid>` on desktop sessions, matches a record (14/14) | | live ↔ record join; without it Linux desktop sessions look like CLI |
| C4 | `procStart` | UTC asctime, `Aaa Aaa  9 99:99:99 9999` (`time.asctime(gmtime)`); matches `ps -o lstart` within 2 s (15/15) | | `same_start`; Linux platform layer reads `/proc/<pid>/stat` + btime instead of `ps` |
| C5 | `status` / `waitingFor` | idle, busy, waiting (`waitingFor: "input needed"` seen; HISTORY: "permission prompt"), `shell` (CLI only) | | `live_status` |
| C6 | Timestamps | `startedAt`, `statusUpdatedAt`, `updatedAt`, `nameSince`: int epoch ms | | |
| C7 | Fields new since HISTORY | `name`, `nameSource`, `nameSince`, `messagingSocketPath`, `peerFeatures[]`, `peerProtocol`, `pidDomain`, `version`, `updatedAt`, `bridgeSessionId` | | `pidDomain` may matter if Linux pids live in another namespace |

## D. Processes and owner (`owner.py`)

| # | Item | Mac (pre-filled) | Linux (pending) | Reader impact |
|---|---|---|---|---|
| D1 | Desktop main process | `/Applications/Claude.app/Contents/MacOS/Claude`; `owner.MAIN_EXE` matches args ending in `/Contents/MacOS/Claude` without `--type=` | exe path? | Linux `MAIN_EXE` equivalent |
| D2 | Data dir of an instance | `--user-data-dir=<dir>` on the main process; absent = default `Claude` | | `main_data_dir()` default per platform |
| D3 | Chain from live pid | `claude` (bundled CLI at `<data dir>/claude-code/<ver>/<hash>/claude.app/Contents/MacOS/claude`) → `Contents/Helpers/disclaimer [--pgroup] -- <cli> <args>` → `Claude` main | | ppid walk depth; a missing `disclaimer` hop is fine (walk stops at main) |
| D4 | Helpers | `--type=renderer / gpu-process / utility` children of main | | must not be taken for mains |
| D5 | CLI flags from desktop | `--output-format stream-json --input-format stream-json --permission-prompt-tool stdio --setting-sources ... --resume=<uuid>` etc. | | none (informational) |
| D6 | Snapshot | `mac-baseline/ps-tree.txt` | `linux-snapshot/ps-ef-forest.txt` (AC 3) | |

## E. Open

| # | Item | Mac (pre-filled) | Linux (pending) | Consequence |
|---|---|---|---|---|
| E1 | Link format | `claude://claude.ai/epitaxy/<hostSessionId>` (`daemon.DEEP_LINK`) | same link tried | |
| E2 | Handler registration | LaunchServices | `xdg-mime query default x-scheme-handler/claude` + `.desktop` `Exec=` | |
| E3 | Plain link, app running | goes to whichever process LaunchServices picks; no single-instance forwarding, so it can misroute between the two instances | `linux-snapshot/deeplink-running-*.md` | if it routes: Linux Open = `xdg-open <link>` |
| E4 | Plain link, app not running | (Mac uses `claude-open` to cold-start the right instance) | `linux-snapshot/deeplink-cold-*.md` | |
| E5 | Proof it landed | record `lastFocusedAt` changes | same check, automated | |
| E6 | Fallback | n/a | if E3 fails: terminal resume `claude --resume <cliSessionId>` in the cwd (R3) | spec §6 R2 "if it fails" |
