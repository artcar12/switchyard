#!/usr/bin/env bash
# tauri.sh: `npm run tauri …` (package.json). Runs the Tauri CLI with app/ and ui/ as its paths. On Linux,
# and for any subcommand other than build and dev, that is all it does.
#
# On macOS, build and dev also:
#   - bring app/binaries/claude-open up to date with the pin (scripts/build-claude-open.sh --if-stale) and
#     merge app/tauri.sidecar.conf.json (externalBin claude-open). It is merged here rather than kept in a
#     tauri.macos.conf.json so that a plain `cargo build`/`clippy`/`test` of app/ never needs the sidecar
#     (tauri-build fails on a missing externalBin). If the sidecar can't be built, build stops and dev runs
#     without it; SWITCHYARD_NO_SIDECAR=1 builds without it on purpose (Open won't work in that bundle).
#   - build only: sign each .app the build produced with scripts/sign-macos-app.sh when the local key from
#     scripts/setup-signing.sh exists, or say plainly that the bundle is unsigned when it doesn't.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
export TAURI_APP_PATH=app TAURI_FRONTEND_PATH=ui
cmd="${1:-}"
if [ "$(uname -s)" != Darwin ] || { [ "$cmd" != build ] && [ "$cmd" != dev ]; }; then
  exec tauri "$@"
fi
shift

extra=()
if [ "${SWITCHYARD_NO_SIDECAR:-}" = 1 ]; then
  echo "switchyard: SWITCHYARD_NO_SIDECAR=1: no claude-open sidecar in this $cmd (Open won't work)" >&2
elif scripts/build-claude-open.sh --if-stale; then
  extra=(--config "$root/app/tauri.sidecar.conf.json")
elif [ "$cmd" = dev ]; then
  echo "switchyard: claude-open could not be built (above); dev runs without the sidecar" >&2
else
  echo "switchyard: claude-open could not be built (above). Fix that, or set SWITCHYARD_NO_SIDECAR=1 to build without it" >&2
  exit 1
fi

if [ "$cmd" = dev ]; then
  exec tauri dev ${extra[@]+"${extra[@]}"} "$@"
fi

started=$(mktemp)
trap 'rm -f "$started"' EXIT
tauri build ${extra[@]+"${extra[@]}"} "$@"

target="${CARGO_TARGET_DIR:-$root/target}"
apps=()
shopt -s nullglob
for a in "$target"/{release,debug}/bundle/macos/*.app "$target"/*/{release,debug}/bundle/macos/*.app; do
  if [ "$a/Contents/Info.plist" -nt "$started" ]; then apps+=("$a"); fi
done
shopt -u nullglob
[ ${#apps[@]} -gt 0 ] || exit 0

home="${SWITCHYARD_BUILD_HOME:-$HOME/.local/share/switchyard-build}"
if [ ! -f "$home/signing/key.pem" ]; then
  for a in "${apps[@]}"; do echo "switchyard: UNSIGNED: $a" >&2; done
  echo "switchyard: no signing key in $home/signing. Run scripts/setup-signing.sh once, then rebuild" >&2
  echo "switchyard: (or sign this bundle with scripts/sign-macos-app.sh <app>)" >&2
  exit 0
fi
for a in "${apps[@]}"; do
  scripts/sign-macos-app.sh "$a"
done
