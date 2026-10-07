#!/bin/sh
# Spike S1: the full idle-CPU suite, 60 s per row (~10 min). The screen must be unlocked; a small panel
# appears in the top-right corner for each row and quits itself. Don't cover the top-right corner.
# Output: target/measure-all.txt (also printed).
set -u
cd "$(dirname "$0")"
OUT=target/measure-all.txt
mkdir -p target
{
  echo "# S1 measure-all $(date '+%Y-%m-%d %H:%M:%S')  $(sysctl -n machdep.cpu.brand_string), $(sysctl -n hw.ncpu) logical CPUs, macOS $(sw_vers -productVersion)"
  python3 measure.py skin blank
  python3 measure.py skin djdeck
  python3 measure.py skin starship
  python3 measure.py skin starship --opts steps
  python3 measure.py skin starship --opts nochase
  python3 measure.py skin both
  python3 measure.py skin djdeck --still
  ST=$(pgrep -x SessionTiles | head -1)
  if [ -n "$ST" ]; then python3 measure.py pid "SessionTiles (already running, its own skin and tiles)" "$ST"; else echo "SessionTiles not running: no baseline row"; fi
} 2>&1 | tee "$OUT"
