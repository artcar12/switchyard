# S1 first-pass raw outputs (2026-10-07, 15:35–15:50)

Copied unchanged from `target/m-*.txt` (local paths replaced with `<repo>`); file mtime = end of run.

Produced by an earlier `measure.py` and build, not by the committed code:
- the app was launched from the shell (attribution by the terminal's responsible pid, not the app's own);
- validity was checked only at t=3 s and t=9 s after launch, before the 60 s window (15–75 s);
- one 60 s sample per row, no repeats;
- Starship's LED chase used `step-end` keyframes (now `--opts steps`); the panel's style mask still had
  Closable|Miniaturizable; tao still called activateIgnoringOtherApps(true) at launch.

| file | ended | valid? |
|---|---|---|
| m-blank.txt | 15:36:52 | visible at t=3/9 s |
| m-djdeck.txt | 15:39:10 | visible at t=3/9 s |
| m-starship.txt | 15:40:28 | visible at t=3/9 s (step-end chase) |
| m-both.txt | 15:41:48 | visible at t=3/9 s; window 15:40:46–15:41:46 not checked |
| m-starship-ramp.txt | 15:45:08 | INVALID: screen locked (visibility=hidden) |
| m-starship-nochase.txt | 15:48:38 | INVALID: screen locked |
| m-starship-steps.txt | 15:49:57 | INVALID: screen locked |

The screen locked between 15:41:48 and about 15:43:55 (the ramp run's page reported hidden ~4 s after
its launch). No saved output exists for the "frontmost before/after show" log lines or the wininfo
`layer=3` reading of that session; they were read live and not kept.
