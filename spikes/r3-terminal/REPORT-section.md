## R3: open the default terminal with a command in a cwd (SY-7)

**Verdict.** macOS: tested, passes in Terminal and iTerm. Linux: **pending** Arthur's run of `linux-test.sh` on the Latitude. v1 doesn't need a configurable terminal command in config.json (Linux provisional until the run).

### Approach (both OSes)

Switchyard never builds a shell string for the terminal. It writes a small self-deleting `/bin/sh` script that `cd`s to the session's cwd and `exec`s the resume argv, then hands the terminal one argument: the script path. This sidesteps each emulator's rules for `-e`/`-x`/`--` and cwd flags. The only escaping is POSIX single-quoting inside the script.

Generated script as tested (paths scrubbed). After review the builder was changed to delete the script only after a successful `cd`, and to wait for Return on a failed `cd` so the window doesn't vanish (see "Command builder"):

```sh
#!/bin/sh
# Switchyard resume script (generated; deletes itself when run)
rm -f -- "$0"
cd -- '<ROOT>/cwd it'\''s "q" $HOME `id` ü-日本 (x)' || { printf 'switchyard: cannot cd to %s\n' '<ROOT>/cwd it'\''s "q" $HOME `id` ü-日本 (x)'; exit 1; }
exec '<ROOT>/fake bin/fake agent' '<ROOT>/marker-default.txt' '--resume' '0f3c2a8e-1b2d-4c5e-9f00-123456789abc' 'arg with spaces' 'it'\''s' '$HOME' '*' 'ü 日本' '"dq"' '' '-p'
```

### macOS (tested 2026-10-07; macOS 26.7.1 Intel, Terminal 2.15, iTerm2 3.7.2; Ghostty not installed)

Default handlers (read-only NSWorkspace query, `handler.swift`):

| What | Handler |
|---|---|
| `.command` (UTI `com.apple.terminal.shell-script`) | **Terminal.app** |
| `public.unix-executable` | Terminal.app |
| `.sh` (`public.shell-script`) | iTerm.app |

No user overrides for these UTIs. A user changes the `.command` handler with Finder → Get Info → Open with → Change All, and `open` honours it.

Command Switchyard runs: `["/usr/bin/open", "<dir>/resume-<id>.command"]`.

