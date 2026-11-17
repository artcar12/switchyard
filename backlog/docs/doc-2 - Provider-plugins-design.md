---
id: doc-2
title: Provider plugins design
type: specification
created_date: '2026-11-17 00:32'
updated_date: '2026-11-17 00:32'
---
# Switchyard provider plugins: design (PROPOSAL)

Backlog doc-2 (imported from `docs/plugin-design.md` on 2026-11-16, SY-46; "spec" below means doc-1). Status: **proposal** (2026-10-26), being built in phases under SY-44: P0 (runtime spike), P1 (the registry in Rust) and P2 (the plugin host, SY-44.3, 2026-11-02) are done; spec §12 logs what each decided. No real agent is a plugin yet. The spec's §2 and §3 stay as they are until this is approved; spec §12 records the decisions that shaped it. Reviews of the first draft of the plan: `.agent-runs/REVIEW-plugin-design-*.md` (local only).

## 1. Why

Switchyard's agent support is the most owner-specific part of the app. Claude Code, opencode and agy are compiled into the core as Rust modules (`crates/core/src/providers/`), and dozens of non-test sites name them directly (§2 lists them). For a public open-source release, people should be able to turn agents on and off and add their own without recompiling.

Decided by Arthur, 2026-10-26:

- Plugins are written in TypeScript only.
- Every provider is a plugin, Claude Code included. They all work the same way; none stays special in Rust.
- Claude-desktop-only behaviour (routing Open to the owning instance, archive, cowork sessions, instance and account tags) becomes optional capabilities any plugin can declare.
- First-party plugins live in the main repo as the examples others copy, often with AI help.
- First-party plugins ship readers only, no hooks (§4).

Goals: the core knows no agent; plugins are enabled per machine; a third party ships a plugin as a folder; nothing regresses during the move. Non-goals: a marketplace, remote install, auto-update, plugins that add UI.

### Prior art (checked 2026-10-27)

The tools that track several agent sessions at once all launch the agents themselves, in their own tmux sessions, git worktrees or terminal, and learn status from that wrapper or from hooks:

| Tool | Shape | Agents | Licence |
|---|---|---|---|
| Claude Squad (github.com/smtg-ai/claude-squad) | TUI; tmux plus a git worktree per session, diff review | Claude Code, Codex, Gemini, Aider | AGPL-3.0 |
| Agent of Empires (github.com/agent-of-empires/agent-of-empires) | TUI and web; a tmux session per agent, optional worktree or container | Claude Code, OpenCode, Codex, Gemini CLI and others | MIT |
| Nimbalyst (github.com/nimbalyst/nimbalyst) | Electron desktop and iOS; worktree per session, kanban, session search | Claude Code, Codex; OpenCode and Copilot in alpha | MIT |
| amux (github.com/mixpeek/amux) | Rust daemon, web and phone UI; needs tmux | Claude Code, Codex, Gemini CLI, OpenCode | MIT per the repo, its README badge says Commons Clause |
| cmux (cmux.com) | native macOS terminal on libghostty; CLI, Unix socket and hooks for status | CLI agents run in its panes | GPL |
| Superset (cmux.com/compare/cmux-vs-superset) | Electron workspace around tasks and worktrees | any CLI agent in its workspaces | Elastic License 2.0 |

None finds sessions started elsewhere: in the user's own terminal, an IDE, or the Claude desktop app. Switchyard's reader input does that from agent data and the process table, and the events input (§12) covers what wrapper tools get from hooks. What they have that Switchyard doesn't (worktree management, diff review, phone control, cost tracking) is out of scope here. A plugin system for adding agents to such a tool wasn't found: wrappers run any CLI in a pane, and Nimbalyst's extension SDK adds UI, not agents.

## 2. Where providers are hard-coded today

