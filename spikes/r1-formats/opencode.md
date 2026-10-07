# opencode session storage (R1)

Inspected: **opencode 1.18.32** (`opencode --version`; npm `opencode-ai`, `/usr/local/bin/opencode` → `~/.nvm/versions/node/v24.15.0/bin/opencode`, running image `…/node_modules/opencode-ai/bin/opencode.exe`, Mach-O x86_64), macOS 26.7.1 Intel, 2026-10-07. Sessions in the store were written by versions 1.15.10 … 1.18.32 (`session.version`). Linux not inspected; paths follow XDG (`$XDG_DATA_HOME`, `$XDG_STATE_HOME`), expected identical.

Method: queries against **copies** of the DB (counts below are from a copy taken 2026-10-07 20:25 UTC: 106 sessions, 97 top level, 1763 messages, 11 projects; earlier figures in this research were 99 → 104 as throwaways were added; figures marked *(r3)* come from a copy taken 21:04 UTC with 107 sessions, after one throwaway was deleted and two were added), plus throwaway TUI sessions under a pty (`opencode/big-pickle`, temp dirs with `opencode.json` `{"permission":{"bash":"ask","edit":"ask"}}`; the parallel-tools dir added `"sleep *": "allow"`). During runs the live DB was cloned (`cp -c`) at each moment of interest and the owning process tree was read with `proc_pidinfo` (µs start times).

## 1. Files

| Path | What | Switchyard use |
|---|---|---|
| `~/.local/share/opencode/opencode.db` (+ `-wal`, `-shm`) | SQLite (Drizzle), **everything**: projects, sessions, messages, parts, event log. 242 MB here, WAL mode; `-wal`/`-shm` persist even with no opencode running. | the main source |
| `~/.local/share/opencode/log/opencode.log` | One shared append log for all processes (17.5k lines today), `key=value` lines, `run=<8 hex>` per process (**no pid**). INFO level only. Older per-run files `log/2026-05-26T202115.log`. | waiting hint for non-bash tools (§4) |
| `~/.local/share/opencode/snapshot/<project id>/` | git object store for file snapshots/undo | no |
| `~/.local/share/opencode/storage/` | pre-SQLite JSON store; now only `migration` + one `session_diff/*.json` | no |
| `~/.local/share/opencode/tool-output/tool_*` | spilled large tool outputs | no |
| `~/.local/share/opencode/auth.json` | credentials | **never read** |
| `~/.local/state/opencode/{prompt-history.jsonl,frecency.jsonl,kv.json,model.json,locks/}` | TUI input history, UI prefs, recent models; `locks/` empty except transient locks | no |
| `~/.config/opencode/opencode.json[c]`, `<project>/opencode.json` | config (permissions, default agent/model) | no |
| `<repo>/.git/opencode` | 40-byte file holding the project id (root-commit sha), written **into the user's repo** the first time opencode runs there (seen in the throwaway repo and in `~/Projects/switchyard/.git/opencode`, created 15:16 today by this research). Not written for a repo with no commits. | no |

There is **no per-process or per-session live file** and the TUI holds no per-session file open. `lsof` on a running TUI shows only `opencode.db{,-wal,-shm}`, `log/opencode.log`, the tty, the cwd, and (with no `--port`) **no listening socket**.

**Log lines that matter** (all carry `timestamp=… run=…`):
- `message=created id=ses_… slug=… directory=…` (session created), `message=loop session.id=ses_… step=N` (each agent-loop step), `message="exiting loop" session.id=…` (turn over; not logged after a rejection).
- `message=evaluated permission=<p> pattern=… action.action=allow|ask|deny` for every permission check.
- `message=asking id=per_… permission=<p> patterns=[…]` when a permission prompt is shown. **No line is written when it is answered** (approve or reject).
- `message=asking id=que_… questions=N` and `message=replied requestID=que_… answers=…` for the `question` tool (both directions are logged). Per the review, `plan_exit` also asks through `que_` (not observed here); the rules treat it like `question`.
- In both 1.17.x and 1.18.x the `asking` line is written 3–6 ms after the tool part's `state.time.start` *(r3, matched per session run: 1.17 bash 3–4 ms, read 4 ms; 1.18 read 3–5 ms, bash mostly ±3 ms; larger offsets are a parallel part's ask)*. The rules accept an ask from 50 ms before `time.start` on (clock/ordering skew).
- The `run` id links lines to a process but not to a pid; `session.id=` on `loop` lines links a run to a session.

