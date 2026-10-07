#!/bin/bash
# Builds session-tiles' claude-open from a tag into src-tauri/binaries/claude-open-<triple>
# (the Tauri externalBin name). Exports the tag with `git archive`; the session-tiles tree is untouched.
#
# The exported copy's Sources/ClaudeOpen/Info.plist (linked into the binary's __TEXT,__info_plist and bound
# into its signature) is patched first: the tag ships Session Tiles' bundle id, name and usage string, the
# same ones as the claude-open inside the installed SessionTiles.app. If the spike's fallback ran under
# that bundle id, TCC could match (and an Allow could rewrite) Session Tiles' Automation record.
# Usage: ./build-claude-open.sh [tag]   (default v0.1.0)
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
TAG="${1:-v0.1.0}"
REPO="${SESSION_TILES_REPO:-$HOME/Projects/session-tiles}"
TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
SRC="$HERE/.build-claude-open"
OUT="$HERE/src-tauri/binaries/claude-open-$TRIPLE"
SIDECAR_ID="com.artcar12.switchyard.s2spike.claude-open"     # sign-bundle.sh uses the same identifier
SIDECAR_NAME="Switchyard S2 Open"
SIDECAR_USAGE="Switchyard S2 Open (spike fallback) opens each Claude session in the Claude account that owns it."

rm -rf "$SRC" && mkdir -p "$SRC"
git -C "$REPO" archive "$TAG" | tar -x -C "$SRC"
COMMIT="$(git -C "$REPO" rev-parse "$TAG^{commit}")"
grep -q responsibility_spawnattrs_setdisclaim "$SRC/Sources/ClaudeOpen/main.swift" || { echo "tag $TAG lacks the disclaim fix" >&2; exit 1; }

PL="$SRC/Sources/ClaudeOpen/Info.plist"
plutil -replace CFBundleIdentifier -string "$SIDECAR_ID" "$PL"
plutil -replace CFBundleName -string "$SIDECAR_NAME" "$PL"
plutil -replace NSAppleEventsUsageDescription -string "$SIDECAR_USAGE" "$PL"

( cd "$SRC" && swift build -c release --product ClaudeOpen >/dev/null )
BIN="$(cd "$SRC" && swift build -c release --show-bin-path)/ClaudeOpen"
mkdir -p "$HERE/src-tauri/binaries"
cp "$BIN" "$OUT"

embedded="$(launchctl plist __TEXT,__info_plist "$OUT")"
echo "$embedded" | grep -q "\"CFBundleIdentifier\" = \"$SIDECAR_ID\"" || { echo "embedded Info.plist not patched:" >&2; echo "$embedded" >&2; exit 1; }
if echo "$embedded" | grep -qi 'SessionTiles\|Session Tiles'; then echo "embedded Info.plist still mentions Session Tiles" >&2; exit 1; fi
echo "claude-open $TAG ($COMMIT), Info.plist patched -> src-tauri/binaries/claude-open-$TRIPLE"
echo "$embedded"
shasum -a 256 "$OUT"
