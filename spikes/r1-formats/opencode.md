# opencode session storage (R1)

Inspected: **opencode 1.18.32** (`opencode --version`; npm `opencode-ai`, `/usr/local/bin/opencode` → `~/.nvm/versions/node/v24.15.0/bin/opencode`, running image `…/node_modules/opencode-ai/bin/opencode.exe`, Mach-O x86_64), macOS 26.7.1 Intel, 2026-10-07. Sessions in the store were written by versions 1.15.10 … 1.18.32 (`session.version`). Linux not inspected; paths follow XDG (`$XDG_DATA_HOME`, `$XDG_STATE_HOME`), expected identical.

Method: queries against **copies** of the DB (counts below are from a copy taken 2026-10-07 20:25 UTC: 106 sessions, 97 top level, 1763 messages, 11 projects; earlier figures in this research were 99 → 104 as throwaways were added), plus throwaway TUI sessions under a pty (`opencode/big-pickle`, temp dirs with `opencode.json` `{"permission":{"bash":"ask","edit":"ask"}}`). During runs the live DB was cloned (`cp -c`) at each moment of interest and the owning process tree was read with `proc_pidinfo` (µs start times).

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
- `message=asking id=que_… questions=N` and `message=replied requestID=que_… answers=…` for the `question` tool (both directions are logged).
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
  - All 1,605 assistant messages by (`finish`, completed, `error.name`): `tool-calls` 1392 (another assistant message normally follows within ms; when it does not, the turn ended, e.g. a rejected permission), `stop` 171, `unknown` 5, `error` 1 (no error object; the session went on), no `finish` + `MessageAbortedError` 12, no `finish` + `APIError` 9, no `finish` + `UnknownError` 6, **no `finish` and no `error`, completed** 4 (3 with no parts, 1 ending in a completed bash part; versions 1.17.x), not completed 5 (4 from dead processes before this research, 1 from the kill test).
  - `error{name, data}`: `MessageAbortedError` (`data.message:"Aborted"`, user interrupt), `APIError` (`data.{message, statusCode, isRetryable, responseHeaders, responseBody, metadata}`; 400/403/404 here), `UnknownError` (`data.message`, e.g. provider misconfiguration). No reset time is stored; `retry-after` would only be inside `responseHeaders`.

**`part`** (`id, message_id, session_id, time_created, time_updated, data`). `data.type`:
- `text` (`text`, `synthetic?`, `time`): user prompt or assistant prose. `synthetic:true` = injected, skip.
- `reasoning`, `step-start`, `step-finish` (`reason`, `tokens`, `cost`), `patch`, `file`, `compaction`, `subtask`.
- `tool` (`tool`, `callID`, `state`): `state.status` goes `pending` → `running` (`input`, `time.start`) → `completed` | `error` (`time.end`). Permission is asked **after** `running` is written, so `time.start` includes any wait for the user.
  - **`bash` writes `state.metadata = {"output": ""}` the moment the command starts executing**, i.e. after the permission is granted (or immediately when allowed by config); output then streams into `metadata.output`. Across the event log: 1015 of 1018 bash parts got `metadata` while running; the gap from `running` to `metadata` was 0 ms (p50) and up to 30.9 s (permission prompts). This is the storage signal for "approved and executing".
  - `task` writes `metadata.sessionId` (the child session) when the sub-agent starts; `websearch` and `edit` also write metadata while running. `read`, `glob`, `grep`, `write`, `webfetch`, `apply_patch`, `question`, `todowrite`, `skill` and MCP tools write nothing between `running` and the end.
  - A rejected permission ends the part `status:"error"`, `error:"The user rejected permission to use this specific tool call."`; the message completes with `finish:"tool-calls"` and nothing follows.
  - An interrupted tool ends `completed` with "User aborted the command" in its output.
  - `question` (`input.questions[{question, header, options}]`, `metadata.answers` at the end) is the agent asking the user; it is `running` exactly while the question is on screen. 2 uses in the real DB.

**`event`** (`id` text PK, `aggregate_id` = session id, `seq`, `type`, `data`) + **`event_sequence(aggregate_id PK, seq, owner_id)`**: an append-only change log of every write: `session.created.1`, `session.updated.1` (`info` = full session), `message.updated.1` (`info`), `message.part.updated.1` (`part`, `time`), `session.next.model.switched.1`. `seq` is per session, gapless from 0 (checked: 0 gaps in 28,181 events); `event_sequence.seq` = the latest. 102 of 106 sessions have events (4 predate it). `owner_id` is NULL everywhere here. The fixtures' intermediate states were rebuilt by replaying it.

