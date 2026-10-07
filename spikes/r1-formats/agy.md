# agy (Antigravity CLI) session storage (R1)

Inspected: **agy 1.3.1** (`agy --version`; the log also says `Language server version: 1.3.1`), `/usr/local/bin/agy`, Go Mach-O x86_64, 185 MB. The updater had staged a new build that day (`updater/update_status.json`: "Update successful, restart CLI to use"). macOS 26.7.1 Intel, 2026-10-07. Linux not inspected; expect the same layout under `~/.gemini`.

Method: read-only reads (`immutable=1` / `mode=ro`, see §6) plus throwaway TUI sessions under a pty (`--model gemini-3.6-flash-low`, default `accept-edits` mode, so shell commands ask). A monitor polled every 0.5 s while the session waited, ran a command, ran a background command, was interrupted, exited, was resumed twice, was opened twice at once, and was `kill -9`ed mid-prompt. Enum numbers were read from the protobuf descriptors embedded in the binary.

## 1. Files

Root `~/.gemini/antigravity-cli/` (CLI). Siblings: `~/.gemini/antigravity/` is the Antigravity desktop app (same conversation format, `app_data_dir='antigravity'`, no `presence/`); `~/.gemini/antigravity-ide/` is older IDE data; `~/.gemini/tmp/` is legacy gemini-cli (May–June). Only the CLI root is in scope.

| Path | What | Switchyard use |
|---|---|---|
| `conversation_summaries.db` | SQLite, one row per conversation: title, preview, workspace, **run status**, `not_fully_idle`, times. WAL while agy runs; agy removes `-wal`/`-shm` on clean exit. | index + status |
| `conversations/<uuid>.db` | SQLite per conversation, **`steps` table with per-step status** (protobuf blobs for payloads). WAL while open. | status (waiting) |
| `presence/<uuid>.lock` | 0-byte file, **`flock(LOCK_EX)` held by the agy process that has the conversation open**. The file stays after exit (44 lock files for 47 conversations before this research), so its existence means nothing. | **liveness** |
| `brain/<uuid>/.system_generated/logs/transcript.jsonl` | append-only JSONL, one line per step (args JSON-encoded, long fields truncated, `truncated_fields`) | prose |
| `…/logs/transcript_full.jsonl`, `…/logs/chunks/{transcript,transcript_full}/0000000N.jsonl` | untruncated copy; ~100 KB chunk copies | not needed |
| `…/steps/<idx>/output.txt`, `…/tasks/task-N.log`, `…/messages/<uuid>.json` + `read.json` | command output, background-task log, system/task notices (`sender`, `priority`, `timestamp`, `content`) | no |
| `brain/<uuid>/{scratch,.user_uploaded}/` | agent scratch files | no |
| `annotations/<uuid>.pbtxt` | `title:"…"` | no (title is in summaries) |
| `cache/last_conversations.json` | `{ "<abs cwd>": "<uuid>" }`, the last conversation per cwd (what `-c` continues, inferred) | optional |
| `cache/conversation_metadata.json` | older summary cache (`Title, Preview, NumSteps, UpdatedAt, WorkspaceURIs, ProjectID, AppDataDir`) | no |
| `history.jsonl` | prompt history: `display, timestamp, workspace, conversationId?, type?` | no |
| `../config/projects/<id>.json` | project `{id, name, projectResources.resources[].folderUri}`; `default-cli-project` ("CLI Project", no folder), `outside-of-project` | project name |
| `log/cli-YYYYMMDD_HHMMSS.log` (+ `cli.log` symlink to newest) | per-process glog; the process's stdout/stderr. Includes prompt text. | optional hint only |
| `crashes/crash_<pid>_<uuid>.log` | opened at start by each process (pid in the name) | no |
| `settings.json` | `model`, `agentMode`, `permissions`, **`trustedWorkspaces`**, `verbosity` | no |
| `implicit/*.pb`, `knowledge/`, `*_summaries_proto.pb`, `jetski_state.pbtxt`, `installation_id`, `bin/agentapi` | internal | no |
| `~/.gemini/jetski-standalone-oauth-token` | credentials | **never read** |

A running agy also listens on 127.0.0.1 (two random ports: "HTTPS (gRPC)" and "HTTP", logged at start). Not investigated; the files suffice.

## 2. Record shapes

**`conversation_summaries`** (text DDL in fixtures):