| Site | Today | Becomes |
|---|---|---|
| `model/session.rs:10` `Provider` enum, `Provider::ALL` | closed enum: Rust, ts-rs union (`ui/src/types/generated/Provider.ts`), schema enum (`crates/core/schema/snapshot.v1.json`), DB key | string `ProviderId` (§6) |
| `providers/mod.rs:385` `all()` | hard-coded list of three | registry built from enabled plugins |
| `providers/mod.rs:107` `ProseSource::read_tail` | matches on the enum | the plugin's `prose(id)`, served by a context that `index` never occupies, so the drawer and summaries don't wait behind a scan (§5) |
| `platform/mod.rs:117` `AGENT_NAMES`, `platform/mod.rs:133-145` `argv_names_agent` | static process-name list, plus a Claude rule matching title-rewritten Electron argv; `node` and `bun` are owned by no provider, a guard for scripts that set `process.title` to an agent's name after the first look (`platform/mod.rs:101-106`) | union of enabled manifests' `processes`, each a name or an argv pattern (§5); `node` and `bun` stay a fixed host list, re-read each table as now, and reach a plugin only when they then match its `processes` |
| `summaries/template.rs:36-58` default templates and program names | per variant | manifest `summary.args` and `cli.program` (§5) |
| `summaries/reply.rs:5-9, 97-121` reply envelope | unwraps Claude's `--output-format json` envelope (`type: "result"`, `is_error`, `error…` subtypes to `provider_error`, the model from `model` or `modelUsage`) | a named, documented reply format the manifest picks with `summary.reply` (`text`, the default, or `json-envelope`, this shape); the parser stays in core as a format any plugin can use, not a provider branch (P6) |
| `summaries/mod.rs:408` `PREFERRED = Agy` | hard-coded owner choice | config `summary_provider` |
| `api/mod.rs:458-500` archive, `ui/src/panel/model.ts:171` `hasRecord` | calls `claude_code::set_archived`; the UI offers Archive by kind | `archive` capability plus each row's `archivable` (§6, §7) |
| `open/mod.rs:179-225` `route`, `open/mod.rs:86-104` deep-link format and `claude-open` exit codes, `ui/src/panel/skins/shared.tsx:62` | branch per session on Claude's `SessionKind`; Claude's link and exit-code table | each row's `open_via` (§6); link format and exit-code table move into the Claude plugin's `native_open` (§7) |
| `model/config.rs:76-119` `claude_dir`, `agy_dir`, `opencode_dir`, `claude_data_dirs`, `claude_data_root`, `provider_paths`, `summary_templates`; `model/config_file.rs:332-342` doctor's per-key checks | per-agent fields under `deny_unknown_fields` | `plugins.<id>.settings`, validated by each manifest's schema (§8) |
| `model/config.rs:100-105` `instance_accounts`, `cli_account`, `account_class` | read inside each provider to set `account` and class | stay host config; the host applies them after ingest (§8) |
| `model/session.rs:10` `Provider` derives `Ord` in enum order | drives the row tie-break (`engine/mod.rs:1971`), map order and summary fallback | explicit registry order (§6) |
| `api/mod.rs:476, 505-517` archive and Open, `store/mod.rs:63` `user_meta` `(kind, ref)`, `store/mod.rs:579-600` `clear_resumed_holds`, `store/mod.rs:620` `knows_session`, `store/search.rs:576` the search upsert's meta join, `api/mod.rs:592` `session_meta`, `ui/src/panel/data.ts:113-127, 163-164, 293-294, 320`, `ui/src/panel/model.ts:211, 228, 383, 497-498`, `ui/src/views/Sessions.tsx:89-93`, `ProjectDetail.tsx:84`, `components/session.tsx:14` `OpenBtn`, `ui/src/panel/data.ts:259-262, 280` pins, holds and the localStorage pin cache, `cli/src/main.rs:27, 317-338` `hold <id>` | look sessions up by bare id | `(provider, id)` everywhere (§6) |
| `ui/src/panel/data.ts:107` dormant query `kind: 'code'` | Claude's kind | each row's `dormant_eligible` (§6) |
| `providers/opencode/procs.rs:14-34, 71-124`, `providers/agy/mod.rs:57-76, 449-475` argv classifiers | tell session processes from other commands (`opencode models` isn't a session) and take session ids from argv, inside each provider | move into each plugin's `live`; their existing argv test cases become `plugin test` fixtures, gated in P3 and P4 |
| `providers/claude_code/rows.rs:72-76` `project_of` (used by all three providers), `ui/src/panel/model.ts:155` | the project rule folds `.claude/worktrees` paths, for every agent | host config `worktree_dirs`, defaulting to the enabled manifests' `worktree_dirs` (the Claude plugin's `.claude/worktrees`), applied to every session (§8) |
| `ui/src/panel/model.ts:203, 222, 563, 564`, `model.ts:141-146` `PinInfo` | `claude_code` never gets an agent tag, and is the fallback provider (with `kind: 'code'`, so its hover reads "Click to open in Claude", `skins/shared.tsx:62`) for a pinned tile with no row; the pin cache stores no provider | generic tag rule (§9); the pin cache stores the provider, and unresolved entries are handled as in §6 |
| `store/search.rs:536-573` `stored_hashes` | deletes every search row whose provider this build doesn't parse | keeps them, hidden (§9) |
| `app/src/lib.rs:253-257` summary program resolution | typed by `Provider` | string id |
| `ui/src/panel/model.ts:173-180, 276-288, 318-329` instance and account tags, `describeTag`, `TAG_KINDS` | strips "Claude" from data folder names, takes two characters of the account id, describes both as Claude data | plugin-supplied instance and account tags and legend wording (§7) |
| `ui/src/actions.ts:35-36`, `ui/src/panel/Panel.tsx:57` | Claude-specific copy | plugin metadata and capability wording |
| `ui/src/actions.ts:63` (instance in the Open toast), `ui/src/views/SessionDrawer.tsx:102` ("Desktop ID"), `summaries/mod.rs:592` `other_hint` | Claude fields and wording | capability fields and labelled `ext` keys (§6) |
| `ui/src/panel/model.ts:342, 428, 445, 504, 569, 675` | pins, holds, the local archive overrides and live ids keyed by bare id | `(provider, id)` keys (§6) |
| `ui/src/transport/mock.ts:296, 320` | test mock branching on `kind === 'cli'` with fixed providers | mock data from a test registry |
| `api/mod.rs:79` | imports `claude_code::set_archived` | archive capability (§7) |
| `app/src/search.rs:104` `Provider::ALL.len()`, `app/src/lib.rs:213` locates `claude-open` | app crate | registry; helper declared by the plugin's `native_open` (§7) |
| `store/search.rs:443` facets, `model/config.rs:233` `default_templates`; `api/types.rs:131, 222, 249`, `api/projects.rs:247-251` | loop `Provider::ALL`; typed by the enum | registry; string id |
| `model/config.rs:26, 39, 54, 190` `$CLAUDE_CONFIG_DIR` | read by the host's `Paths` | the Claude plugin's `claude_dir` default (§5) |
| `app/tauri.sidecar.conf.json:4` | bundles `binaries/claude-open` | a first-party asset the Claude plugin's `native_open` names (§7) |
| `ui/src/panel/model.ts:186` `PROVIDER_TAG`, `PROVIDER_NAME`; `views/model.ts:222`; `Dashboard.tsx:211` copy | exhaustive tables, "Claude Code, opencode and agy" | plugin metadata from the API (§9) |
| `cli/src/main.rs` doctor, `hold --self` (`main.rs:268-284` reads `cfg.claude_dir`) | special-cases Claude, loops a hand-built list; `--self` uses `claude_code::session_of_ancestor` | per-plugin `doctor`; from P1 `--self` reads the Claude plugin's `claude_dir` setting; how it finds other agents is decided in P2 (§13) |
| `providers/claude_code/live.rs:43-55`, `providers/agy/mod.rs:479`, `providers/opencode/mod.rs:370` same-start check | two different rules: Claude compares an agent-written `procStart` (seconds within 2 s on macOS, exact ticks on Linux; documented at `platform/mod.rs:45-60`); agy and opencode compare two host reads exactly | two host functions kept apart, one per rule (§5); moved in P2, before P6 deletes the providers |
| `open/mod.rs:208-214` `already_running` | refuses to resume any running `Cli` row (Claude CLI, and every opencode and agy session) | the same rule keyed on `open_via: terminal` and a live status (§6); no behaviour change |

## 3. Shape: one contract, two inputs

A plugin declares one or both inputs. Both become the same session delta, keyed by `(provider, id)`, and the panel, dashboard and store never know which input a session came from. That pair is the session's identity everywhere, not only in the engine (§6): two plugins may use the same id.

- **Reader**: index, live, prose, resume, run in the TS runtime. It sees history, sessions from before setup, and everything the agent writes to disk. Every first-party plugin is a reader.
- **Events**: the plugin ships a hook snippet (or a `switchyard run <agent>` wrapper for agents without hooks) that calls `switchyard emit` with already-normalized events. An events-only plugin needs no runtime, so it may declare only the capabilities served from its manifest and events (`resume`, `summaries`); a capability backed by a plugin method (`native_open`, `archive`, `instances`, `accounts`, `dormant`, `needs_action`, `linked`) needs the reader input, and the host rejects a manifest that declares one without it. It sees only sessions started after setup.

The runtime starts only if an enabled plugin has a reader.

### Rejected extremes

Reader-only would be this design without the events input; it is what phases P0 to P6 build. It stays the default for first-party plugins. Events-only was considered as the whole design and rejected:

| | Reader | Events |
|---|---|---|
| Status | inferred from agent files and the process table | pushed by hooks, exact |
| History, pre-setup sessions | yes | only through separate importers |
| Claude desktop extras | kept as capabilities | lost unless hooks expose them |
| Breaks when | private file formats change | hook APIs change (about as often, at current release rates) |
| Runtime cost | TS runtime, per-tick work | near zero |
| Touches the user's machine | nothing outside Switchyard | installs hooks into other tools' config |
| Failure mode | a crash, restarted and visible | a hook fails silently and the session never appears |

Writing a new plugin is cheap either way, because people will copy the first-party ones. The hard part of a reader is the status semantics (busy with a background task, agy's lock file, opencode's waiting state), which comes from watching real sessions, not from copying code.

## 4. Hooks: facts checked 2026-10-26

