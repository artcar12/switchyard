# S2: your run (about 10 minutes)

Everything is built and signed already. The script tells you what to do at each step and logs your
answers; you only create two throwaway sessions, screenshot a dialog, and click one button.

## Before you start

- Run it from **Terminal.app** (or your usual terminal), **not** from a terminal inside Claude: step 5
  measures who macOS asks when `tauri dev` runs from a terminal, and inside Claude the answer is
  meaningless (Claude is allowed to talk to itself).
- Both **Claude Work** and **Claude Personal** must be open (the script checks and waits).

## Run

```
~/Projects/switchyard/.claude/worktrees/agent-ab5c302efcacf1d3b/spikes/s2-tcc-consent/run-arthur.sh
```

Run it from that worktree: the signed builds, the identity and the tools are gitignored, so they exist only
there. From any other copy the script first runs `./build-all.sh` (about 20 minutes, new identity).

## What it will ask

1. **Instances**: opens nothing; if one isn't running, open it from `~/Applications` and press Enter.
2. **Throwaway sessions**: in each Claude window: **Code** tab > **New session** > type the text it shows >
   Enter. Then click any **other** session in each window (so you can see the open switch back). Enter.
3. **Build A, first open.** A dialog should appear ("... wants access to control ...").
   - Screenshot it: **Cmd-Shift-4**, then **Space**, then click the dialog. Wait for the thumbnail.
   - Click **Allow** (may be labelled **OK**).
   - Answer the questions (did it appear, which app it named, did the right window come forward).
   - The personal open follows; it should not ask again.
4. **Build B (rebuild, same identity).** Click another session in each window first. Expect **no**
   dialog. If one appears, screenshot it and click **Allow**.
5. **`tauri dev` (unsigned).** Compiles for a minute the first time, then opens the work throwaway.
   If a dialog appears: screenshot it, then click **Don't Allow** if it names your terminal app,
   **Allow** if it names Switchyard S2.
6. **Fallback**: only runs if step 3 named something other than Switchyard S2 or step 4 asked again.
   Screenshot the dialog, click **Allow**.

At the end it prints the results folder. Tell the agent **"S2 run done"**. Archive the two throwaway
sessions whenever you like. The run leaves entries under System Settings > Privacy & Security >
Automation ("Switchyard S2", maybe "claude-open" or your terminal); remove them there if you want.

If something goes wrong, Ctrl-C is safe; re-running starts a new results folder (but a dialog you
already answered won't appear again, and the script shows that as "allowed"/"denied" in its probe line).
