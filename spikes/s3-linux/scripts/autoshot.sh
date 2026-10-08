#!/usr/bin/env bash
# Hands-off window screenshots with gnome-screenshot (allowed to use GNOME Shell's screenshot API, so
# no prompt): starts the app on one view, waits, captures the FOCUSED window into screenshots/NAME.png,
# quits the app. A new window normally takes focus on GNOME; look at each image anyway.
#   scripts/autoshot.sh NAME [--wait SECS] [--full] -- <s3-linux flags>
#   --full   whole screen instead of the focused window (crop it before handing back)
# Examples:
#   scripts/autoshot.sh panel-deck -- --page panel --skin deck --no-tray
#   scripts/autoshot.sh dashboard-project -- --page dashboard --no-tray --dash-route project/work:switchyard
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HERE/app/target/release/s3-linux"
NAME="${1:?name}"; shift
WAIT=8; MODE=-w
while [[ $# -gt 0 ]]; do
  case "$1" in
    --wait) WAIT="$2"; shift 2 ;;
    --full) MODE=; shift ;;
    --) shift; break ;;
    *) sed -n 2,9p "$0"; exit 2 ;;
  esac
done
command -v gnome-screenshot >/dev/null || { echo "needs gnome-screenshot (sudo apt install gnome-screenshot)" >&2; exit 1; }
[ -x "$BIN" ] || { echo "build first: scripts/run.sh --build-only" >&2; exit 1; }
if [ -s "$HERE/results/webkit.env" ]; then set -a; . "$HERE/results/webkit.env"; set +a; fi
mkdir -p "$HERE/screenshots" "$HERE/results"
log="$HERE/results/shot-$NAME.log"
"$BIN" "$@" --quit-after $((WAIT + 10)) > "$log" 2>&1 &
pid=$!
sleep "$WAIT"
gnome-screenshot $MODE -f "$HERE/screenshots/$NAME.png"
kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true
echo "screenshots/$NAME.png ($(grep -m1 '\[panel\] probe ' "$log" | sed 's/.*=> /probe => /' || true))"