- **Claude Code 2.1.310**: 33 hook events, including `SessionStart`, `UserPromptSubmit`, `Notification`, `PermissionRequest`, `Stop`, `StopFailure`, `SessionEnd`. The docs say the same events fire wherever Claude Code runs, the Desktop app included (code.claude.com/docs/en/hooks). Not tested against desktop Code sessions on the Mac.
- **opencode 1.19.4**: TS/JS plugins under Bun, from `~/.config/opencode/plugins/` or `.opencode/plugins/`; session events `session.created`, `session.status`, `session.idle`, `session.updated`, `session.error`, `session.deleted` (opencode.ai/docs/plugins). Payloads are not documented there.
- **agy 1.4.7**: plugins carry a `hooks.json`; hook commands get JSON on stdin (including `lastUserInput`); `PreToolUse`, `PostToolUse` and stop hooks exist (`agy changelog`). Event names beyond those and the trust file (`~/.gemini/trusted_hooks.json`) come from third-party guides, unverified.

So all three could feed the events input later. First-party plugins still ship no hooks: their readers already see live state without editing the agents' config (Claude writes exact status to `sessions/<pid>.json`), and a second source for the same session only adds races. The events input is for third-party agents with no readable live state.

## 5. Reader input

### Runtime

A bundled **Deno** sidecar. TS runs with no build step, users need no Node, and authors test with plain `deno test`. P0 decides between two shapes:

- one long-lived process per plugin (the Grafana/go-plugin and language-server model: clear crash and permission boundary, runtime cost repeated per plugin);
- one shared host process with each plugin in its own permission-scoped Worker (Raycast's and VS Code's shared-host model: one runtime, a runaway plugin can stall others unless isolated). Per-Worker permissions may still need Deno's `--unstable-worker-options`; P0 checks.

Either shape runs each plugin's `index` in its own execution context (a second process or Worker), separate from the one that serves `live`, `prose`, `resume` and the optional calls, because a synchronous TS `index` would otherwise block them for a whole scan, as today's detached `index_job` thread avoids. The contexts share no memory; anything `live` needs from indexing goes through the host (the cursor and the indexed rows). A third context, `serve` (P6 prep, SY-44.7.1), takes a first-party plugin's calls made in place of its Rust provider and the shadow's prose sample, so a slow one never unloads the `live` and `index` contexts the shadow compares. What `index` shares (`IndexResult.shared`) is handed to `serve` as it is to `live`, with its version, when the context may not hold it. P0 measures it: with the Claude speed corpus indexing, `live` stays within 100 ms of its tick and a `prose` call returns within 500 ms.

Either way, a plugin gets no direct file access (`--allow-read` covers only its own folder), no `--allow-run` and no network. It reads agent data only through the host services (below), which check its effective read roots on every call, so a root that appears while the app runs (a new `Claude*` folder) is readable at once without restarting the plugin. P0 measures what that indirection costs. Deno permissions are a crash and permission boundary, not a full sandbox: same-thread code shares privileges, and permissions are not a quota.

Alternatives considered: embedded `deno_core` (one process, but our own ops and transpile step and a heavier Rust build); QuickJS (about 1 MB, no JIT, needs a TS strip step); the user's own Node or Bun (no bundle cost, but no sandbox, version skew, and macOS GUI apps don't inherit the shell PATH); WASM via Extism (TS has to be compiled with QuickJS inside each plugin, which breaks the no-build goal).

### Package

A plugin is a folder with `switchyard-plugin.json` and a TS entry. Its `id` is unique in the registry: the ids of first-party plugins are reserved, so a third-party folder claiming one (a copied `claude_code` folder, or a plugin taking `agy` to become the summary runner) is listed as a conflict and never loaded, and of two third-party folders with the same id neither loads until one is removed or renamed; the Plugins tab and `doctor` show the conflict.

An illustrative manifest (the agent and its flags are made up):

```json
{
  "id": "example",
  "name": "Example Agent",
  "tag": "EX",
  "color": "#10a37f",
  "version": "0.1.0",
  "protocol": 1,
  "entry": "plugin.ts",
  "inputs": ["reader"],
  "capabilities": ["resume", "summaries"],
  "read": [],
  "processes": ["example-agent"],
  "cli": { "program": "example-agent" },
  "summary": { "args": "run --quiet --prompt-file {prompt_file} --workdir {dir}" },
  "settings": {
    "data_dir": { "type": "path", "grants_read": true,
                  "default": { "macos": "~/Library/Application Support/ExampleAgent",
                               "linux": "${XDG_DATA_HOME:-~/.local/share}/example-agent" } }
  }
}
```

