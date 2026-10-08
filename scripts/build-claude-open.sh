#!/usr/bin/env bash
# build-claude-open.sh: builds session-tiles' claude-open, the macOS Open sidecar (spec §3, §7; S2), into
# app/binaries/claude-open-<host triple>, the name Tauri's externalBin expects. macOS only.
#
#   scripts/build-claude-open.sh [--if-stale]
#
# --if-stale skips the build when app/binaries already holds a binary built from the same pin and patch
# (its .stamp file matches). `npm run tauri build|dev` runs it that way (scripts/tauri.sh).
#
# Source: the tag and commit pinned in scripts/session-tiles.json, exported with `git archive` (the source
# tree is never touched) from $SESSION_TILES_REPO, else ~/Projects/session-tiles when it has the tag, else a
# shallow clone of the pinned URL (a public repo, which is how CI gets it). The tag must resolve to the
# pinned commit and include the disclaim fix (spec §8).
#
# Identity: Sources/ClaudeOpen/Info.plist is linked into the binary's __TEXT,__info_plist and bound into
# its signature. At the tag it carries Session Tiles' bundle id, name and usage string, the same as the
# claude-open inside SessionTiles.app, so a fallback Allow could land on Session Tiles' Automation record.
# The exported copy is patched to a Switchyard-owned identity before linking; scripts/sign-macos-app.sh
# signs the sidecar with the same identifier.
set -euo pipefail

[ "$(uname -s)" = Darwin ] || { echo "build-claude-open: macOS only" >&2; exit 1; }
root="$(cd "$(dirname "$0")/.." && pwd)"
pin="$root/scripts/session-tiles.json"
sidecar_id="com.artcar12.switchyard.claude-open"
sidecar_name="Switchyard Open"
sidecar_usage="Switchyard uses this helper to open each Claude session in the Claude account that owns it."

if_stale=0
case "${1:-}" in
  "") ;;
  --if-stale) if_stale=1 ;;
  *) echo "usage: scripts/build-claude-open.sh [--if-stale]" >&2; exit 2 ;;
esac

url=$(plutil -extract repo raw -o - "$pin")
tag=$(plutil -extract tag raw -o - "$pin")
commit=$(plutil -extract commit raw -o - "$pin")
triple=$(rustc -vV | sed -n 's/^host: //p')
out="$root/app/binaries/claude-open-$triple"
stamp_want="$commit $sidecar_id|$sidecar_name|$sidecar_usage"

if [ "$if_stale" = 1 ] && [ -x "$out" ] && [ "$(cat "$out.stamp" 2>/dev/null)" = "$stamp_want" ]; then
  echo "claude-open: up to date ($tag, ${commit:0:7}) -> app/binaries/claude-open-$triple" >&2
  exit 0
fi

work="$root/target/claude-open"
src="$work/src"
rm -rf "$work" && mkdir -p "$src"

tag_commit() { git -C "$1" rev-parse -q --verify "refs/tags/$tag^{commit}" 2>/dev/null; }
from=""
if [ -n "${SESSION_TILES_REPO:-}" ]; then
  from="$SESSION_TILES_REPO"
  tag_commit "$from" >/dev/null || { echo "build-claude-open: $from has no tag $tag" >&2; exit 1; }
elif [ -d "$HOME/Projects/session-tiles" ] && tag_commit "$HOME/Projects/session-tiles" >/dev/null; then
  from="$HOME/Projects/session-tiles"
fi
if [ -z "$from" ]; then
  echo "claude-open: cloning $url at $tag" >&2
  git -c advice.detachedHead=false clone --quiet --depth 1 --branch "$tag" "$url" "$work/clone"
  from="$work/clone"
fi
got=$(tag_commit "$from") || got=""
[ "$got" = "$commit" ] || { echo "build-claude-open: tag $tag is ${got:-missing} in $from, pinned $commit" >&2; exit 1; }
git -C "$from" archive "$commit" | tar -x -C "$src"
grep -q responsibility_spawnattrs_setdisclaim "$src/Sources/ClaudeOpen/main.swift" \
  || { echo "build-claude-open: $tag lacks the disclaim fix" >&2; exit 1; }

plist="$src/Sources/ClaudeOpen/Info.plist"
plutil -replace CFBundleIdentifier -string "$sidecar_id" "$plist"
plutil -replace CFBundleName -string "$sidecar_name" "$plist"
plutil -replace NSAppleEventsUsageDescription -string "$sidecar_usage" "$plist"

echo "claude-open: swift build ($tag, ${commit:0:7}, from $from)" >&2
(cd "$src" && swift build -c release --product ClaudeOpen >/dev/null)
bin="$(cd "$src" && swift build -c release --show-bin-path)/ClaudeOpen"

# The embedded plist must carry the patched identity and nothing of Session Tiles'.
embedded=$(launchctl plist __TEXT,__info_plist "$bin")
echo "$embedded" | grep -q "\"CFBundleIdentifier\" = \"$sidecar_id\";" \
  || { echo "build-claude-open: embedded Info.plist not patched:" >&2; echo "$embedded" >&2; exit 1; }
if echo "$embedded" | grep -qi 'SessionTiles\|Session Tiles'; then
  echo "build-claude-open: embedded Info.plist still mentions Session Tiles:" >&2; echo "$embedded" >&2; exit 1
fi

mkdir -p "$root/app/binaries"
rm -f "$out.stamp"
cp "$bin" "$out"
printf '%s\n' "$stamp_want" > "$out.stamp"
rm -rf "$work"
echo "claude-open: $tag (${commit:0:7}) -> app/binaries/claude-open-$triple" >&2
echo "$embedded" >&2
