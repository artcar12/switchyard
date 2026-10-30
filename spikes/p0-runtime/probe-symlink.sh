#!/bin/sh
# Why plugins get no file permission (SY-44.1): a Deno process granted read on a folder can read
# through a symlink in it that points outside it. Prints one JSON line.
set -eu
cd "$(dirname "$0")"
D="${TMPDIR:-/tmp}/switchyard-p0-symlink"
rm -rf "$D"
trap 'rm -rf "$D"' EXIT
mkdir -p "$D/granted"
echo "outside" > "$D/outside.txt"
ln -s "$D/outside.txt" "$D/granted/link"
REAL=$(cd "$D" && pwd -P)
got=$(bin/deno run --quiet --no-prompt --no-config --allow-read="$REAL/granted,." probe_read.ts "$REAL/granted/link" "$REAL/outside.txt" | tr '\n' ' ')
echo "{\"symlink_probe\": \"granted/link -> outside, then outside directly: $got\"}"
