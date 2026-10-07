# agy (Antigravity CLI) session storage (R1)

Inspected: **agy 1.3.1** (`agy --version`; the log also says `Language server version: 1.3.1`), `/usr/local/bin/agy`, Go Mach-O x86_64, 185 MB. The updater had staged a new build that day (`updater/update_status.json`: "Update successful, restart CLI to use"). macOS 26.7.1 Intel, 2026-10-07. Linux not inspected; expect the same layout under `~/.gemini`.

Method: queries against **copies** of the DBs (counts below: copy taken 2026-10-07 20:30 UTC, 49 conversation DBs and 51 summary rows, including this research's 2 throwaways; earlier scans in this research saw 47 → 48 → 49), plus throwaway TUI sessions under a pty (`--model gemini-3.6-flash-low`, default `accept-edits` mode, so shell commands ask). A monitor polled every 0.5 s while a session waited, ran a command, ran a background command, was interrupted, exited, was resumed, was opened twice at once, and was `kill -9`ed mid-prompt and later reopened. Enum numbers were read from the protobuf descriptors embedded in the binary.

## 1. Files

Root `~/.gemini/antigravity-cli/` (CLI). Siblings: `~/.gemini/antigravity/` is the Antigravity desktop app (same conversation format, `app_data_dir='antigravity'`, no `presence/`); `~/.gemini/antigravity-ide/` is older IDE data; `~/.gemini/tmp/` is legacy gemini-cli (May–June). Only the CLI root is in scope.

| Path | What | Switchyard use |
|---|---|---|
| `conversation_summaries.db` | SQLite, one row per conversation: title, preview, workspace, **run status**, `not_fully_idle`, times. WAL while agy runs; agy removes `-wal`/`-shm` on clean exit. | index + status |
| `conversations/<uuid>.db` | SQLite per conversation, **`steps` table with per-step status** (protobuf blobs for payloads). WAL while open. | status (waiting), stale guard |
| `presence/<uuid>.lock` | 0-byte file, **`flock(LOCK_EX)` held by the agy process that opened the conversation first**. The file stays after exit (44 lock files for 47 conversations before this research), so its existence means nothing. A second agy opened on the same conversation neither holds the lock nor keeps the file open (§3). | **liveness** |
| `brain/<uuid>/.system_generated/logs/transcript.jsonl` | append-only JSONL, one line per step (args JSON-encoded, long fields truncated, `truncated_fields`) | prose |
| `…/logs/transcript_full.jsonl`, `…/logs/chunks/{transcript,transcript_full}/0000000N.jsonl` | untruncated copy; ~100 KB chunk copies | not needed |
| `…/steps/<idx>/output.txt`, `…/tasks/task-N.log`, `…/messages/<uuid>.json` + `read.json` | command output, background-task log, system/task notices (`sender`, `priority`, `timestamp`, `content`) | no |
| `brain/<uuid>/{scratch,.user_uploaded}/` | agent scratch files | no |
| `annotations/<uuid>.pbtxt` | `title:"…"` | no (title is in summaries) |
| `cache/last_conversations.json` | `{ "<abs cwd>": "<uuid>" }`, the last conversation per cwd (what `-c` continues, inferred) | optional |
| `cache/conversation_metadata.json` | older summary cache (`Title, Preview, NumSteps, UpdatedAt, WorkspaceURIs, ProjectID, AppDataDir`) | no |
| `history.jsonl` | prompt history: `display, timestamp, workspace, conversationId?, type?` | no |
| `../config/projects/<id>.json` | project `{id, name, projectResources.resources[].folderUri}`; `default-cli-project` ("CLI Project", no folder), `outside-of-project` | project name |
| `log/cli-YYYYMMDD_HHMMSS.log` (+ `cli.log` symlink to newest) | per-process glog (file name = local start time); the process's stdout/stderr. Includes prompt text. | optional hint only |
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
| `step_count` | lags the steps table |
| `status` | text enum `CASCADE_RUN_STATUS_{UNSPECIFIED, IDLE, RUNNING, CANCELING, BUSY}` (0–4); `''` in 2 rows, both desktop-app rows (`app_data_dir='antigravity'`, checked); the CLI filter (§5) drops them, so the rules never see `''` (the reference code still treats it as IDLE) |
| `not_fully_idle` | 1 while a turn runs **or a background task still runs after the turn** |
| `killed` | 0 in all rows, including after `kill -9` |
| `last_modified_time`, `last_user_input_time` | text, always UTC `+00:00`, Go layout `2006-01-02 15:04:05.999999-07:00`: **trailing zeros of the fraction are dropped** (lengths 25, 31, 32 seen, e.g. `…:21:54.91875+00:00`). `0001-01-01 00:00:00+00:00` = unset (5 rows have it as `last_modified_time`) |
| `last_user_input_step_index` | step idx of the latest user input (−1 for the first) |
| `workspace_uris` | JSON array of `file://` URIs = the cwd the conversation was started in |
| `project_id` | → `~/.gemini/config/projects/<id>.json` |
| `parent_conversation_id`, `nesting_depth`, `agent_name`, `battle_id`, `winning_conversation_id`, `group_id` | sub-agent / battle-mode linkage; empty here |
| `source` | `''` |
| `app_data_dir` | `antigravity-cli` (CLI) or `antigravity` (desktop app) |
| `raw_summary` | protobuf: 1 title, 2 step count, 3 modified ts, 4 trajectory id, 9/17 workspace URI, 17.6 conversation id, 17.18 project id |

There is **no error field** in the summary.

**`conversations/<uuid>.db`**:
- `trajectory_meta(trajectory_id, cascade_id = conversation uuid, trajectory_type, source)`: always `4` (CORTEX_TRAJECTORY_TYPE_CASCADE), `17` (CORTEX_TRAJECTORY_SOURCE_CLI) here.
- **`steps(idx, step_type, status, has_subtrajectory, metadata, error_details, permissions, task_details, render_info, step_payload, step_format)`**, indexed on `status` and `step_type`.
- `step_type` = `CORTEX_STEP_TYPE_*`: 14 USER_INPUT, 15 PLANNER_RESPONSE, 132 GENERIC (`run_command` and most tools), 101 SYSTEM_MESSAGE, 17 ERROR_MESSAGE, 21 RUN_COMMAND, 8 VIEW_FILE, 5 CODE_ACTION, 23 CHECKPOINT, 98 CONVERSATION_HISTORY, 90 EPHEMERAL_MESSAGE, 127 INVOKE_SUBAGENT, 138 ASK_QUESTION, …
- `status` = `CORTEX_STEP_STATUS_*`: 0 UNSPECIFIED, 1 PENDING, 2 RUNNING, **3 DONE**, 4 INVALID, 5 CLEARED, **6 CANCELED**, **7 ERROR**, 8 GENERATING, **9 WAITING**, 11 QUEUED, 12 INTERRUPTED.
- `metadata` protobuf (raw decode): **1 created {1 seconds, 2 nanos}** (used by the stale guard, §4), 3 source (`CORTEX_STEP_SOURCE_*`: 2 MODEL, 3 USER_IMPLICIT, 4 USER_EXPLICIT, 5 SYSTEM), 6/7/8 timestamps, 9 model usage (with the bot id, a server `sessionID` and a response id), 11 token count, 12 an execution uuid, 20 {trajectory id, idx, conversation id}, 26 repeated status transitions, 32 a timestamp. The fixtures keep fields 1, 3, 6, 7, 8, 11, 20, 26, 32 (raw wire bytes, nothing re-encoded) and drop 9 and 12; `tools/check_status.py` decodes field 1 from them.
- `step_payload` holds the content (includes paths and prompt text).
- Counts over all 49 DBs (`(type, status)`): (15,3) 928, (132,3) 683, (21,3) 99, (8,3) 77, (14,3) 55, (23,3) 27, (5,3) 25, (101,3) 24, (90,3) 19, (98,3) 16, (132,7) 11, (7,3) 9, (9,3) 4, (132,6) 3, (132,4) 2, **(17,3) 2**, (21,7) 1, (139,3) 1. Last step per DB: (15,3) 38, (23,3) 5, (132,7) 1, no steps 5. **No conversation ends in ERROR_MESSAGE**; the 2 ERROR_MESSAGE steps are mid-turn retry notices (`"API error (attempt 1): UNAVAILABLE (code 503)…"`) followed by a normal reply. The one ending in `132/7` is a failed tool call; its summary is IDLE.

**`transcript.jsonl` line**: `step_index`, `source` (`USER_EXPLICIT`, `MODEL`, `SYSTEM`), `type` (`USER_INPUT`, `PLANNER_RESPONSE`, `GENERIC`, `SYSTEM_MESSAGE`, `ERROR_MESSAGE`, `RUN_COMMAND`, `VIEW_FILE`, `CODE_ACTION`, `CHECKPOINT`, …), `status` (`DONE`, `RUNNING`, `ERROR`, `INVALID`), `created_at` (`2026-10-07T19:24:53Z`), and by type:
- `content`: USER_INPUT wraps the prompt as `<USER_REQUEST>\n…\n</USER_REQUEST>` plus `<ADDITIONAL_METADATA>` / `<USER_SETTINGS_CHANGE>` blocks.
- `tool_calls[{name, args}]` (`run_command` args include `CommandLine`, `Cwd`, `WaitMsBeforeAsync`), `thinking`, `input_tokens`, `output_tokens`, `cache_read_tokens`.
- `error` on an ERROR_MESSAGE line.

A line is appended once, when the step first settles. It is **never rewritten**: a command that went to the background is written `RUNNING` and stays `RUNNING` (24 stale RUNNING lines in the store). A step waiting for permission is not written until it settles.

## 3. Live behaviour observed (0.5 s polling and DB copies)

Columns: summaries (`status`, `not_fully_idle`); steps (`idx:type/status`); `presence/<id>.lock`.

| moment | summaries | steps | lock |
|---|---|---|---|
| TUI open, nothing sent | no row | no DB | none for this conv |
| prompt sent | `RUNNING`, 1, times `0001-01-01…` | `0:14/3`, then `1:15/3` | **held** |
| **permission prompt on screen** | `RUNNING`, 1 (also rewritten mid-turn when the waiting step appears) | `2:132/9` (**WAITING**) | held |
| approved, command running | `RUNNING`, 1 | `2:132/2` (RUNNING) | held; child `zsh -c <cmd>` |
| turn done | **`IDLE`, 0** | all `/3` | held |
| approved `sleep 30 && echo done` (`WaitMsBeforeAsync: 35000` in the call) moved to a background task **about 11 s after approval**, as `task-6`; cause of the 11 s not known | **`IDLE`, 1** | `6:132/2` | held |
| background task finishes, agent wakes (summary rewritten mid-turn), replies | `RUNNING`, 1 → `IDLE`, 0 | `6:132/3`, `8:101/3` SYSTEM_MESSAGE, `9:15/3` | held |
| Esc while generating | `IDLE`, 0 | generating step `11:15/8` → `11:15/3` (DONE, not INTERRUPTED/CANCELED) | held |
| `/exit` | unchanged | unchanged; `-wal`/`-shm` removed | **free**; prints `Resume with -c (or command below):` / `agy --conversation=<uuid>` |
| `--conversation=<uuid>` (resume, no prompt yet) | | | held from load |
| **second `agy --conversation=<same>`** while the first is open | | | first keeps it; **the second has no fd on the lock file** (`lsof`); it shows "⚠ Conversation already open … Use /fork to continue here separately" but still accepts prompts |
| first instance exits, second still open | | | **free** (`flock` probe and `lsof`: nobody); the second instance then ran a full turn (steps 3–5) **without ever taking the lock** |
| `kill -9` while waiting | **stays `RUNNING`, 1** | **stays `2:132/9`** | **free** (kernel) |
| next agy start (any conversation) | reconciled to `IDLE`, 0, `killed` still 0 | still `2:132/9` | free |
| **that conversation reopened** with `--conversation` | `IDLE`, 0 | **`2:132/9` → `2:132/6` (CANCELED) within 10 s of start**; the TUI shows the old command as "Interrupted" | held |

Interrupts are not recorded in storage. Only the process log has them: `conversation_manager.go] Cancelling in-progress response for conversation <uuid>`. The same log has `Surfacing tool confirmation: "RunCommand" at step N` and `Responding to tool confirmation: convID=…, stepIdx=N, approved=true`.

`agy --model <unknown>` fails at start (prints the model list) and creates no conversation, so a session-level error could not be provoked.

## 4. Status derivation (proposal)

Reference implementation: `tools/check_status.py` (`agy_status`), run against every fixture.

1. **Live** ⇔ the conversation is open in an agy process:
   - **Primary: `presence/<uuid>.lock` is flock-held.** agy itself uses this lock for its "already open" warning. Two ways to test it:
     - **(a) fd scan (preferred)**: list `agy` processes (argv[0] basename `agy`; exclude subcommands `agent(s)`, `changelog`, `help`, `install`, `mcp`, `mic-serve`, `models`, `plugin(s)`, `remote-control`, `update`, and `agentapi`). Read their open fds: macOS `proc_pidinfo(PROC_PIDLISTFDS)` + `proc_pidfdinfo(PROC_PIDFDVNODEPATHINFO)`; Linux `readlink /proc/<pid>/fd/*` or `/proc/locks`. Look for `…/presence/<uuid>.lock`. This also yields the owning pid and its start time. It needs a Platform call the spec's `trait Platform` doesn't have yet (`open_files(pid)`). macOS `lsof` does not show the flock in its FD column (`160u`), so "has the file open" is the test.
     - **(b) probe**: open the lock O_RDONLY and try `flock(LOCK_SH|LOCK_NB)`. `EWOULDBLOCK` = live; on success, unlock at once. In the microseconds it holds the lock, an agy opening that conversation would wrongly see "already open". Small but real at 0.5 s polling (§8).
   - **Secondary: an agy process whose argv has `--conversation=<uuid>`** (or `--conversation <uuid>`). Needed because a second instance on the same conversation never holds the lock, and after the first one exits it is the only live instance (§3). Instances that reached the conversation via `-c` or an in-TUI switch are invisible to this test.
2. **Stale guard**: a step in status 1, 2, 8, 9 or 11 whose `metadata` field 1 (created) is more than 2 s older than the owning process's start time (`created < proc_start − 2 s`, the spec's `same_start_tolerance_s = 2`) was left by a dead process. Ignore it, and ignore the summary's RUNNING/`not_fully_idle` in that case. agy repairs such a step to CANCELED when the conversation is loaded, so this only covers the first seconds after a reopen, and the case where the owner is unknown (secondary test) and the summary is stale.
3. **If live**, read `steps` (`SELECT idx, step_type, status, metadata FROM steps WHERE status NOT IN (3,4,5,6,7) ORDER BY idx`, via the status index) plus the summaries row:
   - **waiting**: any (non-stale) step `status = 9`. `waiting_for` = question if `step_type = 138` (ASK_QUESTION; not observed), else permission.
   - **busy (shell)**: `status = IDLE` and `not_fully_idle = 1`: the turn ended, a background task still runs (spec rule: background shell counts as busy).
   - **busy**: `status ∈ {RUNNING, BUSY, CANCELING}`, or any non-stale step status ∈ {1, 2, 8, 11}.
   - **error**: **no evidence-based rule.** ERROR_MESSAGE steps were only seen as mid-turn retry notices, a tool step in status 7 is a failed tool call (the turn goes on), and the summary has no error field. The reference code keeps "last step is ERROR_MESSAGE and nothing is running → error" for completeness, unverified. Expect agy tiles to show idle after a failed turn until this is observed.
   - **idle**: otherwise.
