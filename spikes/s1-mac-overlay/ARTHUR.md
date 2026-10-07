# S1: Arthur's checks

Run from the switchyard repo root. The first run compiles (a few minutes). Nothing here should raise a
permission prompt; if one appears, don't approve it: note its wording and stop.

## 1. Panel behaviour (criterion 1), about 3 minutes: one command

    spikes/s1-mac-overlay/run.sh check

It launches a DJ Deck panel in the top-right corner, then prints each step and waits for Enter.
The steps marked **[YOU]** are the only things you do by hand; the app logs activation, key-window,
occlusion and Space events, the window server's view after each Space change, and a probe after step 3.

- **[YOU] 1.** Click a Finder window so the menu bar says "Finder".
- **[YOU] 2.** Click one coloured tile in the panel. The menu bar must still say "Finder".
- **[YOU] 3.** Drag a Finder window so it overlaps the panel. The panel must stay on top.
- **[YOU] 4.** Switch to another Space (Ctrl+→), check the panel is there, switch back (Ctrl+←).
- **[YOU] 5. Required:** put any app in full screen (green button), check the panel shows over it, then
  leave full screen.
- **[YOU] 6.** Optional, looks: click the title text (SESSION DECK) to cycle the skins (DJ Deck, Starship,
  both, blank) and compare with SessionTiles. (Clicking the title works whether or not the panel is the
  key window; a key press would only reach the panel if it were.)

At the end it quits the panel and prints `VERDICT: PASS`, `FAIL` (the panel misbehaved; the FAIL lines
say how) or `INCOMPLETE` (a step wasn't exercised; the CHECK lines say which: redo that step).
`spikes/s1-mac-overlay/run.sh verdict` re-prints the verdict of the last run.

## 2. CPU suite (criterion 2), about 40 minutes unattended

    spikes/s1-mac-overlay/measure-all.sh

Before starting: SessionTiles running (it is sampled for the baseline row, never touched); the screen
must stay unlocked the whole time (the script holds a `caffeinate -d -i` display-awake assertion while it
runs, as a video player would; no setting is changed), and the top-right corner of the main screen
uncovered. A small panel appears and quits for each repeat.
It stops at the first INVALID row. Results: `spikes/s1-mac-overlay/target/measure-all.txt`; paste the
`== SUMMARY` lines (or the whole file) back to the session.
