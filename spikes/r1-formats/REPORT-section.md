## R1: opencode and agy session storage (SY-5)

Versions: opencode 1.18.32, agy 1.3.1; macOS 26.7.1 Intel, 2026-10-07. Linux not inspected.
- Details: `spikes/r1-formats/opencode.md` and `agy.md`, each ending in "Known gaps (phase 5 must handle)".
- Fixtures: `fixtures/opencode/` (12) and `fixtures/agy/` (4), each with expected results.
- `tools/check_status.py` is a reference implementation of the status rules: **42/42 cases pass**.

Revised twice after fresh-context reviews. Round 1 found the first opencode waiting heuristic unusable; round 2 found the user-shell and parallel-tool cases and misread runtime evidence.

### Result

**opencode**: one SQLite DB, `~/.local/share/opencode/opencode.db`. No live file, but status is readable from storage.
- **Bash permission wait (exact for model-issued bash):** a `running` bash part with no `state.metadata` is waiting. opencode writes `metadata.output` the moment the command starts executing.
- **User shell is the exception.** A user-typed `!cmd` has this shape:
  - a synthetic marker parent message;
  - no `step-start`, zero tokens;
  - `metadata` appears only with the first output chunk.

  That shape is **busy, never waiting**. Of 12 real running→metadata gaps over 1 s, 11 were permission waits and 1 was a user shell.
- **Parallel tools:** several parts can run at once (99 real messages overlap). Waiting is "any running part qualifies" (question > permission > busy), not "the last part".
- **Question (exact):** a `running` `question` part, or `plan_exit`. `plan_exit` is unobserved.
- **Other tools (read, write, grep, MCP…):** storage can't tell a permission wait from execution. Only the shared log can: `message=asking id=per_…`, 3–6 ms after `time.start`.
- **Crashes:** a crashed turn stays incomplete forever, even after `opencode -s`. Stale guard: the turn is dead if `message.time.created < proc_start − 2 s`.

**agy** (`~/.gemini/antigravity-cli/`):
- **Live:** the first process to open a conversation holds a flock on `presence/<uuid>.lock`. A second instance never takes it, so `live()` also matches argv `--conversation=<uuid>`.
- **Waiting:** a step with `status = 9`.
- **Busy / background shell:** `conversation_summaries.db` `status` and `not_fully_idle`.
- **After `kill -9`:** RUNNING/WAITING are left behind; reopening turns the waiting step CANCELED within 10 s.
- **Stale guard:** same 2 s rule on step creation time (`steps.metadata` field 1).

**Resume**, tested by hand in the session's cwd under a pty and after a `kill -9`:
- opencode: `opencode -s <ses_id>` in `session.directory`.
- agy: `agy --conversation=<uuid>` in `workspace_uris[0]`.

Compare all paths after `realpath`.

### SessionProvider methods per tool

| method | Claude Code (reference) | opencode | agy |
|---|---|---|---|
| `live()` | `~/.claude/sessions/<pid>.json` | **Meaningful, synthesized**: process table (argv, cwd, start time) + last message and all its running parts. Bash and question waiting exact; user shell = busy; other tools need the optional log tail. Process→session mapping by cwd (realpath) + recency; stale guard. Exact for all tools only with `--port` (localhost HTTP). | **Meaningful**: lock holder or a process with `--conversation=<uuid>`. waiting = step status 9; busy = summary RUNNING or an active step; shell = IDLE with `not_fully_idle=1`; stale guard. |
| `index(since)` | transcripts + desktop records | **Meaningful**: diff `event_sequence(aggregate_id, seq)`. Deletion = `session` row absent (no FK, no delete event; tested with `opencode session delete`). Not `event.rowid`, not `evt_` ids. | **Meaningful**: `last_modified_time >= cursor` as text, deduped. `0001-01-01` sentinel rows only on a full read. |
| `prose(id)` | transcript JSONL | **Meaningful**: `message` + `part` rows (skip `synthetic` text). | **Meaningful**: `transcript.jsonl` (ignore its stale `status`). |
| `owner(of)` | routing to a desktop instance | Not meaningful for routing; the pid folds into `live()`. | Same; the lock holder's pid folds into `live()`. |
| `resume_cmd(s)` | `claude --resume <id>` | `opencode -s <id>` in `session.directory` (resumed model unproven). | `agy --conversation=<uuid>` in `workspace_uris[0]` (settings default model unless `--model`). |
| statuses | waiting, busy, idle, error, unknown, dormant, archived | waiting, busy, idle (completed, ended, interrupted, rejected, stopped), error (`APIError`/`UnknownError` with statusCode and message; no reset time), archived, unknown (ambiguous mapping). | waiting, busy (incl. shell), idle. **error: no evidence.** No dormant/archived. |

