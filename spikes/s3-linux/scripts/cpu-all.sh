#!/usr/bin/env bash
# Idle-CPU runs, hands-off (~6 min): for each scenario, start the app, let it settle 10 s, measure
# 60 s with cpu60.py (app + all its WebKit helpers), quit it. Keep the new window visible and don't
# touch the machine. Results: results/cpu-<scenario>-*.txt and results/cpu-summary.txt.
#   scripts/cpu-all.sh [--x11] [scenario ...]     scenarios: deck starship static dashboard both
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HERE/app/target/release/s3-linux"
SUFFIX=""
if [ "${1:-}" = --x11 ]; then export GDK_BACKEND=x11; SUFFIX="-x11"; shift; fi
[ -x "$BIN" ] || { echo "build first: scripts/run.sh --build-only" >&2; exit 1; }
SCEN=("$@"); [ ${#SCEN[@]} -gt 0 ] || SCEN=(deck starship static dashboard both)
mkdir -p "$HERE/results"
summary="$HERE/results/cpu-summary$SUFFIX.txt"
echo "# $(date '+%F %T') session=${XDG_SESSION_TYPE:-?} GDK_BACKEND=${GDK_BACKEND:-<unset>}" >> "$summary"
for s in "${SCEN[@]}"; do
  case "$s" in
    deck)      flags=(--page panel --skin deck --no-tray) ;;
    starship)  flags=(--page panel --skin starship --no-tray) ;;
    static)    flags=(--page panel --skins-url "skins.html?anim=off" --no-tray) ;;
    dashboard) flags=(--page dashboard --no-tray) ;;
    both)      flags=(--page both --skin deck) ;;
    *) echo "unknown scenario $s" >&2; exit 2 ;;
  esac
  label="$s$SUFFIX"
  echo "== $label: ${flags[*]}"
  "$BIN" "${flags[@]}" > "$HERE/results/cpu-$label-app.log" 2>&1 &
  pid=$!
  sleep 10
  python3 "$HERE/scripts/cpu60.py" --pid "$pid" --label "$label" | tee /tmp/s3-cpu-$$.txt | tail -3
  printf '%-14s %s\n' "$label" "$(grep '^TOTAL' /tmp/s3-cpu-$$.txt)" >> "$summary"
  kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true
  sleep 2
done
rm -f /tmp/s3-cpu-$$.txt
echo; cat "$summary"
