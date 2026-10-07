## R2: Claude desktop on Linux (SY-6). Status: results pending (Latitude run)

**Built:** `collect.py` (stdlib only, uploads nothing, scrubs its output): the `~/.config/Claude` layout and JSON key sets (no values or prompts), `~/.claude/sessions` live-file fields, `ps -ef --forest` limited to Claude lines with args scrubbed, and the `claude://` handler (xdg-mime, gio, `.desktop` `Exec=`). `collect.py deeplink` sends `claude://claude.ai/epitaxy/<hostSessionId>` with `xdg-open` or `gio open` and records exit code, main-process counts before/after, the `lastFocusedAt` change, and Arthur's answer. Comparison checklist: `COMPARE.md`, Mac column pre-filled from ccsession and HISTORY §6, checked against `mac-baseline/`. Linux smoke test against a fake install (Docker) passes.

**Mac findings along the way** (input to the phase 2 port, not Linux differences):
- `postTurnSummary` now has `needs_action`; ccsession reads `needs_user`, which no current record has (drift in ccsession).
- New `<pid>.<64hex>.key` files beside desktop live files (mode 0600, 108 B; not read).
- New live-file fields: `name`, `nameSource`, `nameSince`, `messagingSocketPath`, `peerFeatures`, `peerProtocol`, `pidDomain`, `version`, `updatedAt`, `bridgeSessionId`.
- An `archived-sessions.idx` file beside the records.
- Mac baseline: 286 records across both data dirs; 15 live files (entrypoint `claude-desktop` ×14, `sdk-cli` ×1); `procStart` matches `ps` 15/15; owner chain bundled `claude` → `Helpers/disclaimer` → `MacOS/Claude`.

| AC | Result |
|---|---|
| 1. Linux layout, every difference from the Mac format | PENDING (`out-linux/summary.md`, `keys.txt` vs `mac-baseline/keys.txt`) |
| 2. claude:// deep links route to the running app, exact command | PENDING (`deeplink-running-xdg.md`, `-gio.md`, `deeplink-cold-xdg.md`); if not, fallback is terminal resume (R3) |
| 3. `ps -ef --forest` snapshot saved | PENDING (`out-linux/ps-ef-forest.txt`) |
