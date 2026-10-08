#!/usr/bin/env bash
# Builds (release, incremental) and runs the S3 app, teeing its log into results/<label>-<time>.log.
#   scripts/run.sh [--x11] [--label NAME] [--build-only] [app flags...]
#   --x11   run under XWayland (GDK_BACKEND=x11); "-x11" is appended to the label
# App flags: --page panel|dashboard|both  --skin NAME  --anim on|off  --skins-url PATH|file://URL
#            --on-top  --pos X,Y  --window-test  --no-tray  --quit-after SECS  --dash-route ROUTE
# Renderer: whatever scripts/renderer.sh last chose (results/webkit.env) is applied and logged.
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
LABEL=run; BUILD_ONLY=0; X11=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --x11) X11=1; shift ;;
    --label) LABEL="$2"; shift 2 ;;
    --build-only) BUILD_ONLY=1; shift ;;
    *) break ;;
  esac
done
[ "$X11" = 1 ] && { export GDK_BACKEND=x11; LABEL="$LABEL-x11"; }
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
(cd "$HERE/app" && cargo build --release)
[ "$BUILD_ONLY" = 1 ] && exit 0
mkdir -p "$HERE/results"
if [ -s "$HERE/results/webkit.env" ]; then set -a; . "$HERE/results/webkit.env"; set +a; fi
log="$HERE/results/$LABEL-$(date +%Y%m%d-%H%M%S).log"
echo "logging to $log"
echo "renderer: WEBKIT_DISABLE_DMABUF_RENDERER=${WEBKIT_DISABLE_DMABUF_RENDERER:-<unset>} WEBKIT_DISABLE_COMPOSITING_MODE=${WEBKIT_DISABLE_COMPOSITING_MODE:-<unset>}"
"$HERE/app/target/release/s3-linux" "$@" 2>&1 | tee "$log"