4. **Not live**: idle (history). Ignore stale `RUNNING` / `WAITING` left by a crash.
5. Sub-agents: rows with `parent_conversation_id` / `nesting_depth > 0` are not tiles. They count as busy for the parent while live and running (not observed live).

The steps table changes in real time (the waiting step appeared within one 0.5 s poll). The summaries row is rewritten at turn start/end and also mid-turn (when the waiting step appears and when a background task wakes the agent), but `step_count` and `status` lag the steps table.

## 5. Index, prose, resume

- **Index**: `SELECT conversation_id, title, preview, workspace_uris, project_id, last_modified_time, last_user_input_time, parent_conversation_id, app_data_dir, status, not_fully_idle FROM conversation_summaries WHERE last_modified_time >= ?` and dedupe by `(conversation_id, last_modified_time)`. Keep `app_data_dir = 'antigravity-cli'`. Project name from `config/projects/<project_id>.json`, falling back to the workspace dir.
  - **Cursor format**: the cursor is the largest `last_modified_time` text seen, compared as text. Text order equals time order here because the offset is always `+00:00` and Go drops trailing fraction zeros (`+` 0x2B < `.` 0x2E < digits, so `…:05+00:00` < `…:05.5+00:00` < `…:05.51+00:00`). Do not reformat it. Rows still at the `0001-01-01` sentinel never pass the cursor: pick them up on the full read at start (51 rows, cheap).
