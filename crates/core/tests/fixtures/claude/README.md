# Claude reader fixtures

The test oracle for the Claude Code provider (spec §4). The reference is ccsession at the tag and
commit pinned in `oracle.json` (v0.5.1, `8d1fc37a45b3373f1e12d6e8c32d85b0fe7e8a96`). Every
expectation under `reader/` is what that ccsession produced, never written by hand. The cases under
`divergences/` are the exception, and they say so.

```
oracle.json   ccsession tag and commit the expectations come from; the generator refuses another
reader/       one case per reader rule: input files under a placeholder home, config, expected rows
divergences/  hand-written cases where switchyard deliberately differs from ccsession
sessions/     Session v1 examples (static output rows), copied from ccsession
schema/       session.v1.json, copied from ccsession ($id changed to a neutral urn)
```

`crates/core/tests/claude_fixtures.rs` checks that the files are all here, parse, have the shape
below, use only the known placeholders and pass the scrub check. `crates/core/tests/claude_reader.rs`
runs every case (and the steps, and the divergences) through the Rust provider, with nothing
normalised beyond the placeholders. So no expectation may depend on the home's length: a clipped
prompt, reply or title must be clipped before any `{{HOME}}` path in it.

## Reader case format

```jsonc
{
  "rule":   "the rule the case pins down",
  "config": { "app_dirs": ["{{HOME}}/Library/Application Support/Claude"] },  // optional, merged over the defaults
  "dirs":   ["Projects/garden"],                    // optional: empty dirs to create under the home
  "files":  { "<path under the home>": ... },       // object -> JSON file; array -> .jsonl, one line per item;
                                                    // string -> written as is
  "expect": {
    "live":     { "<session id>": { "<key>": <value>, ... } },   // the live sessions, by id
    "sessions": { "<session id>": { ... } }                      // the index rows, by id
  },
  "steps": [ ... ]                                  // optional: transcript-scan-stale and divergences (below)
}
```

How a case runs (ccsession's `tests/test_schema.py` `fill` + `run_case`):

1. Replace the placeholders in the file text, then parse it.
2. Lay out `dirs` and `files` under a fresh temp home, serialised as below.
3. Read with `claude_dir = <home>/.claude`, `projects_root = <home>/Projects`, the case's `config`
   on top, and the desktop data-dir root (`~/Library/Application Support` on the Mac) at
   `<home>/Library/Application Support`.
4. Use an **empty process table** for owner resolution, so `owner.pid` is null everywhere (the
   generator does the same). A real table would match a running desktop app without
   `--user-data-dir` to the test home's default data dir.
5. The set of ids in `live` and in `sessions` must equal the expected ids exactly. Each expected
   row is compared on its own keys only, so the provider may emit extra keys.

Copied cases list a few keys per row. Generated cases list the full public row, `owner` included.

### How files are written

Exactly as ccsession's `run_case` writes them, with Python's `json` defaults:
- An array becomes a `.jsonl` file with one `json.dumps(item) + "\n"` per item.
- An object becomes one `json.dump(obj)` with no trailing newline.
- `json.dumps` defaults: ASCII only (non-ASCII as `\uXXXX`, astral characters as surrogate pairs),
  separators `", "` and `": "`, no indent, keys in the fixture's order.

This matters beyond byte offsets: the mentions rule matches paths in `json.dumps(tool_use.input)`,
so a port that re-serialises the input must produce the same text.

In the fixture files themselves, combining marks, format and control characters and non-ASCII
spaces are written as `\u` escapes so they are visible; other non-ASCII (é, 🌱) is literal.

### Placeholders

| Placeholder | Replaced with |
|---|---|
| `{{HOME}}` | the case's temp home (JSON-escaped, inside strings) |
| `"{{PID}}"` (quoted) | the test process's pid, a number: alive |
| `"{{DEAD_PID}}"` (quoted) | a pid that isn't running. ccsession uses 999999, which is safe on macOS (pids stop at 99999) but not on Linux, where `pid_max` is 4194304 under systemd. **The Rust runner must spawn a child, wait for it (reap it) and use its pid.** |
| `{{PROC_START}}` | the test process's start time as Claude Code writes `procStart` on this platform. Mac: UTC asctime (`time.asctime(gmtime)`, what ccsession compares). Linux: `/proc/<pid>/stat` field 22 as a digit string (R2). |
| `{{PROC_START_OTHER}}` | a well-formed `procStart` that is **not** the test process's start. Mac: UTC asctime one hour before the real start (ccsession tolerates 2 s). Linux: field 22 plus 360000 ticks, as a digit string. ccsession only knows the Mac format, so `proc-start-other`'s expectation was produced on the Mac; the Linux value is the runner's to resolve. |

Generated cases put `{{PID}}` in live files without a `procStart` (except `proc-start-other`), so
they are platform neutral.

### Steps (transcript-scan-stale)

```jsonc
{ "do": "append" | "rewrite" | "replace", "path": "<file under the home>", "content": <array or string>,
  "keep_mtime": true,   // optional
  "stale": { "<path>": true|false }, "expect": { "sessions": { ... } } }
```

After the case's files are laid out, one incremental index is primed on them (the daemon's
`refresh_index`: `scan_index` with `files` and `scans` kept between calls). Each step then changes
the file and scans again:

