#!/bin/bash
# Builds everything the S2 run needs. Nothing here sends an Apple Event.
#   1. claude-open from the session-tiles tag      -> src-tauri/binaries/
#   2. the self-signed identity (kept if present)  -> signing/
#   3. rcodesign (if missing)                      -> .tools/bin/
#   4. two release bundles from the same source, differing only in S2_BUILD_TAG (A, then the "rebuild" B),
#      each signed with the same identity          -> out/A, out/B (+ signing.txt with DR and cdhash)
# Usage: ./build-all.sh [tags...]   (default: A B)
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.nvm/versions/node/v24.15.0/bin:$PATH"
TRIPLE="$(rustc -vV | sed -n 's/^host: //p')"

[ -f "src-tauri/binaries/claude-open-$TRIPLE" ] || ./build-claude-open.sh
./setup-signing.sh >/dev/null
[ -x .tools/bin/rcodesign ] || cargo install apple-codesign --locked --root "$HERE/.tools" --bin rcodesign
[ -d node_modules/@tauri-apps/cli ] || npm install --no-fund --no-audit

TAGS=("$@"); [ ${#TAGS[@]} -gt 0 ] || TAGS=(A B)
for T in "${TAGS[@]}"; do
    echo "== build $T"
    S2_BUILD_TAG="$T" npx tauri build --bundles app >/dev/null
    rm -rf "out/$T" && mkdir -p "out/$T"
    cp -R "src-tauri/target/release/bundle/macos/Switchyard S2.app" "out/$T/"
    ./sign-bundle.sh "$HERE/out/$T/Switchyard S2.app" | tee "out/$T/signing.txt"
    # Launch check, no Apple Events: info, consent probe (never asks), sidecar usage.
    rm -f "out/$T/launch.jsonl"
    open -n -W "$HERE/out/$T/Switchyard S2.app" --args --s2 --log "$HERE/out/$T/launch.jsonl" --step "launch-$T" info probe usage
    grep -q '"op":"usage"' "out/$T/launch.jsonl" || { echo "build $T did not launch" >&2; exit 1; }
done