Evidence caveat: the three runs below were made with an earlier revision of `mac-test.sh` (markers in `evidence-mac.txt`; the timings, window behaviour and self-delete observations are from the agent's run log and are not saved as artefacts). The handler table and versions were re-confirmed independently by the reviewer. The current `mac-test.sh` passes its windowless `direct` case (cwd ok, argv ok, y/y/y); its window cases haven't run since the fixes below.

Test inputs: cwd `cwd it's "q" $HOME \`id\` ü-日本 (x)`; the .command file in a directory with a space; args `--resume <uuid>`, `arg with spaces`, `it's`, `$HOME`, `*`, `ü 日本`, `"dq"`, an empty arg, `-p`. Full markers in `evidence-mac.txt`.

| Opener | Ran in | Agent started after | cwd | argv (11) | claude/opencode/agy on PATH | Window after exit | Script self-deleted |
|---|---|---|---|---|---|---|---|
| `open F.command` (default) | Terminal | 5 s | exact | exact | y/y/y (`claude --version` ran: 2.1.289) | stays (`[Process completed]`) | yes |
| `open -a iTerm F.command`, iTerm cold | iTerm | **~111 s** (a modal alert blocked it until dismissed; text unreadable without Screen Recording) | exact | exact | y/y/y | closes | yes |
| same, iTerm running | iTerm | 15 s | exact | exact | y/y/y | closes | yes |

- Both terminals run the file from the user's interactive login shell (`sh < -zsh < login < Terminal`; `… < iTermServer-3.7.2 < iTerm2`), so the user's PATH applies. Latency is mostly zsh startup: `zsh -l -i -c exit` takes 5.0–8.4 s on this Mac.
- The files carry `com.apple.provenance` but no `com.apple.quarantine`: no Gatekeeper prompt. Re-check on the signed build in phase 4.
- `open` returns 0 before anything runs. The self-delete gives a cheap "it started" signal.
- Optional, in `mac-test.sh`: explicit `-a Terminal`, `noexec` (mode 644, should fail), the iTerm cold-start dialog text, and `minenv` (probably identical to `default`, since `open` doesn't pass the caller's environment to the terminal). Not needed for the AC.
- Not tested: a cwd under `~/Documents` or `~/Desktop` (the terminal may need its own TCC folder permission there); terminals other than Terminal and iTerm registering for `.command`.

### Linux (pending; Ubuntu 24.04, GNOME 46, Wayland)

`linux-test.sh` uses the same builder and a fake agent, and prints a table (case, launcher state, seconds, cwd, argv, PATH, host process):

| Case | Command |
|---|---|
| `xte` | `xdg-terminal-exec SCRIPT` |
| `xte-dir` | `xdg-terminal-exec --dir=CWD AGENT ARGS…` |
| `x-te` / `x-te-argv` | `x-terminal-emulator -e SCRIPT` / `-e AGENT ARGS…` |
| `gt` | `gnome-terminal -- SCRIPT` |
| `gt-argv` | `gnome-terminal --working-directory=CWD -- AGENT ARGS…` |
| `gt-sessenv` | `systemd-run --user --collect -- gnome-terminal -- SCRIPT` (PATH as a GNOME-launched app sees it) |
| `gio` | `gio launch X.desktop` with `Terminal=true` |
| `ptyxis` | `ptyxis --new-window -- SCRIPT` (or the Flatpak) |
| `kgx` | `kgx -- SCRIPT` |

Caveat: every case except `gt-sessenv` is launched from Arthur's interactive terminal and inherits its environment, so `y/y/y` on PATH there doesn't prove what a GNOME-launched Switchyard sees; `gt-sessenv` is the meaningful row, and there's no equivalent for `xdg-terminal-exec`. This is why the builder uses absolute agent paths. Unverified: Debian's `x-terminal-emulator` wrapper may shell-split a lone `-e` argument, so a script path with spaces could break there (`$XDG_RUNTIME_DIR` has none).

It also records `/etc/os-release`, the GLib version, the `x-terminal-emulator` alternative and the GNOME terminal gsettings. (The agent's stand-in `gnome-terminal` plumbing check predates the `//` fix and left no artefact; treat it as unverified.)

### Command builder (spec-ready)

```
q(s)   = "'" + s.replace("'", "'\\''") + "'"         # POSIX single-quote; works on raw bytes
script = "#!/bin/sh\n"
       + "# Switchyard resume script (generated; deletes itself when run)\n"
       + "cd -- " + q(cwd) + " || { rm -f -- \"$0\"; printf 'switchyard: cannot cd to %s (press Return)\\n' " + q(cwd) + "; read _; exit 1; }\n"
       + "rm -f -- \"$0\"\n"
       + "exec " + join(" ", map(q, [abs_agent_path] + resume_args)) + "\n"
```

- Location: Mac `$TMPDIR/switchyard/resume-<session-id>.command`; Linux `$XDG_RUNTIME_DIR/switchyard/resume-<session-id>.sh`. Dir 0700, file 0700, O_EXCL with a counter on clash. Raw bytes (`OsStr`).
- Quote every word; reject NUL. Never `sh -c "<string>"`, never AppleScript `do script`.
- argv[0] is the absolute provider path (spec §3 "Finding claude").
- Spawn: macOS `["/usr/bin/open", script]`. Linux (pending), first on PATH: `xdg-terminal-exec script`, `x-terminal-emulator -e script`, `gnome-terminal -- script`. Measured start delays are 5 s (Terminal) to 15 s (iTerm warm) and ~111 s (iTerm cold, behind a dialog), so the script's existence is a progress signal, not a timeout: show "opening…" while it exists, never auto-retry (a retry could resume the same session twice), and only after ~2 min say "terminal hasn't started". Known blind spot: the script is gone once `exec` runs, so an agent that exits at once (bad id) looks like success.
- After the agent exits the window follows the terminal's preference (Terminal keeps it, iTerm closes it).

### config.json

- Mac: not needed; `open` honours the user's `.command` association.
- Linux: provisionally not needed; confirm from the run.
- Optional (not built; spec is locked): a one-placeholder argv override, e.g. `"terminal": ["open","-a","iTerm","{script}"]`.

### Spec gaps found (listed, not changed)

- §3 doesn't say the script self-deletes, that argv[0] is absolute, or how to detect a terminal that never started.
- §6 R3's fallback says "Settings"; the ticket says config.json, which fits §2.
- First-run dialogs (the iTerm cold start) can delay a resume by minutes; phase 4's prompt-recording check should cover the terminal's own dialogs too.

Review fixes (fresh-context review): `mac-test.sh`/`linux-test.sh` compared against a cwd containing `//` (macOS `$TMPDIR` ends in `/`), which would have shown every row as cwd WRONG; fixed by normalising ROOT. The NO-RUN row crashed the table when the window-count helper was unavailable; fixed. Builder ordering changed as above.

Files: `spikes/r3-terminal/` `lib.sh` (builder, fake agent, checks), `mac-test.sh`, `linux-test.sh`, `handler.swift`, `wins.swift`, `evidence-mac.txt`, `ARTHUR.md`.

Left behind by the test: 1 Terminal window (`[Process completed]`); iTerm2 was started by the test and is still running.