- **Read roots.** A plugin's effective read roots are its fixed `read` entries plus the expanded value of every `path` setting marked `grants_read`. A `paths` setting is a list of paths, and `grants_read` applies to each entry. Defaults can differ per OS and use `${VAR:-fallback}` and `~`, which covers today's `$CLAUDE_CONFIG_DIR`, the per-OS desktop data root and `$XDG_DATA_HOME`. A setting may also be a glob over a root (Claude's `Claude*` data folders); each match counts as a root, and the approval covers the pattern, not its current matches, so a new matching folder doesn't need re-approval. The host services read nothing outside the effective roots. Path settings are the user's own choices, so they are shown on the approval screen but are not part of the approved hash (§10).
- **Narrow roots.** `grants_read` (and `grants_write`) is either `true`, granting the whole path, or a list of subpaths, granting only those under it. First-party plugins use the narrowest list, since they are the template others copy: Claude's reader grants `sessions` and `projects` under `claude_dir` and `claude-code-sessions` and `local-agent-mode-sessions` under each `Claude*` data folder (`desktop.rs:103, 175-176`, `claude_code/mod.rs:391, 569`), never the whole folder, which holds browser cookies and, on Linux, `.credentials.json`.
- `open_files: true` asks the host to pass each matched process's open files to `live` (agy's lock check needs it).
- `processes` replaces `AGENT_NAMES`. Each entry is a process name, an executable name, or an argv pattern for agents whose process title is rewritten (Claude desktop's Electron argv today). As now, the host takes one first look at argv[0] (and the Linux executable) for every new process, cached by pid, start and name (`platform/mod.rs:150-200`), and tests names and argv patterns there; it reads full argv, executable and cwd, and passes anything to a plugin, only for processes that match that plugin's entries. `node` and `bun` stay on a fixed host list (§2), so a plugin never declares them to catch a retitled script and never sees every Node process.
- **Programs.** A plugin never spawns anything itself, and it can name only one program: `cli.program`, which the host runs for resume and for default summaries. The only other programs the host runs for a plugin are ones the user wrote (a summary template, below) and, for first-party plugins, a helper bundled with the app (`claude-open`, §7). A summary template is the argument list only (`summary.args`, with today's template rules from `summaries/template.rs`: no shell, no pipes or redirections, placeholders as whole words), and the host always puts the program first. Where the program lives is a user value, `plugins.<id>.program_path`, a sibling of `settings` and never inside it: it replaces `provider_paths`, and Open's write-back of a resolved path (`open/mod.rs:472-491`) goes there. Unset, the host finds `cli.program` with `open/find.rs`. `program_path` and `summary_template` are host-owned: a manifest can't declare them or give them defaults (the host rejects a manifest whose `settings` uses either name), the plugin never receives them, and changing them restarts nothing, as today `provider_inputs` leaves `provider_paths` and `summary_templates` out of the rebuild check (`engine/mod.rs:1943-1960`). So the only program a plugin's own files can name is `cli.program`, the one the approval screen shows.
- **User summary templates.** The manifest's `summary.args` (arguments only) is only the default; `summary_template` is a whole command line, a different format on purpose. A user can still set a whole template as `plugins.<id>.summary_template` (host-owned, above), with today's rules, including a wrapper as its first word (`open/tests.rs:596`); the migration moves each `summary_templates` entry there unchanged. An empty template turns summaries off for that plugin, as today. Like other settings, a user template is the user's choice and outside the plugin's approval.
- This stops a plugin from naming another program. It does not stop it from passing that agent arguments with their own effects (a config file, a hook), so approving a plugin means trusting it with its agent's flags; the approval screen says so.

### API

```ts
export default definePlugin({
  index(scan, cursor) { /* → { upserts, removals, cursor } */ },
  live(procs)         { /* → LiveSession[] */ },
  prose(id)           { /* → ProseEntry[] */ },
  resume(session)     { /* → { cwd, args }: arguments only */ },
  // optional, per capability:
  owner, archive, openNative, doctor,
});
```

These map onto today's `SessionProvider` trait (`providers/mod.rs:294-382`): `index_faults` becomes a `faults` list in the `index` result, which the engine logs as now (`engine/mod.rs:1585-1599`); `live_needs_procs` becomes `live_uses_procs`, which the plugin reports in its `initialize` result and again by notification when it changes (agy and opencode report whether their agent is installed, as `self.installed` does today, `agy/mod.rs:629`, `opencode/mod.rs:529`; Claude reports false). It is kept separate from `processes`, which Claude still needs for owner matching; `live_since` and `adopt_live_since` are open seams (§13). `resume` returns arguments only; the host runs them with the plugin's program, resolved by the existing `open/find.rs`.

The host lays each `live` session over the indexed row with the same `(provider, id)`, as `live_rows` does today, unless the live session says `overlay: false`: the indexed row is a different record that this process isn't running (Claude's `same_session`, a desktop record whose transcript was resumed as a CLI session, `claude_code/rows.rs:541-589`). Then the live session's own fields replace the row's and the record-only fields (archive state, desktop summary, `owner`) are cleared, as today. Only the plugin knows both sides, so it decides; P5's oracle fixtures cover the case.

### Protocol

**JSON-RPC 2.0 over newline-delimited stdio**, as MCP does (LSP uses the same JSON-RPC with Content-Length framing). Plugins call host services mid-request, so the channel is two-way; JSON-RPC already defines ids, errors and notifications, which plain JSON-lines would have to reinvent.

- `initialize` first: protocol version, host version, the plugin's settings, and the capabilities and inputs it actually provides. An incompatible version marks the plugin incompatible in Settings; it is not restarted in a loop.
- Within a major version, changes are additive only; unknown optional fields are ignored in production and rejected only by `switchyard plugin test`. Precedent: LSP 3.x and Terraform's plugin protocol v5/v6.
- Every request has a deadline and can be cancelled; payloads are bounded; errors are structured.
- The engine's per-provider isolation (backoff, panic catching, keeping the last good rows while a scan fails) carries over: a crashed or hung plugin is restarted with backoff and its last good rows stay.
- stdout carries the protocol only; stderr goes to the app log, capped.

### Host services

The host owns all OS work so plugins never reimplement it per OS:

- bounded, FIFO-safe file reads, directory listing and stat, checked against the effective roots, on a request channel separate from `index`;
- the process table, read at today's cadence (every 10 s, every 2 s while any running plugin reports `live_uses_procs`, and whenever the live id set changes; `engine/mod.rs:673, 1242`) and passed into `live`. Changing the enabled set clears the argv match cache (`FIRST_LOOKS`, `platform/mod.rs:163`), so a plugin enabled while its agent runs matches it at the next read. It holds the processes its `processes` match, with pid, ppid, start time, argv, executable (Claude's Linux owner check goes by it, `claude_code/owner.rs:98`), cwd and, with `open_files`, open files; plus pid, ppid, start time and executable for each of their ancestors, which an owner walk like Claude's needs. Reading argv only for matches keeps today's cost (about 1 ms against about 20 ms for everything);
- a pid lookup for pids the plugin names itself (Claude's reader takes them from `sessions/<pid>.json` and checks them with `is_alive` and `start_time`, `claude_code/live.rs:68-81`; the CLI process is not in `AGENT_NAMES`, and the owner walk starts there, `owner.rs:124-137`): whether the pid is running, its start identity, and pid, ppid, start time and executable up its ancestor chain (left out with `ancestors: false`, for a check that only needs the pid running, SY-44.12). Argv, cwd and open files of a process the plugin doesn't match never reach it. So a plugin can tell whether any pid is running and see its parent chain; the approval screen says exactly that;
- read-only SQLite, including the stat, copy, stat-again copy agy needs (`providers/agy/copy.rs`);
- two same-start checks, kept apart because they are different rules: `same_start(a, b)` compares two host reads exactly (ticks on Linux, epoch ms on macOS, `ProcStart.epoch_ms`; agy and opencode today), and `matches_recorded(pid, text)` compares an agent-written start (Claude's `procStart`: whole seconds within 2 s on macOS, exact ticks on Linux). Merging them would let agy accept a pid reused within 2 s, or fail every Claude live session on macOS;
- JSONL tail (`providers/prose_tail.rs`), with the same FIFO-safe opening (`providers/mod.rs:237 open_regular`);
- change notifications for the effective read roots, glob matches included (SY-44.11): the host watches them (FSEvents on macOS, inotify on Linux; a file root through its folder) and calls `index` only after a change under them, plus a fallback call every `index_fallback_secs` (60 s); `IndexContext.changed` lists the watched folders that changed (a read root, or a file root's folder; canonical; both of two nested roots), or is null when the host doesn't know (the first call, the fallback, a watch that failed), and `onRootsChanged` hears when a glob's matches come or go. A plugin whose roots can't be watched is called every 2 s as before;
- the plugin's settings.

Every service canonicalizes paths and refuses anything outside the plugin's effective read roots, symlinks included.

## 6. Data model

`Provider` becomes `ProviderId`, a string matching `^[a-z][a-z0-9_]{1,31}$`. Existing values (`claude_code`, `opencode`, `agy`) keep their spelling.

**Identity is `(provider, id)` everywhere.** API routes that act on a session (open, archive, meta, hold) take the provider as well as the id; `user_meta` refs for sessions become `provider:id`; UI state keys on the pair. The store migration rewrites each bare session ref to `provider:id` by joining on the indexed sessions. A ref that matches no session is kept and resolved on first lookup; a ref that matches sessions of several providers is copied to each, and `doctor` reports how many. The panel's localStorage pin cache is rekeyed on first load from the migrated server-side pin refs, which already name the provider, and from then on each entry stores its provider; a cache entry with no pin ref is dropped, as it makes no tile today (`ui/src/panel/model.ts:340-346`). A server pin ref the store migration left bare (no session had its id) gets a tile with no agent tag and no Open or Archive until a session with that id appears and resolves it; an ended pinned tile that resolves opens by `(provider, id)` as it opens by id today (`ui/src/panel/data.ts:310-313`, `api/mod.rs:505-517`). No tile is ever attributed to `claude_code` by default (`model.ts:563` today). Pins, holds, tags and notes survive the move.

`switchyard hold` takes `<provider>:<id>`; a bare id still works when exactly one session has it, and is refused with its own exit code when several do.

**Order.** The enum's derived order (Claude, opencode, agy) drives the row tie-break, map order and summary fallback today. The registry has an explicit order (first-party plugins first, in today's order, then the rest by id), used wherever the enum order was, so P1 changes no ordering.

**Per-session routing.** Capabilities say what a plugin can do; each row says what applies to that session, because today's behaviour differs per session within one plugin (a Claude CLI session resumes in a terminal, a desktop one opens natively, a cowork one can't be opened; only desktop sessions can be archived or go dormant). Each row carries `open_via` (`native`, `terminal` or `none`), `archivable` and `dormant_eligible`, set by the plugin and checked against its capabilities by the host. Open, Archive, the dormant query and the panel's Archive button branch on these, never on `kind`. Open refuses a row with `open_via: terminal` while it has a live status other than the expired `unknown` of an events session with no `proc` (§12), for every plugin, as it refuses a running Claude CLI session today (`open/mod.rs:208-214`): Switchyard can't bring that terminal forward, and a second resume would fork the session. An events session whose status expired to `unknown` with no `proc` to check is most likely a crash with a missed `ended`, so Open resumes it rather than refusing for 24 hours.

`Session` keeps its generic fields. The Claude-only fields become capability-gated generic fields: `instance` (capability `instances`), `account_id` (`accounts`), `kind` as a plugin-defined string, `archived` (`archive`), `dormant` (`dormant`), `needs_action_text`, `needs_user` and the desktop `summary` (`needs_action`), and `owner` as an opaque value the host hands back to the plugin's `openNative`. Anything else plugin-specific (`host_session_id`, `entrypoint`) goes in an `ext` map. The UI doesn't interpret it, but the manifest can label `ext` keys for the session drawer, so Claude's "Desktop ID" (`ui/src/views/SessionDrawer.tsx:102`) keeps showing. This is a new `snapshot.v2.json` and a ts-rs regeneration.

## 7. Capabilities

| Capability | Meaning | Today |
|---|---|---|
| `resume` | session resumes in a terminal with `cli.program` | all three |
| `native_open` | session opens in its own app: a deep link with a manifest-declared scheme (an agent's own scheme: `http`, `https`, `file`, `data`, `javascript`, `mailto`, `ftp`, `smb` and other generic or system schemes are rejected by the manifest check, and the host opens only links that start with a declared scheme, so Open can't send session text to a web page or launch a `.desktop` file; the scheme is shown on the approval screen and in the Plugins tab), or a helper bundled with the app that the manifest names and the host spawns (keeps macOS TCC attributing Apple Events to Switchyard, so `claude-open` keeps working); third-party plugins get deep links only | Claude desktop |
| `archive` | session can be archived. The plugin names the record file and the key; Rust performs the write, only inside the plugin's write roots: the manifest's `write` entries plus path settings marked `grants_write` (for Claude, `claude-code-sessions` and `local-agent-mode-sessions` under each data folder, so Code and Cowork records both stay archivable, `claude_code/mod.rs:613-617`), the same way read roots work (§5) | Claude desktop |
| `instances`, `accounts` | rows carry instance and account; the plugin supplies each instance's short tag and each account's short tag (today the panel strips "Claude" from the folder name, `instanceTag`, and takes the account id's first two characters, `accountTag`), and the manifest supplies the legend wording for both (today `describeTag` and `TAG_KINDS` call them Claude data) | Claude desktop |
| `dormant` | idle sessions without a process still count as present | Claude desktop |
| `needs_action` | rows carry the agent's own "needs you" wording | Claude desktop |
| `linked` | rows carry the session that started them (`parent_id`: a side session, proposal or fork; not a subagent), SY-45 | Claude desktop |
| `summaries` | the plugin's CLI can run a summary template | all three |

The UI and API key off these flags and the per-row fields (§6), never off a plugin id. A mutating action starts from a validated session identity; any path a plugin supplies for it must fall inside its approved roots.

## 8. Config

```json
{
  "summary_provider": "agy",
  "plugins": {
    "claude_code": { "enabled": true, "settings": { "claude_dir": "~/.claude" },
                     "program_path": "/opt/homebrew/bin/claude" },
    "agy":         { "enabled": true, "settings": {} }
  }
}
```

A first-party plugin with no `enabled` key is on, so an upgraded install sees the same agents as before without P1 writing anything; a third-party plugin with no key is off (§10).

`deny_unknown_fields` stays on the top level; each plugin's `settings` is validated against its manifest's schema instead. A change to one plugin's `settings` restarts that plugin only; other plugins and their indexed rows are untouched. The current fields (`claude_dir`, `agy_dir`, `opencode_dir`, `claude_data_dirs`, `claude_data_root`, `provider_paths`, `summary_templates`) migrate into plugin settings; `claude_data_dirs`, a list of folders, becomes the Claude plugin's `data_dirs`, a `paths` setting (§5), so every listed instance keeps its sessions. Legacy fields are detected by content: whenever the app loads a `config.json` with top-level legacy keys, it migrates them (whatever the store's state, so a deleted store doesn't strand them) and writes the file; the CLI, which may run first (`hold --self` from a hook), applies the same migration in memory and never writes the file. For installs with no `config.json`, the P1 store migration writes a marker row inside the migration's own transaction (no crash window between them); the app, seeing it, writes `summary_provider` (below) and clears it, and a repeat after a crash finds the key already set and changes nothing. The old file is kept as `config.json.pre-plugins`, the store copied to `store.db.pre-plugins` before its migration, and `doctor` reporting what moved. Every later phase that adds a store migration (P2's trust store, P7's events tables) takes the same kind of backup first (`store.db.pre-<phase>`). The backup is taken in `Store::open` (`store/mod.rs:289`), next to the store, because the CLI (`hold`, and `emit` from hooks in P7) can open and migrate the store before the app does. The store is in WAL mode (`store/mod.rs:303-308`), so a file copy could miss commits still in the WAL or come out torn while the old app writes. Instead, `Store::open` takes an exclusive lock file next to the store, re-reads the schema version, and only if this migration is still due and no backup of that name exists, writes the backup with SQLite's online backup API (a consistent snapshot, WAL included) to a temporary name, renames it into place, then migrates and releases the lock. A second opener (the app and a hook's CLI starting together) waits on the lock, finds the store migrated and takes no backup, so `store.db.pre-<phase>` is never overwritten with a migrated store.

`summary_provider` replaces `PREFERRED`. The order stays today's: `summary_provider` first, then the session's own plugin, then registry order. A plugin that is disabled, absent or (from P2) unapproved is skipped wherever it appears in that order, and its program never runs. `other_hint` (`summaries/mod.rs:592-603`) then says to set `summary_provider` to another plugin, or to clear the preferred plugin's `summary_template`. That config migration runs once on every install upgraded from before P1, detected by legacy keys in `config.json` or, with no file, by the store marker above (set only when the store migration moves a pre-P1 store, whichever of app and CLI opens it first) (many don't: the file is created only when the user opens it, `open/mod.rs:699`, or when Open writes back a program path, `open/mod.rs:489-491`). It sets `summary_provider` to `agy`, today's hard-coded choice, creating `config.json` if there is none, so nothing changes until the user edits it. A fresh install (store created at the current schema, so no marker) has no `summary_provider`, and a user who later deletes the key is never given it back; so its summaries use each session's own agent; that is a deliberate change for new users. `worktree_dirs` is new host config in P1. Its default is the union of the enabled manifests' `worktree_dirs` (the Claude plugin's is `[".claude/worktrees"]`), so the host itself names no agent folder after P6; replacing the rule hard-coded today (`rows.rs:75`, `ui/src/panel/model.ts:155`) and applied to every session's project as that rule is now.

Account labelling and classification stay host config: `instance_accounts`, `cli_account`, `account_class` and the project-classes file. Plugins report raw `instance` and `account_id`; the host sets `account` and the class after ingest, the same for every plugin.

## 9. UI and store

Tags, names and colours come from plugin metadata through the API; `PROVIDER_TAG`, `PROVIDER_NAMES`, the generated `Provider` union and the Dashboard copy stop being hard-coded. Wording that names Claude today (open hints, archive refusals, the drawer) comes from the plugin's name and its capabilities. The dormant query asks for rows that are `dormant_eligible` (§6) instead of `kind: 'code'`. Search facets and project counts come from the registry.

**Agent tag rule.** Today Claude tiles never get an agent tag. With no built-in agent, the rule becomes: when the counted sessions span more than one agent, every tile gets its agent's tag, Claude's (`CC`) included. This is a visible change, so P1 lists it for Arthur's check.

**Disabled plugins.** Disabling a plugin stops its reads and process matching and hides its sessions from the panel, the dashboard and search. Its stored rows and user meta are kept, never erased, and come back when it is enabled again; the Plugins tab shows how many sessions are hidden. Rows whose provider no installed plugin claims are treated the same way.

A new Settings tab, **Plugins**: each plugin with an enable toggle, its inputs and capabilities, and for a third-party plugin its exact read paths, processes and CLI program.

## 10. Trust

- First-party plugins are bundled with the app and labelled as reviewed.
- Third-party plugins live in `<config dir>/plugins/` and are off until enabled. Enabling one shows what it can read and run, and any deep-link schemes it opens, and says plainly that it can read your session transcripts.
- The approval is stored in the store, not the hand-edited config, with a hash of the approved permissions: the manifest's fixed `read` and `write` roots and its `grants_read` and `grants_write` setting names and subpath lists, `processes`, `cli.program`, `summary.args`, URL schemes, and every file in the plugin's folder. Values the user sets (paths, `program_path`, a summary template) are not hashed, so Open writing back a resolved program path never unloads a plugin. Plugins run with remote imports off and can't import from outside their folder, except the SDK: the host maps the specifier `switchyard:sdk` to the SDK bundled with the app (readable, never writable, and versioned with the protocol), so plugins don't vendor it and the shared parity helpers (§11) never drift per plugin. The folder plus the app's SDK is the whole of their code. A plugin whose hash changes is not loaded until approved again. Precedent: Obsidian's Restricted Mode.
- An events plugin's sessions are only as trustworthy as whatever can run `switchyard emit`, which includes hooks inside sandboxed agents once the user allows them to write the store (§12). Events can't choose a program or its arguments (§12 Merge), but they choose the cwd Open runs in, so an agent that plants its own project config there could have it loaded when the user clicks Open. Enabling an events plugin says so.
- `doctor` output and plugin logs never include session text.

## 11. Testing

`switchyard plugin test <dir>` is a conformance runner. It feeds the existing language-neutral fixtures to any plugin and compares its output: Claude `crates/core/tests/fixtures/claude/reader/*.json`, opencode `<case>.sql` / `<case>.expected.json`, agy's scenario directories. For the events input it replays recorded event streams and the merge cases (§12). The TS Claude port is also diffed against the ccsession oracle (`scripts/diff-ccsessiond.sh`). Strings shared with today's Python-parity code (`pyjson`, `pytext`: key order, `NaN`/`Infinity`, what counts as whitespace) get SDK helpers with their own tests.

## 12. Events input

### Event

```json
{ "v": 1, "provider": "example", "id": "…", "at": 1793030893000,
  "status": "busy", "waiting_for": null, "proc": { "pid": 4242, "start": "…" },
  "title": "…", "cwd": "/…", "prompt_at": 1793030890000, "resumable": true,
  "ttl_s": 600 }
```

| Field | Type | Required | Omitted | `null` |
|---|---|---|---|---|
| `v` | integer, `1` | yes | rejected | rejected |
| `provider` | string, a `ProviderId` | yes | rejected | rejected |
| `id` | string, 1 to 256 chars | yes | rejected | rejected |
| `at` | integer, epoch ms, at most 5 s ahead of the host clock | no | `emit` fills in its own clock | rejected |
| `status` | `busy`, `waiting`, `idle`, `error`, `unknown`, `ended` | no | keep | rejected |
| `waiting_for` | string, up to 500 chars | no | keep | clear |
| `proc` | set only by `emit --agent-parent` or `switchyard run`; a `proc` in the payload is rejected | no | keep | rejected |
| `title` | string, up to 500 chars | no | keep | clear (back to the cwd default) |
| `cwd` | string, absolute path | no | keep | rejected |
| `prompt_at` | integer, epoch ms, at most 5 s ahead of the host clock, clamped like `at` | no | keep | rejected |
| `resumable` | boolean | no | keep | clear (false) |
| `ttl_s` | integer, 1 to 86400 | no | the status default (below) | rejected |

`emit` runs on the same machine as the app, so `at` normally comes from `emit` itself. A supplied `at` more than 5 s ahead is rejected by `emit`, and the app clamps any `at` to the time it read the event, so a timestamp ahead of the clock can't hold a status past its TTL; a clock stepped back is handled by applying events in storage order (Merge, below). Omitting a field keeps what the session has; `null` clears it where clearing makes sense and is rejected elsewhere. A new `status` without `waiting_for` clears `waiting_for` unless the new status is `waiting`, so a stale question never outlives its turn. Unknown fields are ignored (`switchyard plugin test` rejects them); an event that breaks a rule above is rejected by `emit` with a nonzero exit and never stored. Were Claude's plugin to take events, its `StopFailure` hook would map to `error`. `proc` is never written by hand: `switchyard emit --agent-parent` walks up from its own parent to the nearest process matching the plugin's `processes` and records its pid with the host's own exact start identity (boot-relative ticks on Linux, `p_starttime` truncated to ms on macOS, the same `ProcStart` the host reads), compared later with the exact `same_start` check (§5). Switchyard writes both sides, so there is no tolerance window: a clock step never breaks the match and a reused pid is always caught.

### Transport

`switchyard emit` writes the event into an `events` table in the store, the way `switchyard hold` writes holds today: no socket, it works with the app closed, and the app picks events up on its existing `data_version` poll. The same limit applies as for `hold`: a hook running inside an agent's sandbox can't write the app's data dir, so the plugin's setup notes say to allow it. An event for a plugin whose manifest doesn't list `events` in `inputs` is rejected by `emit` (and ignored by the app if one is stored anyway), so a community hook snippet can't override a reader-only plugin such as Claude's. Events for a plugin that is installed but not enabled (switched off, or waiting for re-approval after an update, §10) are kept and applied when it is enabled, as §9 keeps a disabled plugin's rows; events for a provider no installed plugin claims are kept for 7 days, then dropped, and `doctor` reports both counts.

Applying an event updates an `event_sessions` table, one row per `(provider, id)` with the merged state (status and its watermark, `proc`, title, cwd, `created`, `last`, `last_prompt_at`, `resumable`), in the same transaction that marks the event applied; applied events are pruned only after that. `event_sessions` is the source of truth for events-only sessions: the engine loads it on start the way it scans a reader, so a session, its cwd and its history survive a restart, and search sync treats it as that plugin's full snapshot. Nothing prunes sessions today, readers' or otherwise, but an events-only plugin has no source to drop a row from, and `switchyard run` without `--id` makes a new session per run. So an ended row in `event_sessions` with no user meta (pin, hold, note, tag) is dropped after `event_retention_days` (host config, default 30), along with its search rows.

### Sessions from events

- The first event for a `(provider, id)` creates the session. It shows as a tile once it has a `status` and a `cwd`; until then it is held back. The title defaults to the cwd's last segment.
- `ended` ends it, as an ended CLI session ends today. `ended` is terminal: it never expires. A later event (stored after it, §12 Merge) for the same session, or a reader observing activity newer than the `ended` event (for a plugin with both inputs), brings it back.
- Without a reader, the host fills `created` (first event), `last` (latest event), `last_prompt_at` (from `prompt_at`) and the project (from `cwd`, with the usual project rule). Per-row routing defaults to `open_via: terminal` when the plugin has `resume` and the session is `resumable`, else `none`; `archivable` and `dormant_eligible` are false.
- `switchyard run <plugin> -- <agent argv>` is the wrapper for agents without hooks: it starts the agent as its child, emits `unknown` with the child's `proc` and its own cwd (or `--cwd`) at start, so the tile shows at once, and `ended` when it exits, and passes the exit status through. Status in between is `unknown` unless hooks add it; `run` never claims `busy` it can't see. The id comes from `--id` (the plugin's wrapper snippet passes the agent's own session id when the agent takes one on its command line); without it `run` makes a fresh UUID, each run is its own session, and it is not `resumable`, so `open_via` is `none`. With `--id`, `run` marks it `resumable` when the plugin has `resume`.

### Merge

- Field by field. Live fields (`status`, `waiting_for`, `proc`) follow the watermark below. Descriptive fields (`title`, `cwd`, `resumable`) belong to the reader when it reports a value; an event's value is used only while the reader has none, so a later reader `cwd` always wins and a stale event `cwd` never comes back. `prompt_at` takes the later of the two. Merge cases in `plugin test` cover each of these.
- Precedence uses a watermark: an event's status holds until a later event arrives (events apply in the order `emit` stored them, not by `at`, so a backward clock step can't make a later event look stale; `at` is used only against reader times and for the TTL), the reader observes a change the agent itself timestamped later than `at` (a `last_message` time from the agent's own data; a reader's `status_since` counts only when it comes from the agent's data, not when it is the time the reader first saw the status, as agy's is, `agy/mod.rs:569-615`, which resets on restart), or the event's process exits (`proc` no longer matches a running process).
- Every event-sourced live status (`busy`, `waiting`, `idle`, `error`) also expires: after `ttl_s` (default 600 s for `busy`, 30 minutes for `waiting`, `idle` and `error`) with no newer event, the status becomes `unknown`. The exception is `waiting` with a `proc` that is still running: an agent sends nothing while it waits for the user, so that status holds until a newer event, the reader seeing newer activity, or the process exiting, and an unanswered question stays in Needs-you and the tray count and the reader's status takes over if there is one. A hook that wants to hold a status longer sends it again with a new `at` (a heartbeat). So a missed `ended` never leaves a tile stuck, meaning showing a live status it no longer has: with or without a pid, it shows `unknown` after the TTL at most. Showing `unknown` until the session ends (below) is expected, not stuck.
- Ending: a session whose row is `dormant_eligible` is never ended by a missing process or by silence; it only loses the event's live status. Any other events session with a `proc` ends as soon as that process exits, as a CLI session does today. One with no `proc` can't be checked, so it ends after 24 hours with no event.
- An event equal to one already applied in every field, `at` included, is applied once (a retried hook). There is no dropping by `at`: storage order is the order.
- Events never carry arguments. An events-input plugin with `resume` declares `resume.args` in its manifest (approved and hashed, §10, with `{id}` as a whole-word placeholder), and an event only says the session is `resumable`. Open fills in the id, which must then match `[A-Za-z0-9._:-]+` and not start with `-`, and runs the plugin's program in the session's cwd, which must be an existing directory. Anything that can run `emit` can still choose that cwd, so §10 says so.
- Each row keeps its provenance (reader, events or both) for `doctor` and debugging.

