# S2: your run (about 10 minutes)

Everything is built and signed already. The script tells you what to do at each step and logs your answers.
You create two throwaway sessions, copy each dialog's text while it's on screen, and click one button.

## Before you start

- Run it from **Terminal.app** (or your usual terminal), **not** from a terminal inside Claude. The script
  refuses to run inside Claude: step 5 measures who macOS asks when `tauri dev` runs from a terminal.
- Have **Claude Work** and **Claude Personal** open (the script checks and waits).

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
   - Click back into the terminal and press Enter.
   - It shows the two sessions it found (title, which instance, pid). Answer **y** only if they're the two you just
     made. The first open is one-shot (macOS asks only once), so this check matters.
3. **Build A.** When it says *"A dialog should be on screen. Don't click it yet"*:
   - Answer **y** to "Is a dialog showing?". If it hasn't appeared yet, answer **n** and it asks again a few
     seconds later.
   - Type the dialog's text when asked, exactly: the bold first line, the text under it, the button labels.
   - Then click the button it names (**Allow**).
   - After each open it asks whether the Claude window **came to the front**. It reads which instance the link
     went to from claude-open's output, so you don't have to judge that.
4. **Build B** (rebuilt, same identity): expect no dialog, just the front-window questions.
5. **`tauri dev`.**
   - Compiles for a minute, then shows which process macOS holds responsible and whether it would ask.
   - If a dialog appears, copy it the same way.
   - Click **Allow** only if it names Switchyard S2 (or switchyard-s2). For anything else (your terminal app,
     node, sh, ...) click **Don't Allow**.
6. **Fallback.** Runs only if any of these is true: step 3 showed no dialog, or step 3's dialog title doesn't
   contain "Switchyard", or build B showed a dialog. `FORCE_FALLBACK=1 ./run-arthur.sh` forces it. Each
   fallback open asks about its own dialog, the same way. Click **Allow**.

At the end it prints the results folder. Tell the agent **"S2 run done"**. Archive the two throwaway
sessions whenever you like.

## Notes

- **Automation entries.** The run adds a **Switchyard S2** entry under System Settings > Privacy & Security >
  Automation. You can remove that one there later.
  - It may also add an entry for your terminal (if you clicked Don't Allow).
  - The fallback adds an entry the dialog may call **claude-open**. **Leave any "claude-open" entry alone:**
    Session Tiles' own claude-open (used by ccsessiond) shows under the same name, and the two can't be told
    apart there.
- **Ctrl-C.**
  - Stops the script, but not an open that is waiting on a dialog. Answer the dialog anyway; the app exits after.
  - A re-run starts a new results folder.
  - A dialog you already answered **will not appear again**, so the first-prompt observation for that step
    is lost. The re-run's probe line shows "allowed" or "denied" instead.
  - If you Ctrl-C before answering step 3's dialog, it's best to answer it, note the wording by hand, and tell
    the agent.
