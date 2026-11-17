
<!-- BACKLOG.MD GUIDELINES START -->
<!-- backlog.md-instructions-version: 1.51.0 -->
<CRITICAL_INSTRUCTION>

## Backlog.md Workflow

This project uses Backlog.md for task and project management.

**At the beginning of each conversation in this project, run `backlog instructions overview` before answering or taking action. Re-read it only if you have not read it yet in the current conversation.**

Use the overview to decide whether to search, read, create, or update Backlog tasks.

Before task lifecycle actions, read the matching detailed guide:
- `backlog instructions task-creation` before creating or splitting tasks
- `backlog instructions task-execution` before planning, changing status or assignee, adding a plan or implementation notes, or implementing task work
- `backlog instructions task-finalization` before checking acceptance criteria, writing final summaries, or moving tasks to terminal statuses

Use `backlog <command> --help` before running unfamiliar commands. Help shows options, fields, and examples.

Do not edit Backlog task, draft, document, decision, or milestone markdown files directly. Use the `backlog` CLI so metadata, relationships, and history stay consistent.

</CRITICAL_INSTRUCTION>
<!-- BACKLOG.MD GUIDELINES END -->

<!-- working-standard START -->
## Working method

Arthur's `working-standard` skill applies to every session in this project. It's manual-only, so read `~/.claude/skills/working-standard/SKILL.md` at session start (and `references/lifecycle.md` for phase work) unless he has run `/working-standard`.

Where the skill and Claude Code's built-in defaults disagree (saving a rule or feedback to memory, asking before a commit or push, confirmation questions), the skill wins: reread its Records, Project class or Autonomy section before doing any of those.
<!-- working-standard END -->

## Project rules

Switchyard: one desktop app (Tauri 2, Rust core, TypeScript UI, TypeScript provider plugins on a bundled Deno) showing every coding-agent session on the machine. Spec: Backlog doc-1; "spec §N" in code comments and tickets means doc-1. Provider plugins design: doc-2 ("plugin design §N"). Release notes stay in `docs/release-notes.md`.

- doc-1 §5 lists the Arthur checks per phase. doc-1 §12 is the dated change log: each decision gets a `backlog decision` (the why) plus a one-line §12 entry naming it; defaults go in §12 marked "default (change if wrong)" (decision-1).
- SY-12 is the running list of pending Arthur checks and fine-tuning items.
- Spikes: `spikes/<id>/`, results in `spikes/REPORT.md`.
- The Latitude (other machine) gets its instructions in the ticket (plan or notes), pushed to `main`, never as chat paste-ins: Arthur tells its session "git pull, do SY-n". It never commits to `main` and never edits tickets; it hands results back on a `latitude-*` branch (a new name for each run) for the Mac session to review, merge and record on the ticket.
- Each worktree builds in its own `./target`. Never share `CARGO_TARGET_DIR` between worktrees: cargo can treat another worktree's build as fresh, so tests and ts-rs exports run that worktree's code. Re-run the gate on main's own target after a merge.
- CPU benchmarks: dev sessions don't measure. Leave idle-CPU ACs unchecked with the exact command and cases in the ticket notes, and collect the deferred measurements into one night run. Measure Switchyard's own processes (app plus Deno host) over 60 s with the panel hidden; the work Mac always runs Jamf and managed agents, so record load only as context and never gate on it. Arthur offers a VM if a fully isolated benchmark is ever really needed.

Gate (all must pass before a merge; Node 24, per `engines`). CI runs it on the self-hosted Mac and on Ubuntu 24.04, but the Ubuntu job skips the Deno steps and doesn't require Deno, so a green Ubuntu run doesn't prove the plugin tests pass on Linux:

```bash
(cd ui && npm ci && npm run build && npm test)
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --workspace --locked
scripts/fetch-deno.sh && scripts/deno-check.sh
SWITCHYARD_REQUIRE_DENO=1 cargo test --workspace --locked
cargo test -p switchyard-core --locked export_bindings && test -z "$(git status --porcelain -- ui/src/types/generated)"   # fails on uncommitted generated types: commit them
```

CI also builds the claude-open sidecar (`scripts/build-claude-open.sh`, macOS) and the release bundle (`npm ci && npm run tauri build`); run those too when a change touches `app/`, `scripts/` or bundling.