`permission` = "always allow" grants (0 rows); `session_input`, `session_message`, `session_context_epoch`, `todo`, `workspace` are not needed. `account`, `control_account`, `credential` hold secrets: **never select from them**.

## 3. Live behaviour observed (pty, DB clones + process tree)

| moment | session row | last assistant `message.data` | tool part | process / log |
|---|---|---|---|---|
| TUI open, no prompt | no row yet | n/a | n/a | `opencode …`; MCP servers start as children (~18 s after launch here) |
| prompt sent | row created, title renamed ~2 s later | `time.created` only | user `text` | log `created`, `loop step=0` |
| model streaming | | no `completed` | `step-start`, `reasoning`, `text` | |
| **bash permission prompt** | unchanged | no `completed` | `running`, `time.start`, **no `metadata`**; then no writes | log `asking id=per_…`; no new child process |
| approved, bash executing | | no `completed` | **`running` + `metadata.output:""`** (written ~10 ms before the child starts) | child process started after the ask: `/bin/zsh -c sleep 40 && echo done` (+ `sleep 40`), or for a simple command **just `sleep 120`** (zsh execs it) |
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

**Waiting is not persisted as such**, but for bash it can be read exactly: `running` without `metadata` = not yet executing. For other tools storage cannot separate "waiting for permission" from "executing" (both are `running` with no further writes); only the log's `asking` line can.

**Exact status needs `--port`.** Started with `--port 47613`, the TUI listens on 127.0.0.1. `GET /session/status` returns `{"ses_…":{"type":"busy"}}` (`{}` when idle; `retry` exists in the API). `GET /permission` returns the pending requests (`id, sessionID, permission, patterns, metadata, tool{messageID,callID}`). Without `--port` (default 0) no socket is open.

## 4. Status derivation (proposal, total)

Reference implementation: `tools/check_status.py` (`oc_status`), run against every fixture (`python3 tools/check_status.py` → all cases pass).

**Inputs**: the process table (argv, cwd, pid, **start time**), per candidate session the last message (by `time_created, id`), its parts and its child sessions, `now`, and optionally the tail of `opencode.log`.

