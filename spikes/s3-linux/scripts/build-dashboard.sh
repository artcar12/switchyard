#!/usr/bin/env bash
# Rebuilds ui/dashboard/ from claude-dash's web/ (read-only: it is copied to a temp dir first) and
# wires in ui/mock-api.js. The output is committed, so the Latitude never needs to run this.
#   CLAUDE_DASH=~/Projects/claude-dash scripts/build-dashboard.sh
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
SRC="${CLAUDE_DASH:-$HOME/Projects/claude-dash}/web"
OUT="$HERE/ui/dashboard"
TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

[ -f "$SRC/package.json" ] || { echo "no claude-dash web/ at $SRC" >&2; exit 1; }
rsync -a --exclude node_modules --exclude dist "$SRC/" "$TMP/web/"
if [ -d "$SRC/node_modules" ]; then ln -s "$SRC/node_modules" "$TMP/web/node_modules"; else (cd "$TMP/web" && npm ci); fi

# A classification test-pattern placeholder in claude-dash holds real-looking ticket ids; swap it
# for neutral ones so none land in this repo.
sed -i.bak -E "s/useState\('Fixes [^']*'\)/useState('Fixes ABC0001234, refs XYZ-12 and DEF0005678')/" \
  "$TMP/web/src/settings/Classification.tsx"

(cd "$TMP/web" && node node_modules/vite/bin/vite.js build --base ./ --outDir "$OUT" --emptyOutDir)

# Mock backend first (classic script, runs before the deferred module).
perl -0pi -e 's#<head>#<head>\n    <script src="../mock-api.js"></script>#' "$OUT/index.html"

echo "claude-dash web @ $(git -C "$SRC/.." log -1 --format='%h %cs' -- web 2>/dev/null || echo unknown)" > "$OUT/BUILT-FROM.txt"
echo "built $OUT"