**Trait verdict:** the trait stays as written.
- `owner()` folds into `live()` for both TUI providers.
- `live()` needs the engine's process snapshot with start times.
- agy also needs an open-files lookup or a flock probe.
- opencode can optionally use the log tail.

### Decision for Arthur: opencode "waiting" for non-bash tools

Execution times, with permission waits removed (log covers every tool part since 2026-06-16: 24 permission asks, 3 question asks):

| tool | p90 | max |
|---|---|---|
| read | 0.1 s | 21.3 s (upper bound) |
| grep | 0.2 s | 2.0 s |
| glob | 0.5 s | 16.5 s |
| write | 0.2 s | 4.3 s |
| webfetch | 9.0 s | 9.7 s |
| MCP `gemini_ask` | — | 68 s |
| task | — | 1739 s |
| bash | — | 485 s |

A "running ≥ 2 s → waiting" heuristic would have produced about 30 false waits among roughly 1,000 un-asked non-bash calls.

- **(a) Recommended: storage + log.** Bash and question are exact from storage; task is assumed exact (never seen asking). Other tools show waiting only when the log has an `asking` line.
  - Residual error: after approval a non-bash tool still shows waiting until it finishes (≤ 2 s grep, ≤ 4.3 s write, ≤ 21 s read).
  - With the log unreadable, non-bash prompts show busy (13 of 27 asks were non-bash).
- **(b) `--port N`:** exact for all tools, but only if opencode is always started with that flag, and it's a localhost HTTP call (conflicts with §3 "no network calls of its own").
- **(c) busy only:** never show waiting for opencode.

### Spec gaps (not filed)

1. `trait Platform` needs `open_files(pid)` (or a flock probe) and process start times.
2. **Reading another tool's SQLite:**
   - opencode always keeps its `-wal`, so `mode=ro` in place is safe.
   - agy deletes `-wal` on exit, so read a **private copy** (agy.md §6):
     1. Use a fresh temp dir.
     2. Stat `X.db` and `X.db-wal`.
     3. Copy `X.db` then `X.db-wal`, never `-shm`.
     4. Stat again; retry up to 3 times on any change or on `SQLITE_CORRUPT`/`NOTADB`, else keep the previous state.

     The torn-copy case is reasoned, not reproduced.
3. Summary runs (`opencode run`, `agy -p`) land in the same stores: filter by the private cwd (realpath).
4. Process matching must exclude non-session subcommands (opencode `serve`, `web`, `attach`, `acp`, `mcp`, `models`…; agy `models`, `mcp`, `remote-control`, `mic-serve`, `agentapi`, `update`…) and the delegation wrapper's `opencode-mcp-server` processes.
5. opencode writes `<repo>/.git/opencode` (the project id) into user repos.

### Throwaway data left in Arthur's stores

**opencode** (`opencode session delete <id>`):
- `ses_ee8332ecbffeu076APcF1p0Qhk`
- `ses_ee8304b82ffe39Sb6vC6Dx6VYD`
- `ses_ee817ff91ffeDr81j8xSEQWcs4`
- `ses_ee82371d3ffec3lvOngDfAeHEq` (+ child `ses_ee82335e5ffeRnKNOXpYdS0yPZ`)
- `ses_ee7fff2b7ffec3KUxgT7CMk3D0`
- `ses_ee7db46d0ffegweXRGIoJo7jTc`
- `ses_ee7d7af86ffe2iusIr0V2fxU6s`

Also left, with no CLI to remove them: two project rows and prompt-history entries.

**agy** (no delete command):
- conversations `556bfe30-006e-4e8c-aca8-3c06ee06f97e` and `cef676d6-88d7-4adc-a5c0-3535ebfcadc8`, each with:
  - `conversations/<id>.db*`
  - `brain/<id>/`
  - `presence/<id>.lock`
  - `annotations/<id>.pbtxt`
  - a summaries row
- entries in `cache/last_conversations.json` and `history.jsonl`
- **3 `trustedWorkspaces` entries in `settings.json`** (temp dirs)
