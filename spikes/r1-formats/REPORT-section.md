## R1: opencode and agy session storage (SY-5)

Versions: opencode 1.18.32, agy 1.3.1; macOS 26.7.1 Intel, 2026-10-07. Linux not inspected. Details: `spikes/r1-formats/opencode.md`, `agy.md`. Fixtures: `fixtures/opencode/` (9) and `fixtures/agy/` (4), each with expected results. `tools/check_status.py` is a reference implementation of the status rules: **32/32 fixture cases pass**. Revised once after a fresh-context review (it found the first opencode waiting heuristic unusable and gaps in the status rules; all addressed below).

### Result

**opencode**: one SQLite DB, `~/.local/share/opencode/opencode.db`, no live file, but status is readable from storage:
- **Bash permission wait, exact:** a bash tool part `running` with no `state.metadata` is waiting; opencode writes `metadata.output` the moment the command starts executing.
- **Question, exact:** a `question` tool part `running` = waiting for the user's answer.
- **Other tools** (read, write, grep, MCP…): storage can't tell a permission wait from execution. Only the shared log can (`message=asking id=per_…` when a prompt shows; nothing when answered).
- **Crashes:** a crashed turn stays incomplete forever, even after `opencode -s` reopens it (the TUI draws a spinner). Stale guard: if the owning process started after the last message was created, that turn is dead.

**agy** (`~/.gemini/antigravity-cli/`):
- **Live:** the first process to open a conversation holds a flock on `presence/<uuid>.lock`. A second instance on the same conversation takes neither the lock nor an fd, and keeps running alone after the first exits, so `live()` must also match agy processes with `--conversation=<uuid>` in argv.
- **Waiting:** a step with `status = 9` in `conversations/<uuid>.db`.
- **Busy / background shell:** `conversation_summaries.db` `status` and `not_fully_idle`.
- **After `kill -9`:** RUNNING/WAITING stay in storage; reopening the conversation turns the waiting step CANCELED within 10 s. Step creation time (`steps.metadata` field 1) supports the same stale guard as opencode.

**Resume**, tested by hand in the session's cwd under a pty, each landing in the right conversation and recalling an earlier command; both also resumed after a `kill -9`:
- opencode: `opencode -s <ses_id>` in `session.directory`.
- agy: `agy --conversation=<uuid>` in `workspace_uris[0]`.

### SessionProvider methods per tool

| method | Claude Code (reference) | opencode | agy |
|---|---|---|---|
| `live()` | `~/.claude/sessions/<pid>.json` | **Meaningful, synthesized**: process table (argv, cwd, start time) + last message and parts. Bash and question waiting exact; other tools need the optional log tail; process→session mapping heuristic (cwd + recency); stale guard. Exact for all tools only with `--port` (localhost HTTP). | **Meaningful**: lock holder or a process with `--conversation=<uuid>`. waiting = step status 9; busy = summary RUNNING or an active step; shell = IDLE with `not_fully_idle=1`; stale guard from step creation time. |
| `index(since)` | transcripts + desktop records | **Meaningful**: diff a snapshot of `event_sequence(aggregate_id, seq)` (0.29 ms). Not `event.rowid` (VACUUM can renumber) and not `evt_` ids (2 inversions found). | **Meaningful**: `last_modified_time >= cursor` as text, deduped (correct because the offset is always `+00:00` and trailing zeros are dropped). Rows at the `0001-01-01` sentinel only on a full read. |
| `prose(id)` | transcript JSONL | **Meaningful**: `message` + `part` rows. | **Meaningful**: `transcript.jsonl` (ignore its stale `status`). |
| `owner(of)` | routing to a desktop instance | Not meaningful for routing; pid folds into `live()`. | Same; lock holder's pid folds into `live()`. |
| `resume_cmd(s)` | `claude --resume <id>` | `opencode -s <id>` in `session.directory` (resumed model unproven). | `agy --conversation=<uuid>` in `workspace_uris[0]` (settings default model unless `--model`). |
| statuses | waiting, busy, idle, error, unknown, dormant, archived | waiting (bash/question exact; others via log), busy, idle (completed, interrupted, rejected, stopped), error (`APIError`/`UnknownError` with statusCode and message; no reset time), archived (`time_archived`), unknown (ambiguous mapping). Rules cover every message shape in the real DB. | waiting, busy (incl. shell), idle. **error unverified**: the only error steps are mid-turn retry notices; a failed tool call isn't a session error. No dormant/archived. |

**Trait verdict:** stays as written. `owner()` folds into `live()` for both TUI providers. `live()` needs the engine's process snapshot including start times; agy also needs an open-files lookup or a flock probe; opencode can optionally tail its log.

### Decision for Arthur: opencode "waiting" for non-bash tools

Real tool runtimes are long (task up to 29 min, grep 16 min, read 17 min, MCP 56–68 s, webfetch 9.7 s), so any time-based heuristic is out.
- **(a) Recommended: storage + log.** Bash, task and question exact from storage; other tools show waiting only when the log has an `asking` line (tools allowed by config never produce one). Residual error: after approving a slow non-bash tool it shows waiting until the tool finishes (≤ 10 s in the data).
- **(b) `--port N`:** exact for all tools, but only if opencode is always started with that flag, and it's a localhost HTTP call (vs §3 "no network calls of its own").
- **(c) busy only:** never show waiting for opencode.

### Spec gaps (not filed)

1. `trait Platform` needs `open_files(pid)` (or a flock probe) and process start times.
2. Reading another tool's SQLite: opencode keeps its `-wal`, so `mode=ro` is safe. agy deletes `-wal` on exit; `mode=ro` without it creates sidecar files (SQLite 3.53.4) or fails (3.51.0), and checking first races. Recommendation: read agy through a temp copy (summaries 77 KB, a conversation DB up to 1.7 MB), retry once on a corrupt read.
3. Summary runs (`opencode run`, `agy -p`) land in the same stores: filter by the private cwd.
4. Process matching must exclude non-session subcommands (opencode `serve`, `web`, `attach`, `acp`, `mcp`, `models`…; agy `models`, `mcp`, `remote-control`, `mic-serve`, `agentapi`, `update`…) and the delegation wrapper's `opencode-mcp-server` processes.
5. opencode writes `<repo>/.git/opencode` (the project id) into user repos; a repo with no commits gets project `global` and no file.

### Throwaway data left in Arthur's stores

- opencode sessions (`opencode session delete <id>`): `ses_ee8332ecbffeu076APcF1p0Qhk`, `ses_ee8304b82ffe39Sb6vC6Dx6VYD`, `ses_ee817ff91ffeDr81j8xSEQWcs4`, `ses_ee82371d3ffec3lvOngDfAeHEq` (+ child `ses_ee82335e5ffeRnKNOXpYdS0yPZ`), `ses_ee7fff2b7ffec3KUxgT7CMk3D0`, `ses_ee7f9e2b9ffeTEPYOrXLbqcLcA`. Also two project rows and prompt-history entries (no CLI to remove). The `.git/opencode` file it created in this repo was deleted.
- agy (no delete command): conversations `556bfe30-006e-4e8c-aca8-3c06ee06f97e` and `cef676d6-88d7-4adc-a5c0-3535ebfcadc8` (each: `conversations/<id>.db*`, `brain/<id>/`, `presence/<id>.lock`, `annotations/<id>.pbtxt`, a summaries row), entries in `cache/last_conversations.json` and `history.jsonl`, and **3 `trustedWorkspaces` entries in `settings.json`** (temp dirs).
