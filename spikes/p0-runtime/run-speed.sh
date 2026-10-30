#!/bin/sh
# The claude_index_speed corpus through the TS reader (SY-44.1 AC #5), naive and skip modes, with
# peak RSS, first with direct reads, then through a stand-in host; then the Rust test's line when
# cargo is there (its build output goes to stderr). The ~392 MB corpus is synthetic and removed
# afterwards, also on failure.
set -eu
cd "$(dirname "$0")"
if [ ! -x /usr/bin/time ]; then
  echo "needs /usr/bin/time (Ubuntu: the 'time' package)" >&2
  exit 1
fi
HOME_DIR="${TMPDIR:-/tmp}/switchyard-p0-speed"
rm -rf "$HOME_DIR"
trap 'rm -rf "$HOME_DIR"' EXIT
python3 -I gen_corpus.py "$HOME_DIR" >&2
REAL=$(cd "$HOME_DIR" && pwd -P)   # macOS TMPDIR is under the /var symlink; Deno checks some calls against the real path
export DENO_DIR="${TMPDIR:-/tmp}/switchyard-p0-work/deno_dir"
T="${TMPDIR:-/tmp}/switchyard-p0-time.txt"
for mode in naive skip; do
  if [ "$(uname -s)" = Darwin ]; then
    /usr/bin/time -l -o "$T" bin/deno run --quiet --no-prompt --no-config --allow-read="$REAL,." speed_main.ts "$REAL" "$mode"
    rss=$(awk '/maximum resident set size/ {print int($1/1048576)}' "$T")
  else
    /usr/bin/time -v -o "$T" bin/deno run --quiet --no-prompt --no-config --allow-read="$REAL,." speed_main.ts "$REAL" "$mode"
    rss=$(awk -F: '/Maximum resident set size/ {print int($2/1024)}' "$T")
  fi
  echo "{\"mode\": \"$mode\", \"peak_rss_mb\": $rss}"
done
# The same index with every file fetched through a stand-in host (design §5: no direct reads).
for wire in json bin; do
  for mode in naive skip; do
    python3 -I speed_host.py "$REAL" "$wire" "$mode"
  done
done
rm -rf "$HOME_DIR"
if command -v cargo >/dev/null; then
  (cd ../.. && cargo test --release -q -p switchyard-core --test claude_index_speed -- --ignored --nocapture | grep 'MB in') || echo 'cargo test failed; see stderr' >&2
fi
