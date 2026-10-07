#!/usr/bin/env bash
# Idle-CPU runs, hands-off (~6 min): for each scenario, start the app, let it settle, measure 60 s
# with cpu60.py (app + all its WebKit helpers), quit it. Keep the new window visible and don't
# touch the machine. Results: results/cpu-<scenario>-*.txt and results/cpu-summary[-x11].txt.
#
#   scripts/cpu-all.sh [--x11] [--skins-url PATH|file://URL] [--skins deck,starship] [--only "a b"]
#
# Scenarios: one per skin name (animated), static (first skin, --anim off), dashboard, both
# (first skin + dashboard + tray). Every panel row records what the page says it rendered (the
# probe, see the contract in ui/skins.html); a row whose page ignored ?skin= or &anim=off is marked
# MISMATCH (or NO PROBE) instead of being silently mislabelled, and the script exits 3.
# Renderer: whatever scripts/renderer.sh chose (results/webkit.env), recorded in every row's file.
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$HERE/app/target/release/s3-linux"
SUFFIX=""; SKINS_URL="skins.html"; SKINS="deck,starship"; ONLY=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --x11) export GDK_BACKEND=x11; SUFFIX="-x11"; shift ;;
    --skins-url) SKINS_URL="$2"; shift 2 ;;
    --skins) SKINS="$2"; shift 2 ;;
    --only) ONLY="$2"; shift 2 ;;
    *) sed -n 2,13p "$0"; exit 2 ;;
  esac
done
[ -x "$BIN" ] || { echo "build first: scripts/run.sh --build-only" >&2; exit 1; }
if [ -s "$HERE/results/webkit.env" ]; then set -a; . "$HERE/results/webkit.env"; set +a; fi
IFS=, read -r -a SKIN_LIST <<< "$SKINS"
FIRST="${SKIN_LIST[0]}"
SCEN=("${SKIN_LIST[@]}" static dashboard both)
[ -n "$ONLY" ] && read -r -a SCEN <<< "$ONLY"
mkdir -p "$HERE/results"
summary="$HERE/results/cpu-summary$SUFFIX.txt"
tmp="$(mktemp)"
{
  echo "# $(date '+%F %T') session=${XDG_SESSION_TYPE:-?} GDK_BACKEND=${GDK_BACKEND:-<unset>}" \
       "WEBKIT_DISABLE_DMABUF_RENDERER=${WEBKIT_DISABLE_DMABUF_RENDERER:-<unset>}" \
       "WEBKIT_DISABLE_COMPOSITING_MODE=${WEBKIT_DISABLE_COMPOSITING_MODE:-<unset>} skins-url=${SKINS_URL}"
} >> "$summary"
bad=0
for s in "${SCEN[@]}"; do
  settle=10; panel=1
  case "$s" in
    static)    flags=(--page panel --skin "$FIRST" --anim off --no-tray) ;;
    dashboard) flags=(--page dashboard --no-tray); panel=0 ;;
    both)      flags=(--page both --skin "$FIRST"); settle=15
               echo "   both: the panel opens last, on top of the dashboard. If the dashboard covers it, drag the dashboard aside now." ;;
    *)         flags=(--page panel --skin "$s" --no-tray) ;;
  esac
  label="$s$SUFFIX"
  log="$HERE/results/cpu-$label-app.log"
  echo "== $label: ${flags[*]} --skins-url $SKINS_URL"
  "$BIN" "${flags[@]}" --skins-url "$SKINS_URL" > "$log" 2>&1 &
  pid=$!
  sleep "$settle"
  python3 "$HERE/scripts/cpu60.py" --pid "$pid" --label "$label" | tee "$tmp" | tail -3
  probe="-"
  if [ "$panel" = 1 ]; then
    probe="$(grep -m1 '\[panel\] probe ' "$log" | sed 's/.*\[panel\] probe //' || true)"
    [ -n "$probe" ] || probe="NO PROBE (page never reported; see $log)"
    case "$probe" in *"=> OK") ;; *) bad=1; echo "!! $label: $probe" ;; esac
  fi
  printf '%-14s %s | probe: %s\n' "$label" "$(grep '^TOTAL' "$tmp")" "$probe" >> "$summary"
  kill "$pid" 2>/dev/null || true; wait "$pid" 2>/dev/null || true
  sleep 2
done
rm -f "$tmp"
echo; cat "$summary"
if [ "$bad" = 1 ]; then
  echo; echo "!! Some rows did not render what their label says (MISMATCH / NO PROBE above). The numbers are kept but don't use those rows as labelled." >&2
  exit 3
fi
