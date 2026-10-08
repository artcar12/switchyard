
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

## Project rules (Arthur's, in force for every session)

- **Work on your own; ask only when you truly cannot proceed.** A question is justified only when the answer changes what gets built and nothing in the spec, tickets, reviews or reference code settles it. Not justified: confirmations, "shall I proceed", choices with a sensible default (pick it, note it in the report), progress reports. Defer justified questions: write them down, keep working on everything that doesn't depend on them, batch them into one message when unblocked work runs out.
- Phases follow one another on their own. What pauses work between phases is the **Arthur check** in spec §5 (something only he can verify), not a permission request: run the automated gates, hand him the shortest possible check, keep working on whatever the next phase allows. Where the spec says "no phase starts without Arthur's go", read it this way.
- **Push `main` after each completed step** (Arthur's standing OK, 2026-10-07). Subagents still never push; the parent pushes after integrating and committing.
- The repo may go public later: no employer names, work ticket IDs or internal URLs in code, commits, fixtures or reports. Fixtures get scrubbed. Keep the noreply git email.
- **Never change TCC, Automation or any security setting.** Observe consent prompts; never click through them or edit the database. Record the prompt text and stop.
- Spike code is throwaway, under `spikes/<id>/`; nothing from `spikes/` is kept by default. Results go to `spikes/REPORT.md`, one section per item, measurements over prose (CPU over 60 s, crate versions, exact commands, prompt wording verbatim).
- Arthur's verification time is the bottleneck. Keep his checks to those listed in spec §5, short, and say exactly what to look at.
- Backlog lifecycle through the CLI only (read the matching `backlog instructions` guide first). Never edit `backlog/` markdown by hand.
- Commit messages end with the session's own `Co-Authored-By` line.

## How to work

**Favour subagents for parallel work.** Independent items each run in their own subagent with its own worktree, one ticket per agent, each writing only to its own directory and report section. The parent integrates, resolves overlap, and owns the commits. Subagents never push. Give each agent the ticket text, the relevant spec rows, the rules above and the reference paths, not guesses about the answer.

**Code review by a fresh-context subagent, with a prompt that doesn't lead.** For anything beyond trivial, spawn a new agent (not one that did the work) and give it only the paths or diff, the acceptance criteria, and the instruction to find defects ranked by severity, each with a concrete failure scenario, saying plainly if it finds none. Don't tell it what you think is right, what you checked, or what worries you; ask "what is wrong with this", not "confirm X works". Load-bearing results get two independent reviews, compared. Verify each finding yourself before acting on it.

**Report findings, not narration.** Lead with the result. Blockers, decisions for Arthur, and unrequested changes always stay in.
