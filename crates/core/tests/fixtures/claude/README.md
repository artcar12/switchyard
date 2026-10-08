# Claude reader fixtures

The test oracle for the Claude Code provider (spec §4). ccsession v0.5.1 is the reference: every
expectation here is what ccsession v0.5.1 produced, never written by hand.

```
reader/     one case per reader rule: input files under a placeholder home, config, expected rows
sessions/   Session v1 examples (static output rows), copied from ccsession
schema/     session.v1.json, copied from ccsession ($id changed to a neutral urn)
```

`crates/core/tests/claude_fixtures.rs` checks that the files are all here, parse, have the shape
below, use only the known placeholders and pass the scrub check. Running the cases through the
Rust provider comes with the port (SY-13.3).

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
  "steps": [ ... ]                                  // optional, transcript-scan-stale only (below)
}
```

How a case runs (ccsession's `tests/test_schema.py` `fill` + `run_case`):

1. Replace the placeholders in the file text, then parse it.
2. Lay out `dirs` and `files` under a fresh temp home.
3. Read with `claude_dir = <home>/.claude`, `projects_root = <home>/Projects`, the case's `config`
   on top, and the desktop data-dir root (`~/Library/Application Support` on the Mac) at
   `<home>/Library/Application Support`.
4. The set of ids in `live` and in `sessions` must equal the expected ids exactly. Each expected
   row is compared on its own keys only, so the provider may emit extra keys.

Copied cases list a few keys per row. Generated cases list the full public row except `owner`:
its pid comes from the machine's process table (a running desktop app without
`--user-data-dir` would match the test home's default data dir), so it isn't reproducible.

### Placeholders

| Placeholder | Replaced with |
|---|---|
| `{{HOME}}` | the case's temp home (JSON-escaped, inside strings) |
| `"{{PID}}"` (quoted) | the test process's pid, a number: alive |
| `"{{DEAD_PID}}"` (quoted) | 999999, above the pid ceiling on macOS and default Linux: dead |
| `{{PROC_START}}` | the test process's start time as Claude Code writes `procStart` on this platform. Mac: UTC asctime (`time.asctime(gmtime)`, what ccsession compares). Linux: `/proc/<pid>/stat` field 22 as a digit string (R2). |

Generated cases put `{{PID}}` in live files without a `procStart`, so they are platform neutral.

### Steps (transcript-scan-stale)

```jsonc
{ "do": "append" | "rewrite" | "replace", "path": "<file under the home>", "content": <array or string>,
  "stale": { "<path>": true|false }, "expect": { "sessions": { ... } } }
```

After the case's files are laid out, one incremental index is primed on them (the daemon's
`refresh_index`: `scan_index` with `files` and `scans` kept between calls). Each step then changes
the file and scans again:

- `append`: content appended (a string may be a partial line, with no newline);
- `rewrite`: truncated and rewritten in place (same inode);
- `replace`: written to a new file, then renamed over the old one (new inode).

`stale` is `TranscriptScan.stale()` for that file just before the step's scan. `expect.sessions` is
exactly the rows that scan returned: changed transcripts only, full public rows minus `owner`.

## Regenerating

```sh
uv run --no-project --with 'jsonschema>=4.18' python3 scripts/fixtures/gen_claude_fixtures.py          # rewrite the 9
uv run --no-project --with 'jsonschema>=4.18' python3 scripts/fixtures/gen_claude_fixtures.py --check  # compare, write nothing
```

The script takes ccsession v0.5.1 by `git archive` from `--ccsession` (default
`~/Projects/ccsession`), imports it from a temp dir with `HOME` pointed at an empty temp dir, and
never reads the real `~/.claude`. Both modes also run all 23 reader cases back through ccsession
(its own comparison) and, with jsonschema installed, validate every row against the closed Session
v1 schema. Plain `python3` works too and skips the schema part. The output is byte-for-byte
reproducible.

The copied files come from ccsession's `schema/fixtures/` at v0.5.1 unchanged, apart from the
schema's `$id`. They already used the placeholders and passed ccsession's scrub test.

## Scrubbing

Content is made up: repos `garden` and `toys`, the example user `dev` in `sessions/`, PR URLs
under `https://github.com/example/`. The Rust test refuses ticket-like ids
(`[A-Z]{2,}[-_]?\d{3,}`), home paths other than `/Users/dev`, and URLs other than
`github.com/example` and `json-schema.org`.

## Cases

Copied from ccsession v0.5.1 (`reader/`):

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
| `proc-start-mismatch` | A live file whose procStart doesn't match the process start is dropped (pid reuse) |
| `shared-account-two-instances` | instance is the data dir name, account the account-id folder; one account under two instances |
| `subagent-background` | Idle with a background agent running is busy, until a final task notification |
| `subagent-finished` | After the last subagent finishes, idle again (from the notification); duplicates don't relaunch |
| `subagent-foreground` | Idle with an Agent/Task call without a result (made by this process) is busy |

Generated by `scripts/fixtures/gen_claude_fixtures.py` (`reader/`):

| Fixture | Rule |
|---|---|
| `worktree-folding` | `<root>/<repo>/.claude/worktrees/<x>/...` folds to `<repo>`, from transcript, record or live file; root and outside have no project |
| `mentions-attribution` | No cwd project: the repo most mentioned in main-thread tool_use inputs, if its dir exists and has >= 3; sidechain and reply text don't count |
| `record-without-transcript` | A desktop (or cowork) record without its transcript still gets a row from the record; no cliSessionId is skipped |
| `title-precedence-and-clip` | Record title, else custom-title > ai-title/summary; clipped to 120; live titles replace it unclipped |
| `branches-fallback` | Last non-HEAD gitBranch, else `writtenBranches[-1]`, else null |
| `last-max` | last = max(record lastActivityAt, transcript's last timestamp in file order); created = record, else first timestamp |
| `prompt-clip-280` | Prompts and reply collapsed and clipped to 280 code points; first_prompt falls back to initialMessage |
| `same-session` | `_same_session`: a desktop row under a different host id keeps its index row dormant; the live row is a stripped copy |
| `transcript-scan-stale` | Incremental transcript reads; `TranscriptScan.stale()` on truncate (size < offset) or replace (new inode) |

Session examples (`sessions/`): `cli`, `cowork`, `desktop`, `error`, `waiting` (one Session v1 row
each) and `live` (a `/v1/live` snapshot: machine, now, sessions).
