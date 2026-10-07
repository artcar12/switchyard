#!/usr/bin/env bash
# Builds (release, incremental) and runs the S3 app, teeing its log into results/<label>-<time>.log.
#   scripts/run.sh [--x11] [--label NAME] [--build-only] [app flags...]
#   --x11   run under XWayland (GDK_BACKEND=x11) to compare window behaviour with native Wayland
# App flags: --page panel|dashboard|both  --skin deck|starship  --skins-url PATH|file://URL
#            --on-top  --pos X,Y  --window-test  --no-tray  --quit-after SECS
# Troubleshooting a blank or black window: prefix WEBKIT_DISABLE_DMABUF_RENDERER=1 (and note it in REPORT).
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
LABEL=run; BUILD_ONLY=0
while [[ $# -gt 0 ]]; do
  case "$1" in
    --x11) export GDK_BACKEND=x11; LABEL="${LABEL}-x11"; shift ;;
    --label) LABEL="$2"; shift 2 ;;
    --build-only) BUILD_ONLY=1; shift ;;
    *) break ;;
  esac
done
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
(cd "$HERE/app" && cargo build --release)
[ "$BUILD_ONLY" = 1 ] && exit 0
mkdir -p "$HERE/results"
log="$HERE/results/$LABEL-$(date +%Y%m%d-%H%M%S).log"
echo "logging to $log"
"$HERE/app/target/release/s3-linux" "$@" 2>&1 | tee "$log"