- `append`: content appended (a string may be a partial line, with no newline);
- `rewrite`: truncated and rewritten in place (same inode);
- `replace`: written to a new file, then renamed over the old one (new inode);
- `keep_mtime`: afterwards the file's mtime is set back to what it was before the step, so a
  same-size rewrite keeps its `[int(mtime), size]` signature and is not read.

`stale` is `TranscriptScan.stale()` for that file just before the step's scan. `expect.sessions` is
exactly the rows that scan returned: changed transcripts only, full public rows. A divergence's
step may add `expect.removed`, the ids the scan reports removed (ccsession's scan reports none, so
for reader cases it is always empty).

## Divergences

Hand-written, **not** produced by ccsession: where switchyard reads something ccsession v0.5.1
doesn't. Same format as a reader case plus a `divergence` field saying what ccsession does instead.
The generator's runs confirm each one still differs from ccsession.

| Fixture | Divergence |
|---|---|
| `background-shell-transcript` | A live session the live file calls idle is busy while a background shell it launched runs: a Bash result's `toolUseResult.backgroundTaskId` starts one (from the call's timestamp), a final `<task-notification>` for that id or a TaskStop on it ends it; idle from the last end. A long-lived `run_in_background` process (a dev server, `tail -f`) keeps the session busy while the Claude process lives. Shells launched before the process started don't count (the `started - 1000` guard). Monitor tasks don't count: one that times out writes no final `<status>`, only an `<event>` notification like its other events; launch + `timeoutMs` bounds it, but the reader has no notion of now and the transcript doesn't change when the timeout passes, so nothing would trigger the re-read that ends it (a time-based end is possible later). Desktop sessions write `idle`, not `shell`, while a background shell runs; ccsession v0.5.1 tracks background agents only. Also (no fixture): an entry is a first copy or not once per entry, so every tracked call in one assistant entry counts; ccsession asks `_first_copy` per block and drops the second tracked call in an entry. |
| `context-led-prompt` | A user entry that leads with closed `<system-reminder>` or `<artifact-view-context>` blocks is read past them: the text after them is the prompt (first and last prompt, a turn, the prose summaries read) when it is non-empty and doesn't start with `<`. Sessions started from another one get their brief this way, often with no origin (SY-43). An unclosed block, or one followed by a wrapper, stays skipped. SY-42's hold clear (`last_prompt_at`) keeps its own rules. ccsession skips every user entry starting with `<`. |
| `linked-session` | `parent_id` comes from the desktop record's `spawnedFrom.sessionId` (Claude desktop's linked sessions: side sessions, proposals, forks): the `cliSessionId` of the record with that `sessionId`, in any instance (a child can live in another instance than its parent). Null without `spawnedFrom`, when no record has that id, when it names the session itself, or when `spawnedFrom` isn't an object or its `sessionId` isn't a non-empty string. ccsession doesn't read `spawnedFrom`; `parent_id` is not a ccsession key. |
| `needs-action` | needs_user comes from `postTurnSummary.needs_action`: true for non-blank text (after strip) or `true`, false for blank text or `false`; missing, null or another type falls back to `needs_user`. The stripped text is the extra key `needs_action_text`. Current desktop records write `needs_action` as the action wording, `""` when nothing is needed (spec §12); ccsession reads only `needs_user`. |
| `stale-row-removed` | A transcript read again that no longer makes a row (no turns, no record) has its old row removed (`expect.removed` in the step). ccsessiond keeps the stale row while the file exists. |

## Regenerating

```sh
uv run --no-project --with 'jsonschema>=4.18' python3 scripts/fixtures/gen_claude_fixtures.py          # rewrite the generated cases
uv run --no-project --with 'jsonschema>=4.18' python3 scripts/fixtures/gen_claude_fixtures.py --check  # compare byte for byte, write nothing
```

The script needs Python 3.12 or later and re-runs itself in UTF-8 mode. It takes ccsession by
`git archive` of the tag in `oracle.json` from `--ccsession` (default `~/Projects/ccsession`), and
stops if the tag no longer resolves to the pinned commit. It imports ccsession from a temp dir,
with `HOME` pointed at an empty temp dir and an empty process table, and never reads the real
`~/.claude`.