| column | observed values |
|---|---|
| `conversation_id` | uuid v4 = file stem everywhere |
| `title`, `preview` | generated title, e.g. "Execute Shell Command Hello" (preview = title for the CLI) |
| `step_count` | lags the steps table (written at turn boundaries) |
| `status` | text enum `CASCADE_RUN_STATUS_{UNSPECIFIED, IDLE, RUNNING, CANCELING, BUSY}` (0–4) |
| `not_fully_idle` | 1 while a turn runs **or a background task still runs after the turn** |
| `killed` | 0 in all rows, including after `kill -9` |
| `last_modified_time`, `last_user_input_time` | `YYYY-MM-DD HH:MM:SS.ffffff+00:00`; `0001-01-01 00:00:00+00:00` = unset (first write of a turn) |
| `last_user_input_step_index` | step idx of the latest user input (−1 for the first) |
| `workspace_uris` | JSON array of `file://` URIs = the cwd the conversation was started in |
| `project_id` | → `~/.gemini/config/projects/<id>.json` |
| `parent_conversation_id`, `nesting_depth`, `agent_name`, `battle_id`, `winning_conversation_id`, `group_id` | sub-agent / battle-mode linkage; empty here |
| `source` | `''` |
| `app_data_dir` | `antigravity-cli` (CLI) or `antigravity` (desktop app) |
| `raw_summary` | protobuf: 1 title, 2 step count, 3 modified ts, 4 trajectory id, 9/17 workspace URI, 17.6 conversation id, 17.18 project id |

**`conversations/<uuid>.db`**:
- `trajectory_meta(trajectory_id, cascade_id = conversation uuid, trajectory_type, source)`: always `4` (CORTEX_TRAJECTORY_TYPE_CASCADE), `17` (CORTEX_TRAJECTORY_SOURCE_CLI) here.
- **`steps(idx, step_type, status, has_subtrajectory, metadata, error_details, permissions, task_details, render_info, step_payload, step_format)`**, indexed on `status` and `step_type`.
- `step_type` = `CORTEX_STEP_TYPE_*`: 14 USER_INPUT, 15 PLANNER_RESPONSE, 132 GENERIC (`run_command` and most tools), 101 SYSTEM_MESSAGE, 17 ERROR_MESSAGE, 21 RUN_COMMAND, 8 VIEW_FILE, 5 CODE_ACTION, 23 CHECKPOINT, 98 CONVERSATION_HISTORY, 90 EPHEMERAL_MESSAGE, 127 INVOKE_SUBAGENT, 138 ASK_QUESTION, …
- `status` = `CORTEX_STEP_STATUS_*`: 0 UNSPECIFIED, 1 PENDING, 2 RUNNING, **3 DONE**, 4 INVALID, 5 CLEARED, 6 CANCELED, **7 ERROR**, 8 GENERATING, **9 WAITING**, 11 QUEUED, 12 INTERRUPTED.
- `metadata` protobuf (raw decode): 1 created {sec,nanos}, 3 source (`CORTEX_STEP_SOURCE_*`: 2 MODEL, 3 USER_IMPLICIT, 4 USER_EXPLICIT, 5 SYSTEM), 6/7/8 timestamps, 9 model usage (2 input tok, 3 output tok, 7 bot id, 11 response id), 20 {trajectory id, idx, conversation id}, 26 repeated status transitions {status, ts}.
- `step_payload` holds the content (includes paths and prompt text).
- `trajectory_metadata_blob.data`: 1 workspace URI, 2 created ts, 6 conversation id, 18 project id.
- In Arthur's 48 DBs: (132,3) 682, (15,3) 923, (21,3) 99, (132,7) 11, (132,4) 2, (132,6) 2, (21,7) 1, (17,3) 2. Every conversation is trajectory (4,17).

**`transcript.jsonl` line**: `step_index`, `source` (`USER_EXPLICIT`, `MODEL`, `SYSTEM`), `type` (`USER_INPUT`, `PLANNER_RESPONSE`, `GENERIC`, `SYSTEM_MESSAGE`, `ERROR_MESSAGE`, `RUN_COMMAND`, `VIEW_FILE`, `CODE_ACTION`, `CHECKPOINT`, …), `status` (`DONE`, `RUNNING`, `ERROR`, `INVALID`), `created_at` (`2026-10-07T19:24:53Z`), and by type:
- `content`: USER_INPUT wraps the prompt as `<USER_REQUEST>\n…\n</USER_REQUEST>` plus `<ADDITIONAL_METADATA>` / `<USER_SETTINGS_CHANGE>` blocks.
- `tool_calls[{name, args}]`, `thinking`, `input_tokens`, `output_tokens`, `cache_read_tokens`.
- `error`, e.g. `"API error (attempt 1): UNAVAILABLE (code 503): …"` on an ERROR_MESSAGE line.

