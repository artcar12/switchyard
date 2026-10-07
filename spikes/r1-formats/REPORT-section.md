## R1: opencode and agy session storage (SY-5)

Versions: opencode 1.18.32, agy 1.3.1; macOS 26.7.1 (Intel), 2026-10-07. Linux not inspected. Details: `spikes/r1-formats/opencode.md`, `agy.md`. Fixtures: `spikes/r1-formats/fixtures/{opencode,agy}/` (3 each, from throwaway sessions, scrubbed); generators in `tools/`.

### Result

**agy has real live state; opencode has none.**

**agy** (root `~/.gemini/antigravity-cli/`):
- Live: the process with a conversation open holds a flock on `presence/<uuid>.lock` (agy's own "Conversation already open" check uses it; released on `kill -9`; the file stays after exit, so only the lock counts).
- Waiting: a step with `status = 9` (WAITING) in `conversations/<uuid>.db`; visible within one 0.5 s poll of the prompt appearing.
- Busy / idle / background shell: `conversation_summaries.db` `status` (`CASCADE_RUN_STATUS_*`) and `not_fully_idle`. Summary rows are written at turn boundaries; steps update in real time.
- Prose: `brain/<uuid>/.system_generated/logs/transcript.jsonl` (prompt inside `<USER_REQUEST>`; append-only, so its per-line `status` goes stale).
- Project: `~/.gemini/config/projects/<id>.json`.

**opencode**: one SQLite DB, `~/.local/share/opencode/opencode.db` (tables project, session, message, part, event). No live file.
- Running is inferable: the last assistant message has no `time.completed`.
- **Waiting can't be read from storage**: a pending permission prompt is byte-identical to a running tool. Only (a) guessed (a `running` tool part with no `$SHELL -c` child under the owning process) or (b) read exactly from the TUI's HTTP API (`/session/status`, `/permission`), which exists only when opencode is started with `--port`.

**Resume**, tested once per tool in the session's cwd under a pty (asked "what command did you run first?", got the right answer, the new turn landed in the same id):
- opencode: `opencode -s <ses_id>` in `session.directory`.
- agy: `agy --conversation=<uuid>` in `workspace_uris[0]`.
- Both CLIs print this command on exit. Both work from another cwd, but opencode's process cwd is then wrong and agy asks to trust the dir: always `cd` first.

**Crashes leave stale "running" state in both stores** (opencode: 4 incomplete assistant messages already in the real DB; agy: RUNNING and WAITING survive `kill -9`). Status must be gated on a live process or lock.

### SessionProvider methods per tool

| method | Claude Code (reference) | opencode | agy |
|---|---|---|---|
| `live()` | `~/.claude/sessions/<pid>.json` | **Synthesized, partly meaningful.** Process table (`opencode` argv, cwd, `-s <id>`) + DB (last message/parts, child sessions) + child processes. busy/idle/error reliable; **waiting heuristic** (exact only with `--port`). Process→session mapping is a heuristic on cwd + recency; ambiguous with two TUIs in one dir. | **Meaningful.** live = lock held; waiting = step status 9; busy = summary RUNNING, a step at 1/2/8/11, or IDLE with `not_fully_idle=1` (the `shell` equivalent); error = last step ERROR_MESSAGE or status 7. |
| `index(since)` | transcripts + desktop records | **Meaningful.** `session.time_updated`, or `event.rowid` as a change cursor (2.4 ms on a 241 MB DB). Project = `project.worktree` (id = root-commit sha, or `global`). | **Meaningful.** `conversation_summaries.last_modified_time`; project from the projects JSON. |
| `prose(id)` | transcript JSONL | **Meaningful.** `message` + `part` rows (text parts minus `synthetic`, plus tool parts). | **Meaningful.** `transcript.jsonl`. |
| `owner(of)` | routing to a desktop instance | **Not meaningful for routing.** At most the owning pid (a "don't resume twice" guard); folds into `live()`. | Same: the pid holding the lock (fd scan); folds into `live()`. |
| `resume_cmd(s)` | `claude --resume <id>` in cwd | **Meaningful.** `opencode -s <id>` in `session.directory`; keeps agent and model. | **Meaningful.** `agy --conversation=<uuid>` in `workspace_uris[0]`; default model unless `--model`. |
| statuses | waiting, busy, idle, error, unknown, dormant, archived | waiting (heuristic), busy, idle, error (`APIError` statusCode, no reset time), unknown (ambiguous mapping). No dormant. Interrupt = `MessageAbortedError`, shown idle. | waiting, busy, idle, error (no reset time seen). No dormant/archived. Interrupt not recorded in storage (Esc marks the step DONE). |

**Trait verdict:** it can stay as written, provided `live()` receives the engine's process snapshot. For both TUI providers `owner()` collapses into `live()` (a pid, not a route).

### Measurements

- opencode (241 MB DB, `mode=ro`): change-cursor query 2.4 ms; last message of a session 0.06 ms; all 103 sessions 0.22 ms.
- opencode TUI startup ~5 s; once ~40 s with `--port` (HTTP API answered once the TUI was up).

### Spec gaps found (not filed)

1. **`trait Platform` has no open-files call.** agy's best live test is "which `agy` pid has `presence/<uuid>.lock` open" (macOS `proc_pidinfo(PROC_PIDLISTFDS)` + `PROC_PIDFDVNODEPATHINFO`; Linux `/proc/<pid>/fd` or `/proc/locks`). Alternative: a non-blocking `flock` probe, which briefly takes the lock and can make an agy opening at that instant report "already open". Suggest `open_files(pid)` on `Platform`.
2. **opencode waiting** needs a choice: (a) heuristic (running tool part ≥ 2 s with no shell child; long MCP calls give false positives); (b) `--port` + `GET 127.0.0.1:N/permission` (exact, but a localhost HTTP call vs §3 "no network calls of its own", and Arthur would have to start opencode with `--port`); (c) show busy instead of waiting for opencode.
3. **SQLite read mode.** Opening a WAL DB with `mode=ro` when no `-wal` exists creates empty `-wal`/`-shm` files in the tool's store (happened here to agy's DBs; agy removed them on its next clean exit; reproduced on SQLite 3.53.4). Rule: `mode=ro` if `-wal` exists, else `immutable=1`.
4. **Summary runs land in the user's stores** (`opencode run`, `agy -p`), so they must be filtered by the private cwd (`session.directory` / `workspace_uris`). The delegation wrappers' runs already show up this way.
5. **Process matching must exclude non-session subcommands**: opencode `serve`, `web`, `attach`, `acp`, `mcp`, `models`…; agy `models`, `mcp`, `remote-control`, `mic-serve`, `agentapi`, `update`….
6. Each agy process starts localhost gRPC/HTTP servers on random ports. Not needed, not investigated.

### Side effects in Arthur's stores (left for him to remove)

- opencode sessions (`opencode session delete <id>` removes cleanly): `ses_ee8332ecbffeu076APcF1p0Qhk`, `ses_ee8304b82ffe39Sb6vC6Dx6VYD`, `ses_ee817ff91ffeDr81j8xSEQWcs4`, `ses_ee82371d3ffec3lvOngDfAeHEq` (+ child `ses_ee82335e5ffeRnKNOXpYdS0yPZ`). Also two project rows (one created by `opencode models` in the worktree) and prompt-history entries; no CLI to remove those.
- agy conversations `556bfe30-006e-4e8c-aca8-3c06ee06f97e` and `cef676d6-88d7-4adc-a5c0-3535ebfcadc8` (each: `conversations/<id>.db*`, `brain/<id>/`, `presence/<id>.lock`, `annotations/<id>.pbtxt`, a summary row), entries in `cache/last_conversations.json` and `history.jsonl`, and **three temp dirs added to `settings.json` `trustedWorkspaces`** (scratchpad paths that no longer matter once deleted).