- **Prose**: `transcript.jsonl` in `step_index` order:
  - user prompt = `USER_INPUT.content` between `<USER_REQUEST>` tags;
  - assistant = `PLANNER_RESPONSE.content` (`tool_calls` for actions);
  - errors = `ERROR_MESSAGE.error`.
  - Ignore the `status` field there (append-only, may say RUNNING forever).
- **Paths**: compare `workspace_uris[0]` (strip `file://`, percent-decode) with process cwds, `last_conversations.json` keys or a private summary-run dir only after `realpath` on both sides (macOS `/tmp` → `/private/tmp`, `/var` → `/private/var`, symlinks). Whether agy resolves symlinks before storing the URI was not tested.
- **Resume**: `agy --conversation=<uuid>`, run in `workspace_uris[0]` (strip `file://`, percent-decode). The CLI prints exactly this on exit.
  - **Tested by hand**: `cd {{CWD}} && agy --conversation=556bfe30-006e-4e8c-aca8-3c06ee06f97e` showed the old transcript (ending "Interrupted"). Asked "What exact shell command did you run first in this conversation?", it answered `echo hello > hello.txt` as step 14 of the same conversation. `cache/last_conversations.json[{{CWD}}]` = that uuid.
  - **Tested after a crash**: `cef676d6-…` (killed while waiting) reopened with `agy --conversation=cef676d6-… ` in its cwd: the stale WAITING step became CANCELED, the TUI showed it as "Interrupted", and a new prompt ran normally.
  - Model: it resumes with the **settings default model** (3.8 Flash Medium here) unless `--model` is passed; seen in the TUI header on resume.
  - From a different cwd: agy asks to trust *that* dir and adds it to `settings.json` `trustedWorkspaces`. `workspace_uris` still holds the original dir afterwards (checked in the summaries copy), and the model passed the original dir as `Cwd` to its tools; whether every tool uses the recorded workspace is not proven. So always resume in `workspace_uris[0]`.
  - If the conversation is already live, don't resume a second copy: it would run without the lock (§3).