## 2. Record shapes (opencode.db)

Times are integer **ms since epoch**. Ids: `ses_` + 12 hex (time-based, **descending**: newer sorts first) + 14 base62; `msg_`, `prt_`, `per_`, `que_`, `evt_` are ascending time-based (but see the event cursor note). Full DDL is in each fixture.

**`project`**: `id` (= sha of the repo's root commit, e.g. `c6bd0e59…`; `global` for any non-git dir **and for a git repo with no commits** (tested), `worktree='/'`), `worktree` (repo root), `vcs` (`git`/NULL), `name`, `time_created`, `time_updated`, `sandboxes` (JSON array). `project_directory(project_id, directory, type)` lists extra dirs of the same project (`type='git_worktree'`).

**`session`** (one row per conversation, sub-agent runs are their own rows):

| column | meaning |
|---|---|
| `id`, `slug` (`eager-tiger`) | identity |
| `project_id` | → `project.id` |
| `parent_id` | set for sub-agent (task tool) sessions; NULL for top level |
| `directory` | **absolute cwd of the session** = resume cwd |
| `path` | `directory` relative to project worktree, no leading slash |
| `title` | `New session - <ISO>` until the title model renames it (~2 s after the first prompt) |
| `version` | CLI version that created it |
| `agent`, `model` (JSON `{"id","providerID"}`) | last used |
| `time_created`, `time_updated` | `time_updated` moves at turn start, at step boundaries and at turn end; **not** on the title rename and not on every streamed part |
| `time_compacting` | non-NULL while a compaction runs |
| `time_archived` | non-NULL when archived in opencode (0 of 106 here) → status `archived` |
| `cost`, `tokens_*`, `summary_*`, `share_url`, `revert`, `permission`, `workspace_id`, `metadata` | not needed |

**`message`** (`id, session_id, time_created, time_updated, data` JSON). `data` keys:
- user: `role:"user"`, `time.created`, `agent`, `model{providerID,modelID}`, `summary`.
- assistant: `role:"assistant"`, `parentID` (the user message), `mode`, `agent`, `path{cwd,root}`, `modelID`, `providerID`, `tokens`, `cost`, `time{created, completed?}`, `finish?`, `error?`.
  - `time.completed` absent ⇔ the step is still streaming/running, **or the process died** (they are never repaired, not even when the session is reopened).
  - All 1,605 assistant messages by (`finish`, completed, `error.name`): `tool-calls` 1392 (another assistant message normally follows within ms; when it does not, the turn ended, e.g. a rejected permission), `stop` 171, `unknown` 5, `error` 1 (no error object; the session went on), no `finish` + `MessageAbortedError` 12, no `finish` + `APIError` 9, no `finish` + `UnknownError` 6, **no `finish` and no `error`, completed** 4 (*(r3)* 5 with one throwaway: 2 are **user-shell carriers** (see `tool` below: 1 real, 1.17.17, plus the throwaway), 3 have no parts, zero tokens and an ordinary parent prompt (1.17.18 ×2, 1.18.9; cause unknown)), not completed 5 (4 from dead processes before this research, 1 from the kill test).
  - `error{name, data}`: `MessageAbortedError` (`data.message:"Aborted"`, user interrupt), `APIError` (`data.{message, statusCode, isRetryable, responseHeaders, responseBody, metadata}`; 400/403/404 here), `UnknownError` (`data.message`, e.g. provider misconfiguration). No reset time is stored; `retry-after` would only be inside `responseHeaders`.

**`part`** (`id, message_id, session_id, time_created, time_updated, data`). `data.type`:
- `text` (`text`, `synthetic?`, `time`): user prompt or assistant prose. `synthetic:true` = injected, skip.
- `reasoning`, `step-start`, `step-finish` (`reason`, `tokens`, `cost`), `patch`, `file`, `compaction`, `subtask`.
- `tool` (`tool`, `callID`, `state`): `state.status` goes `pending` → `running` (`input`, `time.start`) → `completed` | `error` (`time.end`). Permission is asked **after** `running` is written, so `time.start` includes any wait for the user. `pending` parts carry no `time.start`.
  - **Version difference in `time.start`** *(r3)*: the meaning is the same in 1.17.x and 1.18.x (the moment `running` is written; the ask follows 3–6 ms later). What differs is how long a part sits in `pending` first: `running − pending` p50 is 143 ms (bash) / 6 ms (read) in 1.17.x and 605 ms (bash) / 177 ms (read) / 211 ms (other) in 1.18.x (1.18 writes `pending` earlier, while the call's input still streams). So `now − time.start` measures the same thing in both; only the invisible pending phase grew.
  - **Several tool parts can be `running` at once** *(r3)*: the model issues parallel calls in one step. 102 assistant messages (99 before this round's throwaways) have tool parts whose `time.start`–`time.end` intervals overlap; 26 have an overlapping bash+bash pair (the review counted 45; the definitions differ). Waiting must be judged over all running parts (§4).
  - **`bash` writes `state.metadata = {"output": ""}` the moment the command starts executing**, i.e. after the permission is granted (or immediately when allowed by config); output then streams into `metadata.output`. This is the storage signal for "approved and executing" **for model-issued bash**. *(r3)* Across the event log 1022 of 1027 bash parts got `metadata` while running. Of the 12 with a `running` → `metadata` gap over 1 s, **11 were permission waits** (6.8–48.8 s, each matched to an `asking id=per_` line) and **1 is a user shell** (`prt_f48351ba90014lv8imhzZk6WKI`, 3.1 s until its first output). Of the 5 that never got `metadata` while running, 4 were asked and rejected, 1 is a user shell with no output (throwaway). The round-2 text called the long gaps "permission prompts" without checking; that was wrong for the user-shell case.
  - **User shell (`!cmd` typed in the TUI)** *(r3)*: runs through a different path. Shape: a user message whose only part is `text` with `synthetic:true` and text exactly `The following tool was executed by the user`; then an assistant message (`parentID` = that user message) with **no `step-start`, zero tokens, no `finish`**, whose single `bash` part goes **straight to `running` (no `pending`)**; `metadata` is written **only with the first output chunk**, so a quiet command shows `running` without `metadata` for its whole run, which is identical to a permission wait unless the parent marker is checked. No permission is ever asked; the child is `/bin/zsh -l -c <cmd>` (a login shell) instead of the model path's `/bin/zsh -c`. When it ends, the assistant message is completed with no `finish` and no `error`: this is the "completed, no finish, no error" shape above (§4 maps it to idle, outcome ended).
  - `task` writes `metadata.sessionId` (the child session) when the sub-agent starts; `websearch` and `edit` also write metadata while running. `read`, `glob`, `grep`, `write`, `webfetch`, `apply_patch`, `question`, `todowrite`, `skill` and MCP tools write nothing between `running` and the end.
  - A rejected permission ends the part `status:"error"`, `error:"The user rejected permission to use this specific tool call."` (exact string); the message completes with `finish:"tool-calls"` and nothing follows. The binary has two look-alikes: `…tool call with the following feedback: <text>` (reject with feedback, PermissionCorrectedError) and `The user has specified a rule which prevents you…` (config deny). Neither was seen in the store; only the exact plain string counts as "rejected" in §4.
  - An interrupted tool ends `completed` with "User aborted the command" in its output.
  - `question` (`input.questions[{question, header, options}]`, `metadata.answers` at the end) is the agent asking the user; it is `running` exactly while the question is on screen. 2 uses in the real DB.

**`event`** (`id` text PK, `aggregate_id` = session id, `seq`, `type`, `data`) + **`event_sequence(aggregate_id PK, seq, owner_id)`**: an append-only change log of every write: `session.created.1`, `session.updated.1` (`info` = full session), `message.updated.1` (`info`), `message.part.updated.1` (`part`, `time`), `session.next.model.switched.1`. `seq` is per session, gapless from 0 (checked: 0 gaps in 28,181 events); `event_sequence.seq` = the latest. 102 of 106 sessions have events (4 predate it). `owner_id` is NULL everywhere here. **Nothing links `event_sequence` to `session`**: `event.aggregate_id` → `event_sequence` cascades, but `event_sequence` has no foreign key to `session` (`message`/`part` do cascade from `session`). No delete event is persisted (the `event` table has only the 5 types above, *(r3)* also after a delete). The fixtures' intermediate states were rebuilt by replaying it.

`permission` = "always allow" grants (0 rows); `session_input`, `session_message`, `session_context_epoch`, `todo`, `workspace` are not needed. `account`, `control_account`, `credential` hold secrets: **never select from them**.

## 3. Live behaviour observed (pty, DB clones + process tree)

| moment | session row | last assistant `message.data` | tool part | process / log |
|---|---|---|---|---|
| TUI open, no prompt | no row yet | n/a | n/a | `opencode …`; MCP servers start as children (~18 s after launch here) |
| prompt sent | row created, title renamed ~2 s later | `time.created` only | user `text` | log `created`, `loop step=0` |
| model streaming | | no `completed` | `step-start`, `reasoning`, `text` | |
| **bash permission prompt** | unchanged | no `completed` | `running`, `time.start`, **no `metadata`**; then no writes | log `asking id=per_…`; no new child process |
| approved, bash executing | | no `completed` | **`running` + `metadata.output:""`** (written ~10 ms before the child starts) | child process started after the ask: `/bin/zsh -c sleep 40 && echo done` (+ `sleep 40`), or for a simple command **just `sleep 120`** (zsh execs it) |
| *(r3)* **two bash calls in one step**, first asks, second allowed by config | | no `completed` | part 1 `running`, no `metadata`; part 2 (last) `running` + `metadata` | prompt for part 1 on screen while part 2's `sleep 40` runs |
| *(r3)* **user shell** `!sleep 20` | | user msg = synthetic marker; assistant msg without `step-start`, 0 tokens | `bash` straight to `running`, **no `metadata`** until output or the end | `/bin/zsh -l -c sleep 20`; no `asking` line |
| **write/edit permission prompt** | | no `completed` | `write` `running`, no `metadata` (same as while it executes) | log `evaluated permission=edit … action=ask`, `asking id=per_… permission=edit` |
| **question on screen** | | no `completed` | `question` `running` | log `asking id=que_… questions=1`; answering logs `replied requestID=que_…` |
| permission **rejected** | | `completed`, `finish:"tool-calls"`, nothing after | `error`: "The user rejected permission…" | no log line at all |
| turn done | `time_updated` bumped | `completed`, `finish:"stop"` | | log `exiting loop` |
| Esc Esc during bash | | `completed`, no `finish`, `error.name:"MessageAbortedError"` | → `completed` | child killed |
| `/new` in same TUI | **new session row, same process** | | | same pid |
| sub-agent (`task` tool) | child row `parent_id`=parent | parent's `task` part `running` with `metadata.sessionId` until the child finishes | | same pid |
| `/exit` | nothing written | | | prints `Continue  opencode -s <id>` |
| **`kill -9` while bash executing** | unchanged | **stays without `completed` forever** | stays `running` + `metadata` | the `sleep` child is orphaned and keeps running |
| **reopened with `opencode -s` after the kill** | unchanged | **still not completed; nothing repaired** | still `running` | the TUI draws the dead tool with a spinner; the next prompt simply appends a new user/assistant pair after it |

**Waiting is not persisted as such**, but for model-issued bash it can be read exactly: `running` without `metadata` = not yet executing (user shells excluded by their parent marker). For other tools storage cannot separate "waiting for permission" from "executing" (both are `running` with no further writes); only the log's `asking` line can.

**Exact status needs `--port`.** Started with `--port 47613`, the TUI listens on 127.0.0.1. `GET /session/status` returns `{"ses_…":{"type":"busy"}}` (`{}` when idle; `retry` exists in the API). `GET /permission` returns the pending requests (`id, sessionID, permission, patterns, metadata, tool{messageID,callID}`). Without `--port` (default 0) no socket is open.

## 4. Status derivation (proposal, total)

Reference implementation: `tools/check_status.py` (`oc_status`), run against every fixture (`python3 tools/check_status.py` → all cases pass).

**Inputs**: the process table (argv, cwd, pid, **start time**), per candidate session the last message (by `time_created, id`), its parts and its child sessions, `now`, and optionally the tail of `opencode.log`.

1. **Live processes**: argv[0] basename `opencode` (image `opencode.exe` / `opencode`), excluding subcommands `serve`, `web`, `attach`, `acp`, `mcp`, `models`, `session`, `export`, `stats`, `db`, `debug`. Include `opencode`, `opencode [project]`, `opencode -s|--session <id>`, `-c|--continue`, `opencode run …`. (Python MCP servers named `opencode-mcp-server` must not match: argv[0] is `python`/`uv`.)
2. **Process → session** (no authoritative link exists):
   - `-s/--session <id>` in argv → that id. If the user switched sessions inside the TUI, this is stale.
   - Otherwise, project dir = the positional `[project]` or the process cwd. Pick the top-level session (`parent_id IS NULL`) with `directory` = that dir and `time_updated ≥ proc_start − 2 s` (`same_start_tolerance_s`), latest `time_updated`. **Compare paths after `realpath` on both sides** (macOS `/tmp` → `/private/tmp`, `/var` → `/private/var`, symlinked project dirs). Whether opencode resolves symlinks before storing `directory` was not tested (the throwaways were started from already-resolved paths), and a positional `[project]` argument is as typed, so neither side can be trusted to be canonical.
   - `-c` → the latest session in that dir.
   - Two TUIs in one dir are ambiguous: give each its most recent distinct session, else `unknown`.
   - A process with no session yet (no prompt sent) → no tile.
3. **Status of session S** (M = last message; every M lands in exactly one branch):
   - `time_archived` set → **archived**.
   - **M is a completed assistant message** (terminal; same answer live or not, except where noted):
     1. `error.name = MessageAbortedError` → **idle**, outcome interrupted.
     2. any other `error`, or `finish = "error"` → **error** if live (show `error.name`, `data.statusCode`, `data.message`; no reset time), else idle with outcome error.
     3. `finish = "tool-calls"`: a tool part ended with the rejected-permission error → **idle**, outcome rejected. Otherwise, live and `now − time.completed < 5 s` → **busy** (the loop is about to write the next assistant message); else **idle** (outcome stopped).
     4. any other `finish` (`stop`, `length`, `unknown`, …) or no `finish` → **idle**.
   - **M is incomplete** (a user message, or an assistant message without `time.completed`):
     1. not live → **idle**, outcome interrupted (dead turn).
     2. **stale guard**: live but `M.time.created < proc_start − 2 s` (`same_start_tolerance_s = 2`, as for process identity in the spec) → the turn belongs to a previous, dead process (crash then `opencode -s`) → **idle**, outcome interrupted. The tolerance absorbs coarse process start times (`ps` reports whole seconds) and clock skew; a real resume is always seconds or more after the dead turn's message (55 s in the kill test).
     3. `time_compacting` set, or M is a user message → **busy**.
     4. a child session (`parent_id = S`) whose own status is waiting → **waiting** (propagate).
     5. collect **all** tool parts of M in `pending`/`running` (none → **busy**, the model is streaming).
     6. **user shell**: M's parent user message has a `synthetic` text part equal to `The following tool was executed by the user` → **busy** (it never asks; its bash has no `metadata` until first output).
     7. judge each collected part, with `age = now − state.time.start` (a `pending` part has no `time.start`: age 0, busy; asks only come after `running`):
        - `question` or `plan_exit` → question.
        - `bash`, or `task` with `metadata`: no `metadata` and `age ≥ 1 s` → permission; else busy. Exact for model-issued bash.
        - `task` without `metadata`, `age ≥ 1 s` → permission. **Assumed, not observed**: no throwaway made `task` ask (it is allowed by default config).
        - any other tool: `age < 2 s` → busy. Otherwise permission (inferred) if the log has an `asking id=per_…` line from S's run (the `run` of the latest `session.id=S` line) at or after `state.time.start − 50 ms`, with no later `loop session.id=S` line; else busy.
     8. **Any part qualifies** (parallel tools, §2): any question → **waiting** (question); else any permission → **waiting** (permission); else any inferred permission → **waiting** (permission, inferred); else **busy**. Judging only the last part was wrong: in the `parallel-waiting` fixture the last part executes while the first waits.
4. **Not live** sessions are history: shown idle (or archived) with the outcome above.

**Waiting options re-evaluated** (review H1/H2, corrected in round 3). Round 2 read `time.end − time.start` as run time, but that *includes* permission waits: the "grep 954 s" and "read 1027 s" maxima were Arthur's `external_directory` permission prompts left open for 16 and 17 minutes, not slow tools. *(r3)* Redone with waits removed: the log (from 2026-06-16, covering every tool part in the store) has 24 permission asks (12 `external_directory`, all Arthur's; 11 `bash` and 1 `edit`, mostly this research's throwaways) and 3 `que_` asks; each part with an ask line within [start − 0.1 s, start + 2 s] in its session's run is set aside (for bash, wait = `running` → `metadata`, run = `metadata` → end); user shells (2) are excluded. Execution time of the rest (`time.end − time.start`):

| tool | n | p50 | p90 | max | > 2 s | > 10 s |
|---|---|---|---|---|---|---|
| bash | 1020 | 0.0 s | 0.3 s | 485 s | 28 | 13 |
| read | 728 | 0.0 s | 0.1 s | 21.3 s | 24 | 13 |
| edit (writes `metadata`) | 105 | 1.2 s | 1.3 s | 2.8 s | 3 | 0 |
| glob | 104 | 0.1 s | 0.5 s | 16.5 s | 1 | 1 |
| grep | 65 | 0.1 s | 0.2 s | 2.0 s | 0 | 0 |
| write | 49 | 0.2 s | 0.2 s | 4.3 s | 1 | 0 |
| task | 16 | 16.6 s | 1301 s | 1739 s | 9 | 8 |
| webfetch | 11 | 0.1 s | 9.0 s | 9.7 s | 2 | 0 |
| MCP `gemini_ask` | 2 | | | 67.8 s | 2 | 2 |

Asked waits (wait, plus run where inseparable): bash p50 26.6 s / max 320 s; read 0.1–1027 s; grep 2.7–954 s; write 38 s; question 9.7–33.5 s. The read rows over 10 s had no ask line found; an ask the run-to-session attribution missed would inflate them, so treat 21 s as an upper bound.

So execution is short for most non-bash tools, but not always: a "running ≥ 2 s → waiting" heuristic for tools other than bash/task/question would have shown ~30 false waiting periods among ~1,000 un-asked calls (24 read, 1 glob, 2 webfetch, 1 write, 2 MCP), each lasting up to 68 s, while catching the 13 non-bash asks. Option (a) shows none of those false positives.
- **(a) storage + log, no network (recommended).** bash is exact from `metadata` (task assumed exact, not observed); question is exact by tool name. For the remaining tools, waiting is shown only when opencode actually asked (the log's `asking` line). Tools allowed by config never produce an `asking` line, so the un-asked long calls above (read 21 s, glob 16.5 s, MCP 68 s) stay busy. Residual errors: (1) after the user approves a non-bash tool it shows waiting until the tool completes (no log line marks approval); from the table that is ≤ 2 s for grep, ≤ 4.3 s for write, ≤ 21 s for read. (2) If the log is unreadable or rotated, non-bash prompts show busy (13 of the 27 asks in the log were non-bash permissions). Cost: tail-reading a shared log (17.5k lines today; read only the bytes appended since the last poll).
- **(b) `--port`**: exact for every tool via `GET /permission`, but only for TUIs Arthur starts with `--port N`, and it is a localhost HTTP call (spec §3, "no network calls of its own", read literally forbids it). **Arthur decides.**
- **(c) busy only**: never shows waiting for opencode. Wrong for every bash/question prompt, which (a) gets exactly right.

Sub-agent sessions (`parent_id` set) are not tiles. They count for their parent through step 3 (`task` part running with `metadata`) and the child propagation rule.

## 5. Index, prose, resume

- **Index / change cursor**: poll `SELECT aggregate_id, seq FROM event_sequence` (one row per session, 0.29 ms on the 242 MB copy) and diff it against the previous snapshot: changed `seq` = session changed. Then read those sessions' rows.
- **Deletion = the `session` row is absent.** *(r3)* `event_sequence` is not tied to `session` (§2), so a vanished `event_sequence` row is only a hint and a surviving one proves nothing. Each poll also reads `SELECT id FROM session` (107 rows, sub-ms) and drops tiles whose id is gone. **Tested once** on throwaway `ses_ee7f9e2b9ffeTEPYOrXLbqcLcA` with `opencode session delete <id>` (1.18.32): the `session` row, its messages, parts, events and the `event_sequence` row all disappeared, and no delete event row was written (1.18.32 has a `session.deleted` bus event, but it is not persisted in `event`). 0 orphan `event_sequence` rows exist afterwards. Do **not** use `event.rowid` (implicit rowid of a text-PK table: `VACUUM` may renumber it, deleted ids can be reused) or `event.id` (not monotonic: 2 inversions in 28,181 rows in rowid order, ids come from several processes' clocks). The 4 sessions without events never change; read them once at start. `session.time_updated > ?` is a full scan (no index on it; 0.29 ms at 106 rows) and does not move on title changes.
- **Prose**: messages in `time_created` order. User prompt = its `text` parts (not `synthetic`). Assistant prose = `text` parts. Tool calls = `tool` parts (`tool`, `state.input`). First user text = the prompt for search.
- **Resume**: `opencode -s <session.id>`, run in `session.directory`. The TUI prints exactly this on exit (`Continue  opencode -s ses_…`).
  - **Tested by hand**: `cd {{CWD}} && opencode -s ses_ee8332ecbffeu076APcF1p0Qhk` reopened the session (title "Creating hello.txt with echo command"). Asked "What exact shell command did you run first in this session?", it answered `echo hello > hello.txt`. The new user and assistant messages landed in `ses_ee8332ecbffeu076APcF1p0Qhk`.
  - **Tested after a crash**: `ses_ee7fff2b7ffec3KUxgT7CMk3D0` was `kill -9`ed while an approved `sleep 120` ran, then reopened with `opencode -s`. The dead turn stays incomplete (assistant without `completed`, bash part `running`) and the TUI draws it with a spinner; a new prompt worked normally and was appended after it. Hence the stale guard in §4.
  - Model on resume: the resumed turns used `big-pickle`, which was both the session's model and the most recently used model, so whether `-s` keeps the session's model or the TUI's default is **not proven**.
  - From another cwd, `-s` still works: the instance rebinds to `session.directory` (`pwd` tool → original dir; that dir's `opencode.json` applied). But the process cwd is then wrong for §4 step 2, so always resume in `session.directory`.
- **Runs**: `opencode run …` sessions land in the same DB. Summary runs (spec §2) must use a private cwd and be filtered out by `directory`.

## 6. Reading the DB safely

- Never open the live store in tests or tools; fixtures and analysis here used copies (`cp` of db + `-wal` + `-shm`, or an APFS clone `cp -c`).
- Switchyard itself must read the live DB: open `file:<path>?mode=ro` (uri) **only when `-wal` exists**. It takes short shared WAL read locks; keep no transaction open between polls. opencode keeps its `-wal` (0 bytes when idle) even with no process running, so in practice it always exists.
- Without `-wal`, `mode=ro` behaves differently by SQLite build: Python's 3.53.4 **creates** empty `-wal`/`-shm` next to the DB; the CLI's 3.51.0 fails with `unable to open database file (14)`. Neither is acceptable in someone else's store. Use `immutable=1` in that case (see agy.md §6 for the race and the retry rule).
- Never touch `account`, `control_account`, `credential`, `auth.json`.

## 7. Fixtures (`fixtures/opencode/`, scrubbed, from throwaway sessions)

Each fixture is a self-contained `X.sql` (real DDL and indexes for `project, session, message, part, event_sequence, event` + rows) and `X.expected.json` (`session`, `now_ms`, `timing`, and `cases`: owning process start time or null, optional log lines, expected status). Placeholders: `{{CWD}}` = the throwaway session dir, `{{CWD_REL}}` = the same without its leading slash (as `session.path` / `path.root` store it); `{{HOME}}`, `{{HOME_REL}}` and `{{USER}}` replace the home dir, the home dir without its leading slash, and the username anywhere else (applied after the dir maps). `timing` says which times are measured (`proc_pidinfo` start, snapshot time), approximate (a run's first log line, at most ~1 s after the real process start) or chosen (a `now` anywhere inside an observed window); no case sits within 2 s of a boundary except the tolerance cases, which are set relative to the stored `time.created`. Load with `sqlite3 :memory: '.read X.sql'`. Check all with `python3 tools/check_status.py`. Generator: `tools/mk_opencode_fixture.py --db <copy>` (`--upto-rowid` replays `event` and keeps only events up to that row).

| fixture | state | expected (live / not live) |
|---|---|---|
| `waiting-permission` | bash `running`, no `metadata`, prompt on screen | waiting (permission); busy if < 1 s old; process start 1.5 s after `time.created` → still waiting, 2.5 s → idle (stale guard tolerance) / idle |
| `parallel-waiting` *(r3)* | two bash parts `running`: the first without `metadata` (prompt on screen), the last with `metadata` (auto-allowed `sleep 40`) | waiting (permission); busy if < 1 s old / idle |
| `user-shell` *(r3)* | user typed `!sleep 20`: synthetic marker parent, bash `running` without `metadata`, no ask | busy (user-shell) / idle |
| `user-shell-done` *(r3)* | the same, finished: assistant completed, no `finish`, no `error` | idle, outcome ended |
| `bash-executing` | approved bash, `running` + `metadata.output` | busy / idle |
| `write-waiting` | write tool `running` during its permission prompt; log lines included | waiting (permission, inferred) with the log; busy without it / idle |
| `question-waiting` | `question` tool `running` | waiting (question) / idle |
| `stale-after-crash` | `kill -9` while bash executed; identical after `opencode -s` | idle (stale guard) for the reopened process; busy for the original process / idle |
| `rejected` | final state; last turn `finish:"tool-calls"`, bash part rejected; also contains the crashed turn earlier | idle, outcome rejected |
| `interrupted` | turn aborted (`MessageAbortedError`) | idle, outcome interrupted |
| `subagent-idle` | git project (`project.id` = root commit), parent + child session (`parent_id`, `task` part `metadata.sessionId`) | parent idle, child not a tile |
| `api-error` | **synthesized**: a throwaway `opencode run` session cut after the assistant message was created, then given the `APIError` shape seen in 9 real messages (real errors carry Arthur's cloud project ids) | error (APIError 404) / idle, outcome error. *(r3)* The `.sql` is unchanged from round 2 (its base throwaway was removed by the delete test); only `expected.json` was rewritten |

## 8. Known gaps (phase 5 must handle)

- **Fixture coverage.** No fixture for: compaction (`time_compacting`); a waiting child session propagating to its parent; `task` asking for permission (rule assumed); `finish:"tool-calls"` inside the 5 s loop gap (busy); `archived`; process → session mapping (`-c`, positional `[project]`, two TUIs in one dir); the inferred-permission path combined with parallel parts; `plan_exit`; reject-with-feedback; rows written by 1.17.x.
- **Mapping after `/new` or an in-TUI session switch.** The process keeps its argv, so `-s <old id>` points at the old session while the user works in a new one (same pid, same dir). Without `-s` the "latest session in this dir updated since process start" rule follows the switch once the new session has a row. Phase 5 should prefer a session in the same directory created after the process started over a stale `-s` id, and accept `unknown` when two candidates are equally recent.
- **Model not found (from the review, not reproduced here).** The turn can stop with the user message last and no assistant message, which §4 maps to busy for as long as the process lives. Needs a timeout rule (e.g. user message last, older than N s, no `loop session.id=S` log line after it → idle) once the exact shape is captured.
- **`pending` parts have no `time.start`.** They count as busy (age 0). A part stuck in `pending` (stream died mid-input, process alive) would stay busy. Not seen.
- **Reject with feedback / config deny.** Only the exact plain rejection string counts as "rejected" (one-line fix this round). That the feedback variant (`PermissionCorrectedError`) and the deny variant let the loop continue is assumed from their names and the binary's strings, not observed; if either can end a turn, the turn shows busy for 5 s and then idle (outcome stopped), which is acceptable.
- **`plan_exit`** is treated like `question` (one-line fix this round) on the review's evidence that it asks via `que_`; not observed here.
- **Log-dependent paths.** Inferred permission needs the shared log; log rotation or an unreadable log turns non-bash prompts into busy. The log has no pid, so the run → session link relies on `session.id=` lines.