Both modes also:
- run every reader case back through ccsession, using ccsession's own comparison;
- with jsonschema installed, validate every row against the closed Session v1 schema;
- confirm each divergence still differs from ccsession.

Plain `python3` works too and skips the schema part. The output is byte-for-byte reproducible.

The copied files come from ccsession's `schema/fixtures/` at the pinned commit unchanged, apart
from the schema's `$id`. They already used the placeholders and passed ccsession's scrub test.

## Scrubbing

Content is made up: repos `garden` and `toys`, the example user `dev` in `sessions/`, PR URLs
under `https://github.com/example/`. The Rust test reads the fixtures, this README and the
generator, and refuses:
- ticket-like ids (`[A-Z]{2,}[-_]?\d{3,}`);
- home paths other than `/Users/dev`;
- user paths elsewhere: a tilde followed by a letter, mounted-volume paths, Windows profile dirs;
- URLs other than `github.com/example` and `json-schema.org`.

Literal names (employer, usernames) are never written into code. To check them too, put them one
per line in `scripts/fixtures/scrub-deny.txt` (git-ignored), or pass
`SCRUB_DENY=name1,name2 cargo test -p switchyard-core --test claude_fixtures`.

## Cases

Copied from ccsession (`reader/`):

| Fixture | Rule |
|---|---|
| `api-error` | An API error as the newest entry makes a live session status error, with error_kind, api_status, resets_at; outcome error |
| `archived` | archived is the record's isArchived |
| `background-shell` | Live status `shell` (background shell still running) is busy; unknown statuses are unknown |
| `cowork` | Cowork sessions: kind cowork, transcript in the cowork dir, project from the first selected folder |
| `discover-data-dirs` | With app_dirs unset, every `Application Support/Claude*` dir with claude-code-sessions is read |
| `dormant` | A desktop record without a live process is dormant; with one (hostSessionId join) it isn't; cli never is |
| `error-cleared` | An API error clears on the next successful assistant turn |
| `interrupted` | A last user entry that is an interrupt gives outcome interrupted; interrupts aren't prompts or turns |
| `live-without-proc-start` | A live file without procStart is kept on an alive pid; a dead pid is dropped |
| `proc-start-mismatch` | A live file whose procStart doesn't match the process start is dropped (pid reuse); its wrong value is a fixed Mac-format date |
| `shared-account-two-instances` | instance is the data dir name, account the account-id folder; one account under two instances |
| `subagent-background` | Idle with a background agent running is busy, until a final task notification |
| `subagent-finished` | After the last subagent finishes, idle again (from the notification); duplicates don't relaunch |
| `subagent-foreground` | Idle with an Agent/Task call without a result (made by this process) is busy |

Generated by `scripts/fixtures/gen_claude_fixtures.py` (`reader/`):

| Fixture | Rule |
|---|---|
| `worktree-folding` | `<root>/<repo>/.claude/worktrees/<x>/...` folds to `<repo>`, from transcript, record or live file; the record's cwd wins; root and outside have no project |
| `mentions-attribution` | No cwd project: the repo most mentioned in main-thread tool_use inputs, if its dir exists and has >= 3; ties go to the first mentioned; sidechain, isMeta, API-error entries and reply text don't count; `..` quirk |
| `record-without-transcript` | A desktop (or cowork) record without its transcript still gets a row from the record; no cliSessionId is skipped |
| `title-precedence-and-clip` | Record title, else custom-title > ai-title/summary; collapsed (Unicode whitespace) and clipped to 120; blank becomes ""; live titles replace it unclipped |
| `branches-fallback` | Last non-HEAD gitBranch, else `writtenBranches[-1]`, else null |
| `last-max` | last = max(record lastActivityAt, transcript's last timestamp in file order); created = record, else first timestamp; ms, offsets, unparsable and 0 values |
| `prompt-clip-280` | Prompts and reply collapsed (Unicode whitespace) and clipped to 280 code points; first_prompt falls back to initialMessage |
| `same-session` | `_same_session`: a desktop row under a different host id keeps its index row dormant; the live row is a stripped copy owned by the live process; null ids match |
| `transcript-scan-stale` | Incremental transcript reads; `TranscriptScan.stale()` on truncate or replace; not stale on an in-place rewrite to at least the offset; unchanged signature not read |
| `proc-start-other` | A well-formed procStart that isn't the process's start is dropped; a matching one is kept (`{{PROC_START_OTHER}}`) |

Session examples (`sessions/`): `cli`, `cowork`, `desktop`, `error`, `waiting` (one Session v1 row
each) and `live` (a `/v1/live` snapshot: machine, now, sessions).
