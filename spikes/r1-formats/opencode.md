# opencode session storage (R1)

Inspected: **opencode 1.18.32** (`opencode --version`; npm `opencode-ai`, `/usr/local/bin/opencode` → `~/.nvm/versions/node/v24.15.0/bin/opencode`, running image `…/node_modules/opencode-ai/bin/opencode.exe`, Mach-O x86_64), macOS 26.7.1 Intel, 2026-10-07. Sessions in the store were written by versions 1.15.10 … 1.18.32 (`session.version`). Linux not inspected; paths follow XDG (`$XDG_DATA_HOME`, `$XDG_STATE_HOME`), expected identical.

Method: read-only queries (`file:…opencode.db?mode=ro`) plus three throwaway TUI sessions under a pty (`opencode/big-pickle`, a temp dir with `opencode.json` `{"permission":{"bash":"ask","edit":"ask"}}`), polling the DB every 0.5 s while the TUI ran, approved, was interrupted and exited.

## 1. Files

| Path | What | Switchyard use |
|---|---|---|
| `~/.local/share/opencode/opencode.db` (+ `-wal`, `-shm`) | SQLite (Drizzle), **everything**: projects, sessions, messages, parts, event log. 241 MB here, WAL mode; `-wal`/`-shm` persist even with no opencode running. | the only source |
| `~/.local/share/opencode/log/opencode.log` | One shared append log for all processes, `key=value` lines, `run=<8 hex>` per process (no pid). Older per-run files `log/2026-05-26T202115.log`. | optional hint only (§5) |
| `~/.local/share/opencode/snapshot/<project id>/` | git object store for file snapshots/undo | no |
| `~/.local/share/opencode/storage/` | pre-SQLite JSON store; now only `migration` + one `session_diff/*.json` | no |
| `~/.local/share/opencode/tool-output/tool_*` | spilled large tool outputs | no |
| `~/.local/share/opencode/auth.json` | credentials | **never read** |
| `~/.local/state/opencode/{prompt-history.jsonl,frecency.jsonl,kv.json,model.json,locks/}` | TUI input history (`input,parts,mode`), UI prefs, recent models; `locks/` is empty except for transient locks | no |
| `~/.config/opencode/opencode.json[c]`, `<project>/opencode.json` | config (permissions, default agent/model) | no |

There is **no per-process or per-session live file** and the TUI holds no per-session file open. `lsof` on a running TUI shows only `opencode.db{,-wal,-shm}`, `log/opencode.log`, the tty, the cwd, and (with no `--port`) **no listening socket**.

## 2. Record shapes (opencode.db)

Times are integer **ms since epoch**. Ids: `ses_` + 12 hex (time-based, **descending**: newer sorts first) + 14 base62; `msg_`, `prt_`, `per_`, `evt_` are ascending time-based. Full DDL is in each fixture.

