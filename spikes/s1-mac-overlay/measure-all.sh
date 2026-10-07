#!/bin/bash
# Spike S1: the full idle-CPU suite. 9 panel rows x 3 reps x ~85 s, then the SessionTiles baseline:
# about 40 minutes. Needs: the screen unlocked the whole time, the top-right corner of the main screen
# uncovered (a small panel appears there for each rep and quits itself), and SessionTiles running
# (only for the last row; it is sampled, never touched).
# Stops at the first failure, including an INVALID row (measure.py exit 3), and always quits the panel.
# Output: target/measure-all.txt (also printed). S1_REPS=n changes the repeats.
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p target
OUT=target/measure-all.txt
exec > >(tee "$OUT") 2>&1
trap './run.sh stop >/dev/null 2>&1 || true' EXIT
# Keep the display awake while this script runs (a power assertion, released when it exits; no setting
# changes). A locked screen makes every row INVALID.
caffeinate -d -i -w $$ &

echo "# S1 measure-all $(date '+%Y-%m-%d %H:%M:%S')  $(sysctl -n machdep.cpu.brand_string), $(sysctl -n hw.ncpu) logical CPUs, macOS $(sw_vers -productVersion), git $(git rev-parse --short HEAD 2>/dev/null || echo '?')$(git diff --quiet -- . 2>/dev/null || echo '+dirty')"
./run.sh build

ST=$(pgrep -x SessionTiles | head -1 || true)
if [ -n "$ST" ]; then
  echo "# SessionTiles pid $ST is running during the panel rows; their probes fail the row if its window covers the panel."
  ./target/tools/wininfo "$ST" | grep -v reference || true
fi

if [ "${S1_ONLY_BASELINE:-0}" != 1 ]; then
  python3 measure.py skin blank
  python3 measure.py skin djdeck
  python3 measure.py skin starship
  python3 measure.py skin starship --opts steps
  python3 measure.py skin starship --opts nochase
  python3 measure.py skin both                    # criterion 2: both skins animating, 5 tiles, new chase
  python3 measure.py skin both --opts steps
  python3 measure.py skin djdeck --still
  python3 measure.py skin starship --still
fi

# Baseline: today's SessionTiles, alone (the spike panel is not running now). Its skin and tile count
# are whatever it shows; recorded here.
if [ -z "$ST" ] || ! kill -0 "$ST" 2>/dev/null; then
  echo "SessionTiles is not running: no baseline row. Start ~/Applications/SessionTiles.app and rerun with S1_ONLY_BASELINE=1."
  exit 4
fi
echo "# SessionTiles skin: $(defaults read com.arthurcarroll.SessionTiles skin 2>/dev/null || echo '?'); live session files by status:" \
  "$(python3 -c 'import json,glob,os,collections
c=collections.Counter()
for f in glob.glob(os.path.expanduser("~/.claude/sessions/*.json")):
    try: c[str(json.load(open(f)).get("status"))]+=1
    except Exception: c["unreadable"]+=1
print(dict(c))')"
python3 measure.py pid "SessionTiles (running, own skin and tiles)" "$ST"
