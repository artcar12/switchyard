# S2: your run (about 10 minutes)

Everything is built and signed already. The script tells you what to do at each step and logs your answers.
You create two throwaway sessions, capture each dialog while it's still on screen, and click one button.

## Before you start

- Run it from **Terminal.app** (or your usual terminal), **not** from a terminal inside Claude. The script
  refuses to run inside Claude: step 5 measures who macOS asks when `tauri dev` runs from a terminal.
- Have **Claude Work** and **Claude Personal** open (the script checks and waits).
- The script puts the results folder path on your clipboard before each open, for saving screenshots.

## Run

```
~/Projects/switchyard/.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/run-arthur.sh
```

Run it from that worktree. The signed builds, the identity and the tools are gitignored, so they exist only
there. From any other copy, the script first runs `./build-all.sh` (about 20 minutes, with a new identity).

## What it will ask

1. **Instances.** If one isn't running, open it from `~/Applications` and press Enter.
2. **Throwaway sessions.**
   - In each Claude window: **Code** tab > **New session** > type the text it shows > Enter.
   - Then click any **other** session in each window, so the throwaway is no longer showing.
   - It shows the two sessions it found (title, instance, pid). Answer **y** only if they're the two you just
     made. The first open is one-shot (macOS asks only once), so this check matters.
3. **Build A.** Before each open it reminds you what to do if a dialog appears. If one appears:
   1. **Don't click it yet.**
   2. Press **Cmd-Shift-3**. The screenshot opens in Preview: **Cmd-S**, **Cmd-Shift-G**, **Cmd-V**, **Enter**,
      **Save**.
   3. Back in the terminal, answer **y** to "Is a dialog showing now?". Type the bold line, the text under it,
      and the button labels.
   4. Click the button it names (**Allow**).

   If the open finished before you could answer, it asks whether a dialog appeared anyway. Type it from memory,
   and it is logged as from memory.

   After each open, one answer: **f** = the throwaway is showing and that window is in front, **s** = showing
   but not in front, **n** = not showing. Which instance and pid the link went to is checked from claude-open's
   output.
4. **Build B** (rebuilt, same identity). Click another session in each window, press Enter. Expect no dialog.
5. **`tauri dev`.**
   - Compiles for a minute, then shows which process macOS holds responsible and whether it's already
     allowed, undecided (expect a dialog), or denied.
   - Click another session in Claude Work, press Enter.
   - If a dialog appears, capture it the same way. Click **Allow** only if it names Switchyard S2 (or
     switchyard-s2). For anything else (your terminal app, node, sh, ...) click **Don't Allow**.
6. **Fallback.** It runs if any of these holds:
   - Switchyard S2's consent was still undecided before step 3's open, and step 3 showed no dialog or a
     dialog whose title doesn't contain "Switchyard".
   - Build B showed a dialog.
   - You ran it as `FORCE_FALLBACK=1 ./run-arthur.sh`.

   It does not run just because a re-run's step 3 showed nothing (consent was already decided). When it runs:
   click another session in each window, press Enter, and capture any dialog the same way. It may name
   **"Switchyard S2 Open"**. Click **Allow**.

At the end it prints the results folder. Tell the agent **"S2 run done"**. Archive the two throwaway
sessions whenever you like.

## Notes

- **Automation entries.** The run adds a **Switchyard S2** entry under System Settings > Privacy & Security >
  Automation, and may add **Switchyard S2 Open** (fallback) and your terminal (if you clicked Don't Allow).
  You can remove those later.
  - **Leave any plain "claude-open" entry alone.** That one is Session Tiles' (used by ccsessiond). The spike's
    sidecar is built with its own bundle id and name, so it can't be that entry.
- **Ctrl-C.**
  - Stops the script, but not an open that's waiting on a dialog. Answer the dialog anyway; the app exits after.
  - A re-run starts a new results folder.
  - A dialog you already answered **won't appear again**, so the first-prompt observation for that step is lost.
    The re-run shows the consent state before each open instead.
  - If you Ctrl-C before answering step 3's dialog, it's best to answer it, note the wording by hand, and tell
    the agent.
