## R2: Claude desktop on Linux (SY-6). Status: results pending (Latitude run)

**Built:** `collect.py` (stdlib only, uploads nothing, scrubs its output). It collects:
- the `~/.config/Claude` layout and JSON key sets (no values or prompts);
- records at any depth, with the depth reported;
- the `~/.claude/sessions` live-file fields;
- `ps -ef --forest` limited to Claude lines, with args scrubbed;
- the `claude://` handler (xdg-mime, gio, `.desktop` `Exec=`).

`collect.py deeplink` sends `claude://claude.ai/epitaxy/<hostSessionId>` with `xdg-open`, detached (stdio to /dev/null, own session), and records:
- the opener's exit code;
- running / cold / unclear, decided at send time and waiting out a shutdown;
- main-process counts;
- the `lastFocusedAt` change and how long it took;
- Arthur's answer.

Each run gets a timestamped file. Reviewed output goes into the tracked `linux-snapshot/`. The comparison checklist is `COMPARE.md`, with the Mac column filled in from ccsession and checked against `mac-baseline/` (193/93/2 records, all at depth 2). A Docker smoke test against a fake install passes. It includes a gio-style opener that leaves a child holding its stdio: the deep-link step finishes in about 2 s, against a 20 s hang before the fix.

**Mac findings made along the way** (input to the phase 2 port, not Linux differences):
- `postTurnSummary` has `needs_action`; ccsession reads `needs_user`, which no current record has (drift in ccsession).
- New `<pid>.<64hex>.key` files sit beside desktop live files (0600, 108 B; contents not read).
- Live files have new fields: `name`, `nameSource`, `nameSince`, `messagingSocketPath`, `peerFeatures`, `peerProtocol`, `pidDomain`, `version`, `updatedAt`, `bridgeSessionId`.
- An `archived-sessions.idx` file sits beside the records.
- 15 live files (entrypoint `claude-desktop` ×14, `sdk-cli` ×1); `procStart` matches `ps` 15/15. The owner chain is bundled `claude` → `Helpers/disclaimer` → `MacOS/Claude`.

| AC | Result |
|---|---|
| 1. Linux layout, every difference from the Mac format | PENDING: `linux-snapshot/summary.md` (data dirs, records incl. depth, live files) and the `keys.txt` diff against `mac-baseline/keys.txt` (COMPARE A–C) |
| 2. claude:// deep links route to the running app, exact command | PENDING: `linux-snapshot/deeplink-running-xdg-*.md`, `deeplink-cold-xdg-*.md`. Command: `xdg-open "claude://claude.ai/epitaxy/<HOST-SESSION-ID>"`. If routing fails, the fallback is terminal resume (R3) |
| 3. `ps -ef --forest` snapshot saved | PENDING: `linux-snapshot/ps-ef-forest.txt` |

Files: `spikes/r2-linux-desktop/` `collect.py`, `COMPARE.md`, `LATITUDE.md`, `mac-baseline/`, `test/`.
