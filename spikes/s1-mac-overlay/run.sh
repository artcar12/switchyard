#!/bin/bash
# Spike S1 panel driver.
#   ./run.sh build                     cargo build, wrap in a minimal .app (LSUIElement, like SessionTiles.app),
#                                      build the helper tools (target/tools/{respkids,wininfo,snap})
#   ./run.sh [djdeck|starship|both|blank]   build, then launch with `open -n -g` (its own responsible
#                                      process, not the terminal's); log target/s1.log, pid target/s1.pid
#   ./run.sh stop                      quit the panel started here
#   ./run.sh verdict                   judge the last run's event log (verdict.py)
#   ./run.sh check                     Arthur's behaviour check: launch, walk through the manual steps, verdict
# Env passed to the app: S1_STILL=1, S1_OPTS (nochase,steps), S1_POS="x,y", S1_AUTOSAVE=0.
set -euo pipefail
cd "$(dirname "$0")"
HERE=$(pwd)
APP=target/S1Overlay.app
CTL=target/s1.ctl

stop() {
  if [ -f target/s1.pid ] && kill -0 "$(cat target/s1.pid)" 2>/dev/null; then
    kill "$(cat target/s1.pid)"; echo "stopped pid $(cat target/s1.pid)"
  fi
  rm -f target/s1.pid
}

tool() { # tool <name> <source> <compile command...>: rebuild when missing or older than its source
  local out="target/tools/$1" src="$2"; shift 2
  if [ ! -x "$out" ] || [ "$src" -nt "$out" ]; then "$@" "$src" -o "$out"; fi
}

build() {
  cargo build --release --quiet
  mkdir -p "$APP/Contents/MacOS" target/tools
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
  tool respkids tools/respkids.c clang -O2
  tool wininfo tools/wininfo.swift swiftc -O
  tool snap tools/snap.swift swiftc -O
}

launch() {
  stop
  build
  [ -p "$CTL" ] || { rm -f "$CTL"; mkfifo "$CTL"; }
  rm -f target/s1.pid target/s1.log
  : > target/s1.log
  open -n -g --stdout "$HERE/target/s1.log" --stderr "$HERE/target/s1.log" \
    --env "S1_SKIN=${1:-djdeck}" --env "S1_STILL=${S1_STILL:-0}" --env "S1_OPTS=${S1_OPTS:-}" \
    --env "S1_POS=${S1_POS:-}" --env "S1_AUTOSAVE=${S1_AUTOSAVE:-1}" \
    --env "S1_PIDFILE=$HERE/target/s1.pid" --env "S1_CTL=$HERE/$CTL" --env "S1_WININFO=$HERE/target/tools/wininfo" \
    "$APP"
  for _ in $(seq 100); do [ -s target/s1.pid ] && break; sleep 0.1; done
  [ -s target/s1.pid ] || { echo "app did not start (no pid file); log:"; cat target/s1.log; exit 1; }
  echo "launched pid $(cat target/s1.pid), skin ${1:-djdeck}; log: $HERE/target/s1.log"
}

probe() { # probe <n>: ask the running app for a state probe (no-op if nobody reads the FIFO)
  python3 -c 'import os,sys
try:
    fd = os.open(sys.argv[1], os.O_WRONLY | os.O_NONBLOCK); os.write(fd, f"probe {sys.argv[2]}\n".encode()); os.close(fd)
except OSError as e: print("probe failed:", e)' "$CTL" "$1"
}

case "${1:-djdeck}" in
  build) build ;;
  stop) stop ;;
  verdict) python3 verdict.py target/s1.log ;;
  check)
    S1_AUTOSAVE=1 launch djdeck
    pause() { read -r -p "    ...then press Enter here. " _; }
    echo
    echo "S1 behaviour check. Steps marked [YOU] are yours; the app logs everything, the verdict judges it."
    echo "[YOU] 1. Click a Finder window so the menu bar says \"Finder\"."
    echo "[YOU] 2. Click one coloured tile in the panel (top-right). The menu bar must still say \"Finder\"."
    pause
    echo "[YOU] 3. Drag a Finder window so it overlaps the panel. The panel must stay on top."
    pause; probe 901; sleep 2
    echo "[YOU] 4. Switch to another Space (Ctrl+Right), check the panel is there, switch back (Ctrl+Left)."
    pause
    echo "[YOU] 5. Put any app in full screen (green button), check the panel shows over it,"
    echo "         then leave full screen."
    pause
    echo "[YOU] 6. Optional, looks: click the title text (SESSION DECK) to cycle the skins and compare"
    echo "         with SessionTiles. Leave it on any skin."
    pause
    sleep 1; stop; echo
    python3 verdict.py target/s1.log
    ;;
  djdeck|starship|both|blank) launch "$1" ;;
  *) echo "usage: $0 [build|stop|verdict|check|djdeck|starship|both|blank]"; exit 2 ;;
esac
