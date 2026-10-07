#!/bin/sh
# R3 spike, macOS: open a terminal in an awkward cwd running a command with awkward
# args, via a generated .command file + /usr/bin/open. Run it yourself, once:
#
#   sh spikes/r3-terminal/mac-test.sh            # all cases
#   sh spikes/r3-terminal/mac-test.sh default iTerm   # pick cases
#
# Cases (in order):
#   default   open FILE.command                      LaunchServices default handler
#   minenv    env -i ... /usr/bin/open FILE.command  as Switchyard would call it from the Dock
#   Terminal  open -a Terminal FILE.command
#   iTerm     open -a iTerm FILE.command             (skipped if not installed)
#   Ghostty   open -a Ghostty FILE.command           (skipped if not installed)
#   noexec    open FILE.command, file mode 644       negative test: expected to fail
#   direct    run the script with no terminal        self-test of the builder (not in the default list)
# Each case opens one window. No AppleScript, no System Events, no LaunchServices
# changes. Scratch files go to a temp dir (printed at the end).
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
. "$HERE/lib.sh"

ROOT=${R3_ROOT:-$(mktemp -d "${TMPDIR:-/tmp}/sy-r3.XXXXXX")}
ROOT=$(cd "$ROOT" && pwd)   # normalise: $TMPDIR ends in / on macOS, which made "//" and a false cwd WRONG
CWD="$ROOT/cwd it's \"q\" \$HOME \`id\` ü-日本 (x)"
CMDDIR="$ROOT/Application Support/switchyard/resume"   # a space, like app_data_dir()
BIN="$ROOT/fake bin"
mkdir -p "$CWD" "$CMDDIR" "$BIN"
FAKE="$BIN/fake agent"
write_fake_agent "$FAKE"
LIMIT=${R3_LIMIT:-180}

WINS=""
if command -v swiftc >/dev/null 2>&1; then
  swiftc -O -o "$ROOT/wins" "$HERE/wins.swift" 2>/dev/null && WINS="$ROOT/wins"
fi
wins() { if [ -n "$WINS" ]; then "$WINS"; else echo "?"; fi; }

app_installed() { [ -d "/Applications/$1.app" ] || [ -d "/System/Applications/Utilities/$1.app" ] || [ -d "$HOME/Applications/$1.app" ]; }

[ $# -eq 0 ] && set -- default minenv Terminal iTerm Ghostty noexec

echo "== LaunchServices (read-only)"
touch "$ROOT/probe.command"
swift "$HERE/handler.swift" "$ROOT/probe.command" 2>/dev/null | sed 's/^/   /' || echo "   (swift not available)"
echo "   macOS $(sw_vers -productVersion); login shell $(dscl . -read "/Users/$(id -un)" UserShell 2>/dev/null | awk '{print $2}')"
for a in Terminal iTerm Ghostty; do
  if app_installed "$a"; then
    p=/Applications/$a.app; [ -d "$p" ] || p=/System/Applications/Utilities/$a.app
    echo "   $a $(defaults read "$p/Contents/Info" CFBundleShortVersionString 2>/dev/null)"
  else echo "   $a not installed"; fi
done

RES="$ROOT/results.txt"; : > "$RES"
row() { printf '%-9s %-8s %-6s %-5s %-5s %-6s %-14s %-8s %s\n' "$@" >> "$RES"; }
row case result secs cwd argv c/o/a host window script

for c in "$@"; do
  M="$ROOT/marker-$c.txt"; E="$ROOT/expected-$c.txt"
  F="$CMDDIR/resume $c.command"
  write_expected "$E" "$M"
  with_test_args write_resume_script "$F" "$CWD" "$FAKE" "$M"
  case $c in
    default|Terminal|iTerm|Ghostty|noexec|minenv|direct) ;;
    *) echo "unknown case $c"; continue ;;
  esac
  case $c in Terminal|iTerm|Ghostty) app_installed "$c" || { row "$c" skipped - - - - "not-installed" - -; continue; } ;; esac
  [ "$c" = noexec ] && chmod 644 "$F"
  cp "$F" "$ROOT/script-$c.txt"
  echo "== $c: opening (a window appears; if a dialog appears, note its text and answer it)"
  w0=$(wins); t0=$(date +%s)
  case $c in
    default|noexec) open "$F" ;;
    direct) "$F" >/dev/null 2>&1 & ;;   # self-test: no window, no terminal
    minenv) env -i HOME="$HOME" USER="$(id -un)" PATH=/usr/bin:/bin:/usr/sbin:/sbin /usr/bin/open "$F" ;;
    *) open -a "$c" "$F" ;;
  esac
  orc=$?
  if [ "$c" = noexec ]; then lim=15; else lim=$LIMIT; fi
  if wait_marker "$M" "$lim"; then
    secs=$(start_delay "$M" "$t0")
    sleep 9   # fake agent exits 4 s after writing the marker
    w1=$(wins)
    if [ "$w1" = "?" ] || [ "$w0" = "?" ]; then win="?"; elif [ "$w1" -gt "$w0" ]; then win=stays; else win=closes; fi
    [ -e "$F" ] && del=kept || del=deleted
    # shellcheck disable=SC2046
    row "$c" ok "$secs" $(check_marker "$M" "$CWD" "$E") "$win" "$del"
  else
    w1=$(wins)
    [ -e "$F" ] && del=kept || del=deleted
    row "$c" "NO-RUN" ">$lim" - - - "open=$orc" "$( [ "$w1" = "?" ] || [ "$w0" = "?" ] && echo "?win" || echo "+$(( w1 - w0 ))win")" "$del"
  fi
done

echo
echo "== Results (secs: open -> agent started; cwd/argv: ok|WRONG; c/o/a: claude/opencode/agy on PATH y|-; window: after the command exits)"
cat "$RES"
echo
echo "Expected: result/cwd/argv ok and c/o/a y/y/y for every case except noexec (NO-RUN). Details: $ROOT/marker-*.txt"