- **Runs**: `agy -p …` (the delegation wrapper) writes conversations to the same store (most `last_conversations.json` keys are wrapper scratch dirs). Summary runs (spec §2) need a private cwd and must be filtered by `workspace_uris`.

## 6. Reading the DBs safely

- `conversation_summaries.db` and live `conversations/*.db` are WAL while agy runs, and agy deletes `-wal`/`-shm` on clean exit. **Opening with `mode=ro` when `-wal` is absent creates empty `-wal`/`-shm` files in Arthur's store** with Python's SQLite 3.53.4 (seen during this research; agy removed them on its next clean exit); the sqlite3 CLI 3.51.0 instead fails with error 14. `immutable=1` creates nothing but ignores any WAL.
- The `-wal` check races with agy: it can start (create `-wal` and write) between the check and the read, or exit (delete `-wal`) between the check and a `mode=ro` open.
- **Recommended for agy: read a private copy.** The files are small (summaries 77 KB; a conversation DB 0.4–1.7 MB, and only live conversations need their steps). Recipe:
  1. **Fresh directory per read**: create a new empty temp dir (or delete `X.db`, `X.db-wal`, `X.db-shm` there first). A `-wal` or `-shm` left from an earlier copy next to a new `X.db` would be applied to it (or mismatch and be ignored), giving a wrong state.
  2. `stat` `X.db` and `X.db-wal` (size, mtime ns; "absent" counts as a value), copy `X.db`, then `X.db-wal` if present; never copy `-shm` (SQLite rebuilds it from the WAL).
  3. `stat` both again. If anything changed, agy wrote or checkpointed during the copy and the pair may be torn (e.g. a checkpoint between the two copies: the `X.db` copy predates it, the `-wal` copy was already reset, so committed frames are in neither). Discard and retry, up to 3 times, then keep the previous state for this poll.
  4. Open the copy (it is private, so a normal open is fine; `mode=ro` works too). On `SQLITE_CORRUPT`/`SQLITE_NOTADB` treat it as torn and retry as in 3.
  5. Delete the temp dir.
  Nothing is ever created next to agy's files, and no lock is taken on them. Same-size, same-mtime rewrites within one mtime tick can slip through step 3; the retry on corruption covers the bad cases, a silently older snapshot is corrected on the next poll. The torn-copy case was reasoned, not reproduced.
