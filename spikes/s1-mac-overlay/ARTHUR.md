# S1: Arthur's checks (about 3 minutes, plus 10 unattended if the CPU suite still needs running)

Run from the switchyard repo root. The first launch compiles (a few minutes); later ones start in seconds.
Nothing here needs a permission prompt. If one appears anyway, don't approve it: note its wording and stop.

## 1. Panel behaviour (acceptance criterion 1)

1. In a terminal: `spikes/s1-mac-overlay/run.sh djdeck`
   A small DJ Deck panel appears in the top-right corner. The menu bar keeps your terminal app's name.
2. Click a Finder window so the menu bar says "Finder".
3. Click one of the coloured tiles in the panel. The menu bar must still say "Finder"
   (the panel's app has no menu of its own; if the menu bar goes blank or changes, that's a fail).
4. Drag the Finder window over the panel: the panel stays on top.
5. Switch to another Space (Ctrl+→ or a three-finger swipe), look for the panel in the top-right, then switch back.
   Optional: put any app in full screen (green button) and check the panel shows over it.
6. Optional, looks: with the panel clicked, press `s` to cycle DJ Deck → Starship → both → blank.
   Compare with SessionTiles' skins; the blinks, level meters and LED chase should look the same.
7. `spikes/s1-mac-overlay/run.sh stop` then `spikes/s1-mac-overlay/run.sh verdict`
   It prints the logged events and `VERDICT: PASS`, or the FAIL/CHECK line that failed.
   The log records app activation, key-window changes and Space switches as they happen, so you
   don't have to judge focus by eye.

## 2. CPU suite (completes the S1 CPU table: Starship with the fixed LED chase, SessionTiles baseline)

`spikes/s1-mac-overlay/measure-all.sh` (about 10 minutes). Leave the screen unlocked and the top-right
corner uncovered; a panel appears and quits for each row. Results go to
`spikes/s1-mac-overlay/target/measure-all.txt`; paste that file back to the session.
