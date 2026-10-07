#!/bin/bash
# Builds session-tiles' claude-open from a tag into src-tauri/binaries/claude-open-<triple>
# (the Tauri externalBin name). Exports the tag with `git archive`; the session-tiles tree is untouched.
# Usage: ./build-claude-open.sh [tag]   (default v0.1.0)
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
TAG="${1:-v0.1.0}"
REPO="${SESSION_TILES_REPO:-$HOME/Projects/session-tiles}"
TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"
SRC="$HERE/.build-claude-open"

rm -rf "$SRC" && mkdir -p "$SRC"
git -C "$REPO" archive "$TAG" | tar -x -C "$SRC"
COMMIT="$(git -C "$REPO" rev-parse "$TAG^{commit}")"
( cd "$SRC" && swift build -c release --product ClaudeOpen >/dev/null )
BIN="$(cd "$SRC" && swift build -c release --show-bin-path)/ClaudeOpen"
mkdir -p "$HERE/src-tauri/binaries"
cp "$BIN" "$HERE/src-tauri/binaries/claude-open-$TRIPLE"
grep -q responsibility_spawnattrs_setdisclaim "$SRC/Sources/ClaudeOpen/main.swift" || { echo "tag $TAG lacks the disclaim fix" >&2; exit 1; }
echo "claude-open $TAG ($COMMIT) -> src-tauri/binaries/claude-open-$TRIPLE"
shasum -a 256 "$HERE/src-tauri/binaries/claude-open-$TRIPLE"
