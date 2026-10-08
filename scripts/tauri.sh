#!/usr/bin/env bash
# tauri.sh: `npm run tauri …` (package.json). Runs the Tauri CLI with app/ and ui/ as its paths. On Linux,
# and for any subcommand other than build, bundle and dev, that is all it does.
#
# On macOS, build, bundle and dev also:
#   - bring app/binaries/claude-open up to date with the pin (scripts/build-claude-open.sh --if-stale) and
#     merge app/tauri.sidecar.conf.json (externalBin claude-open). It is merged here rather than kept in a
#     tauri.macos.conf.json so that a plain `cargo build`/`clippy`/`test` of app/ never needs the sidecar
#     (tauri-build fails on a missing externalBin). If the sidecar can't be built, build stops and dev runs
#     without it; SWITCHYARD_NO_SIDECAR=1 builds without it on purpose (Open won't work in that bundle).
#     A --target is passed on, so the sidecar matches it (x86_64, aarch64 or universal-apple-darwin).
#   - build and bundle: sign each .app produced with scripts/sign-macos-app.sh when the local key from
#     scripts/setup-signing.sh exists, or say plainly that the bundle is unsigned when it doesn't. Signing
#     comes after Tauri has written every bundle, so a .dmg from the same run holds the unsigned .app; the
#     script warns when it sees one.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
export TAURI_APP_PATH=app TAURI_FRONTEND_PATH=ui

# Global flags (-v) may come before the subcommand.
pre=()
while [ $# -gt 0 ] && [ "${1#-}" != "$1" ]; do pre+=("$1"); shift; done
cmd="${1:-}"
if [ "$(uname -s)" != Darwin ] || { [ "$cmd" != build ] && [ "$cmd" != bundle ] && [ "$cmd" != dev ]; }; then
  exec tauri ${pre[@]+"${pre[@]}"} "$@"
fi
shift

# The sidecar is built for the same --target (Tauri's options only, not the cargo args after --).
sidecar_target=()
prev=""
for a in "$@"; do
  [ "$a" = -- ] && break
  case "$prev" in --target | -t) sidecar_target=(--target "$a") ;; esac
  case "$a" in --target=*) sidecar_target=(--target "${a#--target=}") ;; esac
  prev="$a"
done

extra=()
if [ "${SWITCHYARD_NO_SIDECAR:-}" = 1 ]; then
  echo "switchyard: SWITCHYARD_NO_SIDECAR=1: no claude-open sidecar in this $cmd (Open won't work)" >&2
elif scripts/build-claude-open.sh --if-stale ${sidecar_target[@]+"${sidecar_target[@]}"}; then
  extra=(--config "$root/app/tauri.sidecar.conf.json")
elif [ "$cmd" = dev ]; then
  echo "switchyard: claude-open could not be built (above); dev runs without the sidecar" >&2
else
  echo "switchyard: claude-open could not be built (above). Fix that, or set SWITCHYARD_NO_SIDECAR=1 to build without it" >&2
  exit 1
fi

if [ "$cmd" = dev ]; then
  exec tauri ${pre[@]+"${pre[@]}"} dev ${extra[@]+"${extra[@]}"} "$@"
fi

started=$(mktemp)
trap 'rm -f "$started"' EXIT
tauri ${pre[@]+"${pre[@]}"} "$cmd" ${extra[@]+"${extra[@]}"} "$@"

target="${CARGO_TARGET_DIR:-$root/target}"
apps=()
shopt -s nullglob
for a in "$target"/{release,debug}/bundle/macos/*.app "$target"/*/{release,debug}/bundle/macos/*.app; do
  if [ "$a/Contents/Info.plist" -nt "$started" ]; then apps+=("$a"); fi
done
dmgs=()
for d in "$target"/{release,debug}/bundle/dmg/*.dmg "$target"/*/{release,debug}/bundle/dmg/*.dmg; do
  if [ "$d" -nt "$started" ]; then dmgs+=("$d"); fi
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
for d in ${dmgs[@]+"${dmgs[@]}"}; do
  echo "switchyard: warning: $d holds the app as it was before signing; install from the signed .app" >&2
done