- If copying is rejected, open in place: `-wal` present → `mode=ro`; absent → `immutable=1`, then re-check after the read: if `-wal` appeared meanwhile, discard the result and re-read with `mode=ro`. On `SQLITE_CANTOPEN` from `mode=ro` (agy exited in between) fall back to `immutable=1`. The residual risk is the 3.53-style creation of sidecars in the exit race.
- `kill -9` leaves `-wal`/`-shm` behind; `mode=ro` reads them fine.
- Never read `~/.gemini/jetski-standalone-oauth-token` or `~/.gemini/antigravity/` auth state.

## 7. Fixtures (`fixtures/agy/<state>/`, scrubbed, from throwaway conversations)

Each dir mirrors the store layout:
- `conversation_summaries.sql` (real DDL + one row; `raw_summary` NULL)
- `conversations/<uuid>.sql` (`trajectory_meta` + `steps`; `metadata` kept as `X'…'` with fields 1, 3, 6, 7, 8, 11, 20, 26, 32 only (§2), all other blob columns NULL). The checker decodes the step creation time from it, so the protobuf path is exercised. In cut-back states the blobs are the final DB's, so fields 26 and 6/7/8 describe the step's final life; only field 1 (fixed at creation) is used.
- `brain/<uuid>/.system_generated/logs/transcript.jsonl`
- `expected.json`: `cases` (lock holder start time or null → expected status), `timing`, `note`