A line is appended once, when the step first settles. It is **never rewritten**: a command that went to the background is written `RUNNING` and stays `RUNNING` (24 stale RUNNING lines in the store). A step waiting for permission is not written until it completes.

## 3. Live behaviour observed (0.5 s polling)

Columns: summaries (`status`, `not_fully_idle`); steps (`idx:type/status`); `presence/<id>.lock`.

| moment | summaries | steps | lock |
|---|---|---|---|
| TUI open, nothing sent | no row | no DB | none for this conv |
| trust prompt for a new dir | | | |
| prompt sent | `RUNNING`, 1, times `0001-01-01…` | `0:14/3`, then `1:15/3` | **held** |
| **permission prompt on screen** | `RUNNING`, 1 | `2:132/9` (**WAITING**) | held |
| approved, command running (≤ 5 s) | `RUNNING`, 1 | `2:132/2` (RUNNING) | held; child `zsh -c <cmd>` |
| turn done | **`IDLE`, 0** | all `/3` | held |
| command still running after `WaitMsBeforeAsync` 5000 ms → backgrounded as `task-6` | **`IDLE`, 1** | `6:132/2` | held |
| background task finishes, agent wakes, replies | `RUNNING`, 1 → `IDLE`, 0 | `6:132/3`, `8:101/3` SYSTEM_MESSAGE, `9:15/3` | held |
| Esc while generating | `IDLE`, 0 | generating step `11:15/8` → `11:15/3` (DONE, not INTERRUPTED/CANCELED) | held |
| `/exit` | unchanged | unchanged; `-wal`/`-shm` removed | **free**; prints `Resume with -c (or command below):` / `agy --conversation=<uuid>` |
| `--conversation=<uuid>` (resume, no prompt yet) | | | held from load |
| second `agy --conversation=<same>` | | | first keeps it; second shows "⚠ Conversation already open … Use /fork to continue here separately" |
| `kill -9` while waiting | **stays `RUNNING`, 1** | **stays `2:132/9`** | **free** (kernel) |
| next agy start (any) | reconciled to `IDLE`, 0, `killed` still 0 | still `2:132/9` | free |

Interrupts are not recorded in storage. Only the process log has them: `conversation_manager.go] Cancelling in-progress response for conversation <uuid>`. The same log has `Surfacing tool confirmation: "RunCommand" at step N` and `Responding to tool confirmation: convID=…, stepIdx=N, approved=true`.

## 4. Status derivation (proposal)

1. **Live** ⇔ `presence/<uuid>.lock` is flock-held. agy itself uses this lock for its "already open" warning. Two ways to test it:
   - **(a) fd scan (preferred)**: list `agy` processes (argv[0] basename `agy`; exclude subcommands `agent(s)`, `changelog`, `help`, `install`, `mcp`, `mic-serve`, `models`, `plugin(s)`, `remote-control`, `update`, and `agentapi`). Read their open fds: macOS `proc_pidinfo(PROC_PIDLISTFDS)` + `proc_pidfdinfo(PROC_PIDFDVNODEPATHINFO)`; Linux `readlink /proc/<pid>/fd/*` or `/proc/locks`. Look for `…/presence/<uuid>.lock`. This also yields the owning pid. It needs a Platform call the spec's `trait Platform` doesn't have yet (`open_files(pid)`).
   - **(b) probe**: open the lock O_RDONLY and try `flock(LOCK_SH|LOCK_NB)`. `EWOULDBLOCK` = live; on success, unlock at once. In the microseconds it holds the lock, an agy opening that conversation would wrongly see "already open". Small but real at 0.5 s polling.
2. **If live**, read `steps` (`SELECT idx, step_type, status FROM steps WHERE status <> 3 ORDER BY idx DESC`, via the status index) plus the summaries row:
   - **waiting**: any step `status = 9`. `waiting_for` = permission. Step type 138 ASK_QUESTION would be a question rather than a permission; not observed.
   - **busy**: `summaries.status ∈ {RUNNING, BUSY, CANCELING}`, or any step status ∈ {1, 2, 8, 11}. Also busy (`shell`) when `status = IDLE` and `not_fully_idle = 1`: a background task is still running (spec rule: background shell counts as busy).
   - **error**: the last step is `step_type 17` (ERROR_MESSAGE) or has `status 7`. The text is the transcript line's `error`; no reset time was ever seen.
   - **idle**: otherwise (`IDLE`, `not_fully_idle = 0`, all steps settled).
