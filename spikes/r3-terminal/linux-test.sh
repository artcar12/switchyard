#!/bin/sh
# R3 spike, Linux (Ubuntu 24.04, GNOME 46, Wayland): which launcher opens a terminal
# in a given cwd running a given command? Run it once, from a terminal inside the
# GNOME session (not over ssh):
#
#   sh spikes/r3-terminal/linux-test.sh            # every case whose launcher exists
#   sh spikes/r3-terminal/linux-test.sh gt gt-argv # pick cases
#
# Each case opens one terminal window running a fake agent that records its cwd,
# argv, PATH and parent processes to a marker file, then exits after 4 s.
# Cases that need a missing program are reported as "absent", not run.
#
#   xte          xdg-terminal-exec SCRIPT
#   xte-dir      xdg-terminal-exec --dir=CWD AGENT ARGS...          (no script file)
#   x-te         x-terminal-emulator -e SCRIPT
#   x-te-argv    x-terminal-emulator -e AGENT ARGS...                (no script file)
#   gt           gnome-terminal -- SCRIPT
#   gt-argv      gnome-terminal --working-directory=CWD -- AGENT ARGS...  (no script file)
#   gt-sessenv   systemd-run --user ... gnome-terminal -- SCRIPT    (env of an app GNOME launched)
#   gio          gio launch FILE.desktop  (Terminal=true; GLib picks the terminal, as GNOME does)
#   ptyxis       ptyxis --new-window -- SCRIPT   (or the Flatpak app.devsuite.Ptyxis)
#   kgx          kgx -- SCRIPT                   (GNOME Console)
#
# SCRIPT is the self-deleting resume script Switchyard would generate (lib.sh,
# write_resume_script): it cds to CWD and execs AGENT ARGS. CWD and ARGS are
# deliberately awkward (spaces, quotes, $, backticks, non-ASCII, an empty arg).
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/lib.sh"

ROOT=${R3_ROOT:-$(mktemp -d "${TMPDIR:-/tmp}/sy-r3.XXXXXX")}
ROOT=$(cd "$ROOT" && pwd)   # normalise: $TMPDIR ends in / on macOS, which made "//" and a false cwd WRONG
CWD="$ROOT/cwd it's \"q\" \$HOME \`id\` ü-日本 (x)"
SCRIPTS="$ROOT/scripts"          # no spaces: Switchyard would use $XDG_RUNTIME_DIR/switchyard
BIN="$ROOT/fake bin"
mkdir -p "$CWD" "$SCRIPTS" "$BIN"
FAKE="$BIN/fake agent"
write_fake_agent "$FAKE"
LIMIT=${R3_LIMIT:-30}

have() { command -v "$1" >/dev/null 2>&1; }
ptyxis_cmd() {
  if have ptyxis; then echo ptyxis
  elif have flatpak && flatpak info app.devsuite.Ptyxis >/dev/null 2>&1; then echo "flatpak run app.devsuite.Ptyxis"
  else echo ""; fi
}

echo "== Environment (read-only)"
[ -r /etc/os-release ] && . /etc/os-release; echo "   ${PRETTY_NAME:-?}; session=${XDG_SESSION_TYPE:-?} desktop=${XDG_CURRENT_DESKTOP:-?} shell=${SHELL:-?}"
echo "   glib: $(dpkg-query -W -f '${Version}' libglib2.0-0t64 2>/dev/null || dpkg-query -W -f '${Version}' libglib2.0-0 2>/dev/null || echo ?)"
for p in xdg-terminal-exec x-terminal-emulator gnome-terminal ptyxis kgx gio systemd-run flatpak; do
  if have "$p"; then echo "   $p -> $(readlink -f "$(command -v "$p")")"; else echo "   $p: absent"; fi
done
have update-alternatives && update-alternatives --query x-terminal-emulator 2>/dev/null | sed -n 's/^Value: /   x-terminal-emulator alternative: /p'
have gnome-terminal && echo "   $(gnome-terminal --version 2>/dev/null | head -n 1)"
[ -n "$(ptyxis_cmd)" ] && echo "   ptyxis: $($(ptyxis_cmd) --version 2>/dev/null | head -n 1)"
have gsettings && echo "   gsettings default-applications.terminal exec: $(gsettings get org.gnome.desktop.default-applications.terminal exec 2>/dev/null || echo n/a)"
have xdg-terminal-exec && for f in "${XDG_CONFIG_HOME:-$HOME/.config}/xdg-terminals.list" "${XDG_CONFIG_HOME:-$HOME/.config}/ubuntu-xdg-terminals.list" "${XDG_CONFIG_HOME:-$HOME/.config}/GNOME-xdg-terminals.list" /etc/xdg/xdg-terminals.list; do
  [ -f "$f" ] && echo "   $f: $(tr '\n' ' ' < "$f")"; done