**`project`**: `id` (= sha of the repo's root commit, e.g. `c6bd0e59…` for a fresh `git init`; `global` for any non-git dir, `worktree='/'`), `worktree` (repo root), `vcs` (`git`/NULL), `name`, `time_created`, `time_updated`, `sandboxes` (JSON array). `project_directory(project_id, directory, type)` lists extra dirs of the same project (`type='git_worktree'` for worktrees).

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
| `time_created`, `time_updated` | `time_updated` moves at turn start/end and title changes, **not** on every streamed part |
| `time_compacting` | non-NULL while a compaction runs |
| `time_archived` | non-NULL when archived in opencode (0 of 99 here) |
| `cost`, `tokens_*`, `summary_*`, `share_url`, `revert`, `permission`, `workspace_id`, `metadata` | not needed |

**`message`** (`id, session_id, time_created, time_updated, data` JSON). `data` keys:
- user: `role:"user"`, `time.created`, `agent`, `model{providerID,modelID}`, `summary`.
- assistant: `role:"assistant"`, `parentID` (the user message), `mode`, `agent`, `path{cwd,root}`, `modelID`, `providerID`, `tokens`, `cost`, `time{created, completed?}`, `finish?`, `error?`.
  - `time.completed` absent ⇔ the step is still streaming/running.
  - `finish`: `tool-calls` (1385 here; another assistant message follows), `stop` (160), `unknown` (5), `error` (1), absent (8 + aborted/errored).
  - `error{name, data}`: `MessageAbortedError` (`data.message:"Aborted"`, user interrupt, 12 here), `APIError` (`data.statusCode`, `data.isRetryable`, `data.responseHeaders`, `data.message`; 9), `UnknownError` (6). No reset time is stored; `retry-after` would only be inside `responseHeaders`.

**`part`** (`id, message_id, session_id, time_created, time_updated, data`). `data.type`:
- `text` (`text`, `synthetic?`, `time`): user prompt or assistant prose. `synthetic:true` = injected, skip.
- `reasoning` (`text`, `time`), `step-start`, `step-finish` (`reason`, `tokens`, `cost`), `patch`, `file`, `compaction`, `subtask`.
- `tool` (`tool`, `callID`, `state`): `state.status` goes `pending` → `running` (`input`, `time.start`) → `completed` | `error`. An interrupted tool ends `completed` with "User aborted the command" in its output. A `task` tool part has `state.metadata.sessionId` = the child session.

**`event`** (`id, aggregate_id`=session id`, seq, type, data`) + `event_sequence(aggregate_id, seq)`: an append-only change log of every write: `session.created.1`, `session.updated.1` (`info` = full session), `message.updated.1` (`info`), `message.part.updated.1` (`part`, `time`), `session.next.model.switched.1`. Present for 95 of 99 sessions (older ones predate it). `max(rowid)` is a cheap global change cursor; the fixtures were rebuilt from it.

`permission` = "always allow" grants (0 rows); `session_input`, `session_message`, `session_context_epoch`, `todo`, `workspace` are not needed. `account`, `control_account`, `credential` hold secrets: **never select from them**.

## 3. Live behaviour observed (pty, 0.5 s polling)

| moment | session | last assistant `message.data` | parts | process |
|---|---|---|---|---|
| TUI open, no prompt | no row yet | n/a | n/a | `opencode …` alive |
| prompt sent | row created, title `New session - …`, renamed ~2 s later | `time.created` only | user `text` | |
| model streaming | | no `completed` | `step-start`, `reasoning`, `text` growing | |
| **permission prompt on screen** | unchanged | no `completed` | `tool` `state.status:"running"`, `state.time.start`, then **no writes at all** | no child |
| approved, bash running (`sleep 30`) | unchanged | no `completed` | same `running` tool part | child `/bin/zsh -c <cmd>` (own session, `Ss`) + grandchild |
| turn done | `time_updated` bumped | `completed`, `finish:"stop"` | `step-finish reason:"stop"` | idle TUI |
| Esc Esc during bash | | `completed`, no `finish`, `error.name:"MessageAbortedError"` | tool part → `completed` | child killed |
| `/new` in same TUI | **new session row, same process** | | | same pid |
| sub-agent (`task` tool) | child row `parent_id`=parent, `agent:"general"`, title `… (@general subagent)` | parent's tool part `running` until child finishes | | same pid |
| `/exit` | nothing written | | | process gone; TUI prints `Continue  opencode -s <id>` |
| process killed mid-turn | stays incomplete forever (4 such assistant messages already in this store) | | | |

**Waiting is not persisted.** The permission request lives in memory only. In storage a pending permission is identical to a running tool. The only on-disk trace is a log line, `message=asking id=per_… permission=bash patterns=[…]` with `run=<id>`. There is no matching "replied" line for an ordinary approval; the next `loop session.id=… step=N` line implies it.

**Exact status needs `--port`.** Started with `--port 47613`, the TUI listens on 127.0.0.1. `GET /session/status` returns `{"ses_…":{"type":"busy"}}` (`{}` when idle; `retry` exists in the API). `GET /permission` returns the pending requests (`id, sessionID, permission, patterns, metadata, tool{messageID,callID}`). Without `--port` (default 0) no socket was open.

## 4. Status derivation (proposal)

Inputs: the process table (`Platform::process_table`, `arguments`, `parent_pid`), and per candidate session the last assistant message, its parts, and its child sessions. All queries are indexed and took under 5 ms on the 241 MB DB.

1. **Live processes**: argv[0] basename `opencode` (image `opencode.exe` / `opencode`), excluding `serve`, `web`, `attach`, `acp`, `mcp`, `models`, `session`, `export`, `stats`, `db`, `debug`. Include `opencode`, `opencode [project]`, `opencode -s|--session <id>`, `-c|--continue`, and `opencode run …`.
2. **Process → session** (no authoritative link exists):
   - `-s/--session <id>` in argv → that id. If the user switched sessions inside the TUI, this is stale.
   - Otherwise, project dir = the positional `[project]` or the process cwd. Pick the top-level session (`parent_id IS NULL`) with `directory` = that dir and `time_updated ≥ proc_start − 2 s`, latest `time_updated`.
   - `-c` → the latest session in that dir.
   - Two TUIs in one dir are ambiguous: give each its most recent distinct session, else `unknown`.
   - A process with no session yet (no prompt sent) → no tile.
3. **Per live session**:
   - `error`: last assistant message has `time.completed` and `error.name` ∉ {`MessageAbortedError`}. Show `error.data.statusCode` / message. No reset time.
   - `idle`: last message is an assistant message with `time.completed` and `finish` ∈ {`stop`, `length`, `unknown`, …}, or `error.name = MessageAbortedError` (outcome = interrupted).
   - `busy`: last assistant has no `time.completed`, or the last message is a user message with no reply yet, or `time_compacting` is set, or any child session (`parent_id = id`) is in progress.
   - `waiting` (heuristic): busy **and** a `tool` part with `state.status = "running"` for ≥ 2 s **and** no live child process of the owner pid whose argv is `$SHELL -c <state.input.command>`. For `edit`/`write`/`webfetch` tools, which finish in milliseconds once allowed, "running ≥ 2 s" alone suffices. False positive: a long MCP tool call. If argv has `--port N`, use `GET /permission` instead (exact). That is a localhost call; spec §3 says "no network calls of its own", so Arthur decides.
   - `unknown`: ambiguous mapping.
4. **Not live**: the session is history. Any incomplete message is a dead turn: show `idle` (or "interrupted"), never busy.

Sub-agent sessions (`parent_id` set) are not tiles. They count as busy for their parent while incomplete.

## 5. Index, prose, resume

- **Index**: `SELECT id, project_id, parent_id, directory, title, time_created, time_updated, time_archived FROM session WHERE time_updated > ?`. To catch streaming activity too, use `event` as a cursor: `SELECT DISTINCT aggregate_id FROM event WHERE rowid > ?` (2.4 ms). Project = `project.worktree` (`global` → use `directory`).
- **Prose**: messages in `time_created` order. User prompt = its `text` parts (not `synthetic`). Assistant prose = `text` parts. Tool calls = `tool` parts (`tool`, `state.input`). First user text = the prompt for search.
- **Resume**: `opencode -s <session.id>`, run in `session.directory`. The TUI prints exactly this on exit (`Continue  opencode -s ses_…`).
  - **Tested by hand**: `cd {{CWD}} && opencode -s ses_ee8332ecbffeu076APcF1p0Qhk` reopened the session (title "Creating hello.txt with echo command"). Asked "What exact shell command did you run first in this session?", it answered `echo hello > hello.txt`. The new user and assistant messages landed in `ses_ee8332ecbffeu076APcF1p0Qhk`.
  - It resumes with the session's last agent and model.
  - From another cwd, `-s` still works: the instance rebinds to `session.directory` (`pwd` tool → original dir; that dir's `opencode.json` applied). But the process cwd is then wrong for step 2's cwd matching, so always resume in `session.directory`.
- **Runs**: `opencode run …` sessions land in the same DB. Summary runs (spec §2) must use a private cwd and be filtered out by `directory`.

## 6. Reading the DB safely

- Open `file:<path>?mode=ro` (uri). This takes only short shared WAL read locks; keep no transaction open between polls.
- `mode=ro` on a WAL DB whose `-wal` is absent **creates empty `-wal`/`-shm` files** (verified on a scratch DB, SQLite 3.53.4). opencode keeps its `-wal`, so this is moot here. Use the rule anyway: `-wal` exists → `mode=ro`, else `immutable=1`.
- Never touch `account`, `control_account`, `credential`, `auth.json`.

## 7. Fixtures (`fixtures/opencode/`, scrubbed, from throwaway sessions)

Each is a self-contained `.sql` (real DDL for `project, session, message, part` + rows; paths → `{{CWD}}`/`{{CWD_REL}}`). Load with `sqlite3 :memory: '.read X.sql'`. The header comment states the expected status. Generator: `tools/mk_opencode_fixture.py` (`--upto-rowid` replays `event`).

| file | state | expected |
|---|---|---|
| `waiting-permission.sql` | turn 1, bash tool `running`, assistant not completed | live + no child shell → waiting; live + child shell → busy; not live → idle |
| `interrupted.sql` | after turn 2 aborted (`MessageAbortedError`) | idle, outcome interrupted |
| `subagent-idle.sql` | git project (`project.id` = root commit), parent + child session (`parent_id`, `task` part `metadata.sessionId`) | parent idle, child hidden |