## 13. Open questions

Raised in review and not yet decided:

- Whether heavy I/O stays in Rust as generic host services, notably a JSONL scan with field projection (`pyjson::loads_wanted`), so the Claude reader in TS doesn't `JSON.parse` 300 MB of tool output (`tests/claude_index_speed.rs`).
- Seams the API must carry: the live id set for `Scan::Live` (fast `prime()`), `last_prompt_at` (`#[serde(skip)]` today; SY-42 needs it), non-blocking prose for the drawer and summaries, `live_since` across restarts, and shared rules (`summary_dir` filtering, `project_of`, clipping) moving into the engine.
- `switchyard hold --self` for non-Claude agents (it walks to the nearest Claude session file today). This must be decided in P2, because P6 removes every provider-specific branch from the CLI.
- Which runtime shape P0 picks, and the bundle size it costs.
- Whether `switchyard emit` also accepts a Claude Code hook payload on stdin as is (`session_id`, `hook_event_name`, `cwd`, `transcript_path`; §4), mapping hook events to statuses, for a plugin with the events input whose agent uses Claude's hook format. Hook setups people already have would then work without a translation script. It changes nothing for Claude itself, whose plugin is reader-only (§12 Transport). Decide in P7, with whether event status names line up with A2A's task states (`working`, `input-required`, `completed`, `failed`).

