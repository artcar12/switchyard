# R2 on the Latitude (about 10 min)

Needs: Claude desktop beta installed and signed in, `python3` (stock on 24.04). Nothing is uploaded.

1. In the Claude desktop app, open two Code sessions (any throwaway repo). Leave one idle; send the other a prompt that takes a while (e.g. "count to 200 slowly with a shell loop") so it's busy.
2. Collect, with the app running:
   ```
   cd ~/Projects/switchyard/spikes/r2-linux-desktop
   python3 collect.py                       # add --scrub word1,word2 to redact names of your own
   ```
3. Deep link, app running (it lists recent sessions by title on screen only; pick one that is NOT in front):
   ```
   python3 collect.py deeplink
   python3 collect.py deeplink --opener gio
   ```
   Look: does Claude come to the front showing that session? Answer the prompt.
4. Deep link, app not running: quit Claude completely (tray icon → Quit; check `pgrep -af -i claude` shows no desktop process), then:
   ```
   python3 collect.py deeplink
   ```
   Look: does it start and open that session, or only start?
5. Review `out-linux/` (summary.md, keys.txt, ps-tree.txt, ps-ef-forest.txt, deeplink-*.md). The script's self-check prints any username, hostname, email or UUID it finds; delete anything you don't want committed. Then hand `out-linux/` back.

What answers the ticket: `summary.md` "Live files" (entrypoint), "Desktop records" (match counts), "Processes" (owner chain), "claude:// handler"; `deeplink-*.md` (routing, exact command); `ps-ef-forest.txt` (AC 3). Comparison checklist: `COMPARE.md`.
