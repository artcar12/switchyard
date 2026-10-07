# R3: your one-command checks

Each check opens a few terminal windows running a harmless fake agent. The agent writes its cwd, args, PATH and parent processes to a marker file, then exits after 4 s. Nothing is installed, and no settings change. Paste the printed output back.

## Mac (about 2 to 3 minutes)

From the repo root:

```sh
sh spikes/r3-terminal/mac-test.sh
```

- Opens up to 5 windows, one at a time: `default`, `minenv`, `Terminal`, `iTerm`, `noexec`. `Ghostty` is skipped because it isn't installed.
- If iTerm shows a dialog, write down its exact text before you answer it. On the first run, iTerm sat behind a 260×346 modal alert for about 110 s, and the text couldn't be read from here.
- `noexec` is expected to fail. Note what Terminal shows for it.
- Windows left behind: Terminal windows stay open after the command exits (`[Process completed]`), so close them by hand. iTerm windows close on their own.

A pass is `ok` in the result, cwd and argv columns, and `y/y/y` under c/o/a, for every case except `noexec`.

## Latitude (Ubuntu 24.04, GNOME 46, Wayland; about 2 minutes)

Run it from a terminal window **inside the GNOME session**, not over ssh, in a checkout that has `spikes/r3-terminal/`:

```sh
sh spikes/r3-terminal/linux-test.sh
```

- It runs every case whose launcher exists and reports the others as `absent`: `xdg-terminal-exec`, `x-terminal-emulator`, `gnome-terminal` (3 variants), `gio launch` of a `Terminal=true` .desktop file, `ptyxis`, `kgx`.
- Paste everything from `== Environment` down. Also note whether each window closed by itself after about 4 s, and whether any dialog appeared.

A pass is `ok` in the result, cwd and argv columns. The c/o/a column for `gt-sessenv` shows whether `claude`, `opencode` and `agy` are on PATH for an app launched by GNOME rather than from your shell.