## 14. Phases

Each phase ships on its own; nothing regresses.

| Phase | Work | Exit |
|---|---|---|
| P0 | Runtime spike | Idle CPU and RSS of both shapes on macOS against a new idle budget (Linux deferred to SY-44.9, Arthur 2026-10-30): engine plus runtime together within 2% of a core, with the engine alone at 1.0 to 1.4% today. The spec has no engine budget; its 3% (Mac) and 5% (Latitude) are per-skin targets with animations on (spec §12, SY-10), a separate budget this one doesn't spend. P0 logs the 2% in spec §12 as a default for Arthur to change; cold start, bundle size, the Claude speed corpus through a TS reader with `live` within 100 ms of its tick and `prose` within 500 ms while it runs (§5), and whether per-Worker permissions need an unstable flag. A shape is picked and logged in spec §12. If neither shape fits the budget, the work stops and Arthur decides between another runtime (§5 alternatives) and keeping readers in Rust. |
| P1 | Open the registry in Rust: `summary_provider`, string ids, `(provider, id)` identity, explicit registry order, capabilities, plugin metadata, enable/disable in config, UI and copy from metadata, Archive and Open routed by capability, config migration. `worktree_dirs`. Rust providers adapted behind it. | Old snapshots, stores and `config.json` load, and pins, holds and notes survive the identity migration; rows of a disabled or unknown provider are kept and hidden; disabling a provider stops its reads and process matching; no exhaustive provider tables left in the UI; Open, Archive and the dormant query branch on per-row fields, not `kind`; `hold` takes `provider:id`; a fixture with two plugins reporting the same id keeps their rows, meta, live status and Open apart in the API and every UI view; row and summary-fallback order unchanged; the process-table cadence unchanged for each set of enabled plugins; a pre-P1 install upgraded through a CLI command first still gets `summary_provider: agy`, and `hold --self` works against a legacy `config.json`; the app and the CLI opening a pre-P1 store at once leave one good `store.db.pre-plugins`; every `claude_data_dirs` folder keeps its sessions; first-party plugins stay on with no `enabled` key; all current tests pass. Visible changes: the agent tag rule (§9), and wording that now comes from plugin metadata (for Claude sessions it reads the same); both listed in SY-12 for Arthur's check. Rollback: the release before P1 rejects the migrated config (top-level `deny_unknown_fields`) and refuses the newer store, so rollback means restoring `store.db.pre-plugins` and either restoring `config.json.pre-plugins` or, where the install had no `config.json` before P1 (so no backup), deleting the one P1 created; pins, holds and notes made after the migration are lost. The release notes say so. |
| P2 | Plugin host, protocol, host services, TS SDK, `switchyard plugin test`, shadow mode (a plugin reader runs next to a Rust provider for the same agent; its output is never shown or stored, and `switchyard plugin shadow` reports differences by `(provider, id)` and field, as counts), Plugins tab, trust store; decide `hold --self` (§13) | A crashed or hung test plugin keeps live updates flowing and its last good rows; reads outside the effective roots, symlink escapes included, are refused; resume and default summaries run only `cli.program`, and a plugin can't make the host run anything else; a third-party plugin is off until approved and not loaded after its permission hash changes (folder contents included), and a written-back `program_path` doesn't unload it; shadow mode reports differences on a fixture pair built to differ; an incompatible protocol version marks the plugin incompatible with no restart loop; `plugin test` reports differences against a fixture directory; how `hold --self` finds a non-Claude session is decided and logged in spec §12; user summary templates, a wrapper as the first word included, keep working; `live` gets only matched processes and their ancestors, plus pid lookups for pids the plugin names (§5); both same-start checks live in the host with today's tests; a third-party plugin reusing a first-party id, or two sharing one, is shown as a conflict and not loaded; a retitled `node` script is still found without any plugin declaring `node`; a manifest declaring a generic or system deep-link scheme is rejected; a live session with `overlay: false` replaces its indexed row's fields. Rollback: the store backup `store.db.pre-p2`, restored by hand; approvals, pins, holds, notes, tags and summaries made since are lost, and the release notes say so. |
| P3 | agy in TS, shadowing the Rust reader, which stays authoritative and the only store writer | Every agy fixture passes, the argv classifier cases included; the shadow diff is clean over 3 days of normal use on a real machine with at least 20 agy sessions indexed (counts only reported); idle CPU within P0's budget. |
| P4 | opencode in TS, shadowing the Rust reader, which stays authoritative and the only store writer | Same as P3, for opencode. |
| P5 | Claude Code in TS, shadowing Rust, which stays authoritative and the only writer | Parity on every oracle fixture, a clean `diff-ccsessiond.sh`, a clean shadow diff over a 7-day soak of normal use on the Mac with at least 200 Claude sessions indexed, desktop and CLI both, no store writes from the TS reader, and speed and CPU within P0's budget. |
| P6 | Delete the Rust providers | Every capability (archive, native open, prose, summaries, resume, instance and account routing) served by plugins; no provider-specific branches left in `crates/core`, `crates/cli`, `app` or `ui`, except the one-time legacy config migration from P1 (removed in a later release) the build step that bundles first-party assets such as `claude-open`, and the generic reply formats (§2), which any plugin can pick. P6 adds no store migration, so rollback is the P5 release, which has both readers, run against the P6 store and config with its Rust readers authoritative; tested once before P6 ships. |
| P7 | Events input: `switchyard emit`, `switchyard run`, the events table, the merge | Rollback as for P1: the migration adding the events tables takes a store backup (`store.db.pre-p7`), and restoring it loses user meta made since. Events emitted while the app is closed apply when it starts; an events-only session keeps its cwd, title and status across an app restart; events for a disabled plugin apply when it is enabled again; an `at` from a skewed clock can't hold a status past its TTL; events breaking the schema (§12), setting `proc`, or for a plugin without the events input are rejected by `emit`; events apply in storage order across a backward clock step; a `switchyard run` session shows at start; `switchyard run` reports an agent's start and exit; recorded event streams and the merge cases pass in `plugin test`; a missed `ended` never leaves a tile showing a live status past its TTL, with or without a pid; a reader-backed `dormant_eligible` row survives its process exiting; a reused pid doesn't revive a session; an events-only plugin starts no TS runtime; events carry no arguments, and Open on an events session runs only the manifest's `resume.args` with a validated id; `switchyard run` shows `unknown`, not `busy`, without hooks; ended events rows with no user meta drop after `event_retention_days`; a `waiting` status with a running `proc` outlasts its TTL. |

P6 runs in two steps (Arthur, 2026-11-06; spec §12). The swap (SY-44.7.2) makes each first-party plugin its agent's reader, serving its rows and writing the store, with its capabilities served by the plugin by default, and keeps the Rust reader beside it for one release as its shadow (`plugins::paired`, `plugins::shadow_pair`), so `switchyard doctor` still counts differences, now with the Rust reader as the shadow. `plugins.<id>.reader: "rust"` is the rollback within that release: the Rust reader reads again and the plugin shadows it, as in P3 to P5. Once the reversed shadow reads clean in everyday use (SY-44.13), the deletion above (SY-44.7) removes the Rust readers, and the rollback becomes the P5-or-later release with both readers, as the table says.
