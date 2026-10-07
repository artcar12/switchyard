#!/usr/bin/env bash
# Pick the WebKit renderer once; run.sh and cpu-all.sh load it for every later run, and it is
# recorded in each log and CPU result. Saved in results/webkit.env.
#   scripts/renderer.sh default     WebKitGTK's own choice (start here)
#   scripts/renderer.sh nodmabuf    WEBKIT_DISABLE_DMABUF_RENDERER=1   (blank/black window fix #1)
#   scripts/renderer.sh nocomp      WEBKIT_DISABLE_COMPOSITING_MODE=1  (fix #2, software paint)
#   scripts/renderer.sh             show the current choice
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
F="$HERE/results/webkit.env"
mkdir -p "$HERE/results"
case "${1:-}" in
  default)  : > "$F" ;;
  nodmabuf) echo "WEBKIT_DISABLE_DMABUF_RENDERER=1" > "$F" ;;
  nocomp)   echo "WEBKIT_DISABLE_COMPOSITING_MODE=1" > "$F" ;;
  "") ;;
  *) sed -n 2,8p "$0"; exit 2 ;;
esac
echo "renderer: $( [ -s "$F" ] && tr '\n' ' ' < "$F" || echo default )"