3. **Not live**: idle (history). Ignore stale `RUNNING` / `WAITING` left by a crash; agy itself only repairs the summaries row on its next start.
4. Sub-agents: rows with `parent_conversation_id` / `nesting_depth > 0` are not tiles. They count as busy for the parent while live and running (not observed live).

Summaries are written at turn boundaries only; the steps table changes in real time (the waiting step appeared within one 0.5 s poll).

## 5. Index, prose, resume

- **Index**: `SELECT conversation_id, title, preview, workspace_uris, project_id, last_modified_time, last_user_input_time, parent_conversation_id, app_data_dir FROM conversation_summaries WHERE last_modified_time > ?`. Project name from `config/projects/<project_id>.json`, falling back to the workspace dir. Keep `app_data_dir = 'antigravity-cli'`.
- **Prose**: `transcript.jsonl` in `step_index` order:
  - user prompt = `USER_INPUT.content` between `<USER_REQUEST>` tags;
  - assistant = `PLANNER_RESPONSE.content` (`tool_calls` for actions);
  - errors = `ERROR_MESSAGE.error`.
  - Ignore the `status` field there (append-only, may say RUNNING forever).
- **Resume**: `agy --conversation=<uuid>`, run in `workspace_uris[0]` (strip `file://`, percent-decode). The CLI prints exactly this on exit.
  - **Tested by hand**: `cd {{CWD}} && agy --conversation=556bfe30-006e-4e8c-aca8-3c06ee06f97e` showed the old transcript (ending "Interrupted"). Asked "What exact shell command did you run first in this conversation?", it answered `echo hello > hello.txt` as step 14 of the same conversation. `cache/last_conversations.json[{{CWD}}]` = that uuid.
  - It resumes with the **settings default model** (3.8 Flash Medium here), not the conversation's model, unless `--model` is passed.
  - From a different cwd: agy asks to trust *that* dir and adds it to `settings.json` `trustedWorkspaces`. The conversation keeps its recorded workspace (the model passed the original `Cwd` explicitly). So always resume in `workspace_uris[0]`.
  - If the conversation is already live, don't resume a second copy (step 1 tells you).
- **Runs**: `agy -p …` (the delegation wrapper) writes conversations to the same store (most `last_conversations.json` keys are wrapper scratch dirs). Summary runs (spec §2) need a private cwd and must be filtered by `workspace_uris`.

## 6. Reading the DBs safely

- `conversation_summaries.db` and live `conversations/*.db` are WAL while agy runs, and agy deletes `-wal`/`-shm` on clean exit. **Opening with `mode=ro` when `-wal` is absent creates empty `-wal`/`-shm` files in Arthur's store** (seen during this research and reproduced on a scratch DB, SQLite 3.53.4; agy removed them on its next clean exit). Rule: `-wal` present → `file:…?mode=ro`, else `file:…?immutable=1`. No transaction held across polls.
- `kill -9` leaves `-wal`/`-shm` behind; `mode=ro` reads them fine.
- Never read `~/.gemini/jetski-standalone-oauth-token` or `~/.gemini/antigravity/` auth state.

## 7. Fixtures (`fixtures/agy/<state>/`, scrubbed, from throwaway conversation `556bfe30-…`)

Each dir mirrors the store layout:
- `conversation_summaries.sql` (real DDL + one row; `raw_summary` NULL)
- `conversations/<uuid>.sql` (`trajectory_meta` + `steps`; blob columns NULL)
- `brain/<uuid>/.system_generated/logs/transcript.jsonl`
- `expected.json` (lock state + expected status + rule)

Paths → `{{CWD}}`. Intermediate states were rebuilt from the final DB with the step statuses and summary values recorded by the live monitor. Generator: `tools/mk_agy_fixture.py`. Tests create the presence lock themselves (`flock`) when `expected.json` says held.

| dir | state | expected |
|---|---|---|
| `waiting-permission/` | `RUNNING`, nfi 1, `2:132/9`, 2 transcript lines | lock held → waiting |
| `background-task/` | `IDLE`, nfi 1, `6:132/2`, transcript line 6 `RUNNING` | lock held → busy (shell) |
| `idle-final/` | `IDLE`, nfi 0, 20 steps DONE, transcript still has the stale `RUNNING` line | lock free → not live (idle history); held → idle |