echo "   your shell's PATH has: $(for c in claude opencode agy; do command -v "$c" >/dev/null && printf '%s ' "$c"; done)"

RES="$ROOT/results.txt"; : > "$RES"
row() { printf '%-11s %-9s %-11s %-5s %-5s %-5s %-6s %s\n' "$@" >> "$RES"; }
row case result launcher secs cwd argv c/o/a host

[ $# -eq 0 ] && set -- xte xte-dir x-te x-te-argv gt gt-argv gt-sessenv gio ptyxis kgx

for c in "$@"; do
  M="$ROOT/marker-$c.txt"; E="$ROOT/expected-$c.txt"; S="$SCRIPTS/resume-$c.sh"; L="$ROOT/launcher-$c.log"
  write_expected "$E" "$M"
  with_test_args write_resume_script "$S" "$CWD" "$FAKE" "$M"
  need=""
  case $c in
    xte|xte-dir) need=xdg-terminal-exec ;;
    x-te|x-te-argv) need=x-terminal-emulator ;;
    gt|gt-argv) need=gnome-terminal ;;
    gt-sessenv) have systemd-run || need=systemd-run; need=${need:-gnome-terminal} ;;
    gio) need=gio ;;
    kgx) need=kgx ;;
    ptyxis) [ -n "$(ptyxis_cmd)" ] || { row "$c" absent - - - - - -; continue; } ;;
    *) echo "unknown case $c"; continue ;;
  esac
  if [ -n "$need" ] && ! have "$need"; then row "$c" absent - - - - - -; continue; fi
  if [ "$c" = gio ]; then
    D="$SCRIPTS/sy-resume-$c.desktop"
    printf '[Desktop Entry]\nType=Application\nName=Switchyard resume (R3 test)\nExec="%s"\nTerminal=true\nNoDisplay=true\n' "$S" > "$D"
    chmod 644 "$D"
  fi
  echo "== $c: opening a terminal window"
  t0=$(date +%s)
  case $c in
    xte)        xdg-terminal-exec "$S" >"$L" 2>&1 & ;;
    xte-dir)    with_test_args xdg-terminal-exec --dir="$CWD" "$FAKE" "$M" >"$L" 2>&1 & ;;
    x-te)       x-terminal-emulator -e "$S" >"$L" 2>&1 & ;;
    x-te-argv)  ( cd "$CWD" && with_test_args x-terminal-emulator -e "$FAKE" "$M" ) >"$L" 2>&1 & ;;
    gt)         gnome-terminal -- "$S" >"$L" 2>&1 & ;;
    gt-argv)    with_test_args gnome-terminal --working-directory="$CWD" -- "$FAKE" "$M" >"$L" 2>&1 & ;;
    gt-sessenv) systemd-run --user --collect --quiet -- gnome-terminal -- "$S" >"$L" 2>&1 & ;;
    gio)        gio launch "$D" >"$L" 2>&1 & ;;
    ptyxis)     $(ptyxis_cmd) --new-window -- "$S" >"$L" 2>&1 & ;;
    kgx)        kgx -- "$S" >"$L" 2>&1 & ;;
  esac
  lp=$!
  if wait_marker "$M" "$LIMIT"; then
    secs=$(start_delay "$M" "$t0"); res=ok
  else
    secs=">$LIMIT"; res=NO-RUN
  fi
  sleep 1
  if kill -0 "$lp" 2>/dev/null; then lst=running; else wait "$lp"; lst="rc=$?"; fi
  if [ "$res" = ok ]; then
    # shellcheck disable=SC2046
    row "$c" ok "$lst" "$secs" $(check_marker "$M" "$CWD" "$E")
  else
    row "$c" NO-RUN "$lst" "$secs" - - - "log:$(head -c 60 "$L" | tr '\n ' '|_')"
  fi
  sleep 5   # let the agent exit before the next window opens
done

echo
echo "== Results (launcher: state 1 s after the agent started; secs: launch -> agent started;"
echo "   cwd/argv ok|WRONG; c/o/a: claude/opencode/agy on PATH y|-; host: process that ran the agent)"
cat "$RES"
echo
echo "Expected for a pass: result ok, cwd ok, argv ok. Paste everything from '== Environment' down."
echo "Also note: did each window close by itself after ~4 s? Any dialog? Details: $ROOT"
