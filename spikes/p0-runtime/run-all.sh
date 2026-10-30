#!/bin/sh
# Every P0 idle measurement on this machine, one JSON line each (SY-44.1). About 16 minutes.
# Run it in the background or under nohup: it outlasts a 10-minute command limit.
# The four main cases run three times, interleaved, so noise shows as spread.
cd "$(dirname "$0")"
H="python3 -I harness.py"
$H --shape A --cold --secs 2 --settle 0
$H --shape A --secs 2 --settle 0
$H --shape B --flag --cold --secs 2 --settle 0
$H --shape B --flag --secs 2 --settle 0
for round in 1 2 3; do
  $H --shape A
  $H --shape B --flag
  $H --shape A --index-every 0
  $H --shape B --flag --index-every 0
done
$H --shape A --probe
$H --shape B --flag --probe
./probe-symlink.sh
# AC #2: shape B without --unstable-worker-options fails; record Deno's error.
$H --shape B --secs 1 --settle 0 2>&1 | grep -o "Unstable API[^\"]*" | head -1 | sed 's/^/{"no_flag_error": "/; s/$/"}/'
rm -rf "${TMPDIR:-/tmp}/switchyard-p0-work"
