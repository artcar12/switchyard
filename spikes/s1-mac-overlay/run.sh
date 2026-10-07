#!/bin/sh
# Spike S1: build, wrap in a minimal .app (LSUIElement, like SessionTiles.app), launch in the background.
#   ./run.sh [djdeck|starship|both|blank]   launch (log: target/s1.log, pid: target/s1.pid)
#   ./run.sh stop                           quit the panel started by this script
# Extra env passes through: S1_STILL=1 (no animations), S1_POS="x,y".
set -eu
cd "$(dirname "$0")"
APP=target/S1Overlay.app

stop() {
  if [ -f target/s1.pid ] && kill -0 "$(cat target/s1.pid)" 2>/dev/null; then
    kill "$(cat target/s1.pid)"; echo "stopped pid $(cat target/s1.pid)"
  fi
  rm -f target/s1.pid
}

if [ "${1:-}" = stop ]; then stop; exit 0; fi

# ./run.sh verdict: read the event log of the last run and judge the panel behaviour.
if [ "${1:-}" = verdict ]; then
  L=target/s1.log
  echo "--- events from $L"
  grep -E 'event |ui: click|before panel|after show: app' "$L" | cut -c1-220
  echo "---"
  fail=0
  if grep -qE 'BAD: app activated|S1 ITSELF WAS ACTIVATED' "$L"; then echo "FAIL: the panel's app became active (focus stolen)"; fail=1; fi
  if grep 'activeSpaceDidChange' "$L" | grep -qE 'panelVisible=false|onActiveSpace=false'; then echo "FAIL: panel missing on a Space"; fail=1; fi
  if grep -q 'ui: click tile' "$L"; then echo "ok: tile clicks reached the page"; else echo "CHECK: no tile click logged (did you click a tile?)"; fail=1; fi
  if grep -q 'activeSpaceDidChange' "$L"; then echo "ok: $(grep -c activeSpaceDidChange "$L") Space switch(es), panel visible on each"; else echo "CHECK: no Space switch logged"; fail=1; fi
  if grep -q 'didActivateApplication' "$L"; then echo "ok: other apps were activated while the panel stayed up: $(grep didActivateApplication "$L" | sed 's/.*frontmost=//' | sort -u | tr '\n' ';')"; fi
  [ $fail = 0 ] && echo "VERDICT: PASS" || echo "VERDICT: see FAIL/CHECK lines above"
  exit 0
fi
stop

cargo build --release --quiet
mkdir -p "$APP/Contents/MacOS"
cp target/release/s1-overlay "$APP/Contents/MacOS/s1-overlay"
cat > "$APP/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>dev.switchyard.spike.s1overlay</string>
  <key>CFBundleName</key><string>S1Overlay</string>
  <key>CFBundleExecutable</key><string>s1-overlay</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.0.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST

S1_SKIN="${1:-djdeck}" "$APP/Contents/MacOS/s1-overlay" > target/s1.log 2>&1 &
echo $! > target/s1.pid
echo "launched pid $(cat target/s1.pid), skin ${1:-djdeck}; log: $(pwd)/target/s1.log"