Placeholders: `{{CWD}}` = the throwaway conversation's dir; `{{HOME}}` and `{{USER}}` = the home dir and username anywhere else (they appear in transcript lines that cite task log paths). Lock holder start times are approximate (the throwaway's launch time to the second; the exact process start was not recorded) except where a case says chosen; only the tolerance cases sit near a boundary, and they are set relative to the decoded creation time. Intermediate states were rebuilt from a copy of the final DB with the step statuses and summary values recorded by the live monitor. Generator: `tools/mk_agy_fixture.py --root <copy>`. Tests create the presence lock themselves (`flock`) when a case says it is held. Check all with `python3 tools/check_status.py`.

| dir | state | expected |
|---|---|---|
| `waiting-permission/` (`556bfe30-…`) | `RUNNING`, nfi 1, `2:132/9`, 2 transcript lines | held by the original process → waiting; holder started 1.5 s after step 2's creation → waiting, 2.5 s → idle (tolerance); held by a later process → idle (stale); free → idle |
| `background-task/` (`556bfe30-…`) | `IDLE`, nfi 1, `6:132/2`, transcript line 6 `RUNNING` | held → busy (shell); free → idle |
| `idle-final/` (`556bfe30-…`) | `IDLE`, nfi 0, 20 steps DONE, transcript still has the stale `RUNNING` line | held → idle; free → idle |
| `stale-after-kill/` (`cef676d6-…`) | after `kill -9` while waiting and a later agy start: summary `IDLE`, 0; step `2:132/9` (rows cut back from the post-reopen copy) | free → idle; held by the reopening process → idle (stale guard). The round-2 case "held by the original process → waiting" was dropped: it paired the post-reconcile summary with a live original process, a state that never exists (the live pre-kill state is `waiting-permission/`) |

No agy error fixture: no terminal error was observed (§4). No interrupt fixture: interrupts leave no trace in storage (`idle-final` contains the Esc'd step as DONE).

## 8. Known gaps (phase 5 must handle)

- **flock probe collision** (§4 1b). The probe holds a shared lock for microseconds; an agy opening that conversation at that moment sees "already open" and runs as a lock-less second instance. Prefer the fd scan; if the probe is used, never probe a conversation that is not already believed live from the summaries row, and do not retry immediately on `EWOULDBLOCK`.
- **Lock-less instances.** A second instance never takes the lock, even after the first exits; only argv `--conversation=<uuid>` finds it. Instances that reached a conversation via `-c` or an in-TUI switch while another instance holds or held it are invisible.
- **Error status** has no observed evidence (§4 3); agy tiles will show idle after a failed turn.
- **Fixture coverage.** No fixture for ASK_QUESTION (138, never observed), sub-agent conversations, summary `BUSY`/`CANCELING`, an interrupt (leaves no trace), the second-instance case, or the wrong-cwd resume.
- **Background-task transition.** The ~11 s between approval and the move to a background task (§3) is unexplained; the rules follow the stored statuses, so they are right either way, but the delay was seen once.
- **Torn private copies** (§6) were reasoned about, not reproduced; the stat-before/after check is the mitigation.