1. **Live processes**: argv[0] basename `opencode` (image `opencode.exe` / `opencode`), excluding subcommands `serve`, `web`, `attach`, `acp`, `mcp`, `models`, `session`, `export`, `stats`, `db`, `debug`. Include `opencode`, `opencode [project]`, `opencode -s|--session <id>`, `-c|--continue`, `opencode run …`. (Python MCP servers named `opencode-mcp-server` must not match: argv[0] is `python`/`uv`.)
2. **Process → session** (no authoritative link exists):
   - `-s/--session <id>` in argv → that id. If the user switched sessions inside the TUI, this is stale.
   - Otherwise, project dir = the positional `[project]` or the process cwd. Pick the top-level session (`parent_id IS NULL`) with `directory` = that dir and `time_updated ≥ proc_start − 2 s`, latest `time_updated`.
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
     2. **stale guard**: live but `proc_start > M.time.created` → the turn belongs to a previous, dead process (crash then `opencode -s`) → **idle**, outcome interrupted.
     3. `time_compacting` set, or M is a user message → **busy**.
     4. a child session (`parent_id = S`) whose own status is waiting → **waiting** (propagate).
     5. take the last tool part of M in `pending`/`running` (none → **busy**, the model is streaming). With `age = now − state.time.start`:
        - `question` → **waiting** (question). Exact.
        - `bash`, or `task` with `metadata`: no `metadata` and `age ≥ 1 s` → **waiting** (permission); else **busy**. Exact for bash (H1 of the review: no process-table match is needed, so `zsh -c` exec'ing simple commands does not matter).
        - `task` without `metadata`, `age ≥ 1 s` → **waiting** (permission).
        - any other tool, `age < 2 s` → **busy**. Otherwise **waiting (permission, inferred)** if the log has an `asking id=per_…` line from S's run (the `run` of the latest `session.id=S` line) at or after `state.time.start`, with no later `loop session.id=S` line; else **busy**.
4. **Not live** sessions are history: shown idle (or archived) with the outcome above.

**Waiting options re-evaluated** (review H1/H2). Real tool durations (copy, `time.end − time.start`, which *includes* any permission wait): `task` avg 372 s / max 1739 s, `grep` max 954 s, `read` max 1027 s, `glob` max 16.5 s, `webfetch` avg 1.8 s / max 9.7 s, `write` max 4.3 s, MCP `gemini_ask` 56–68 s, `question` 9–34 s, bash max 485 s. A "running ≥ N s" heuristic would mislabel most of these, so the first proposal is withdrawn.
- **(a) storage + log, no network (recommended).** bash and task are exact from `metadata`; question is exact by tool name. For the remaining tools, waiting is shown only when opencode actually asked (the log's `asking` line). Tools allowed by config (read/glob/grep/MCP/task by default) never produce an `asking` line, so the long-running false positives above disappear. Residual error: after the user approves a non-bash tool, it shows waiting until the tool completes (no log line marks the approval); for write/edit/webfetch that is ≤ 10 s in the data. Cost: tail-reading a shared log (17.5k lines today; read only the bytes appended since the last poll).
- **(b) `--port`**: exact for every tool via `GET /permission`, but only for TUIs Arthur starts with `--port N`, and it is a localhost HTTP call (spec §3, "no network calls of its own", read literally forbids it). **Arthur decides.**
- **(c) busy only**: never shows waiting for opencode. Wrong for every bash/question prompt, which (a) gets exactly right.

Sub-agent sessions (`parent_id` set) are not tiles. They count for their parent through step 3 (`task` part running with `metadata`) and the child propagation rule.

## 5. Index, prose, resume

- **Index / change cursor**: poll `SELECT aggregate_id, seq FROM event_sequence` (one row per session, 0.29 ms on the 242 MB copy) and diff it against the previous snapshot: changed `seq` = session changed; a missing row = session deleted (FK `ON DELETE CASCADE`). Then read those sessions' rows. Do **not** use `event.rowid` (implicit rowid of a text-PK table: `VACUUM` may renumber it, deleted ids can be reused) or `event.id` (not monotonic: 2 inversions in 28,181 rows in rowid order, ids come from several processes' clocks). The 4 sessions without events never change; read them once at start. `session.time_updated > ?` is a full scan (no index on it; 0.29 ms at 106 rows) and does not move on title changes.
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

Each fixture is a self-contained `X.sql` (real DDL and indexes for `project, session, message, part, event_sequence, event` + rows; paths → `{{CWD}}`/`{{CWD_REL}}`) and `X.expected.json` (`session`, `now_ms`, and `cases`: owning process start time or null, optional log lines, expected status). Load with `sqlite3 :memory: '.read X.sql'`. Check all with `python3 tools/check_status.py`. Generator: `tools/mk_opencode_fixture.py --db <copy>` (`--upto-rowid` replays `event` and keeps only events up to that row).

| fixture | state | expected (live / not live) |
|---|---|---|
| `waiting-permission` | bash `running`, no `metadata`, prompt on screen | waiting (permission); busy if < 1 s old / idle |
| `bash-executing` | approved bash, `running` + `metadata.output` | busy / idle |
| `write-waiting` | write tool `running` during its permission prompt; log lines included | waiting (permission, inferred) with the log; busy without it / idle |
| `question-waiting` | `question` tool `running` | waiting (question) / idle |
| `stale-after-crash` | `kill -9` while bash executed; identical after `opencode -s` | idle (stale guard) for the reopened process; busy for the original process / idle |
| `rejected` | final state; last turn `finish:"tool-calls"`, bash part rejected; also contains the crashed turn earlier | idle, outcome rejected |
| `interrupted` | turn aborted (`MessageAbortedError`) | idle, outcome interrupted |
| `subagent-idle` | git project (`project.id` = root commit), parent + child session (`parent_id`, `task` part `metadata.sessionId`) | parent idle, child not a tile |
| `api-error` | **synthesized**: a throwaway `opencode run` session cut after the assistant message was created, then given the `APIError` shape seen in 9 real messages (real errors carry Arthur's cloud project ids) | error (APIError 404) / idle, outcome error |
