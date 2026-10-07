#!/usr/bin/env bash
# Pre-flight on a non-Linux dev machine: builds the S3 app in an ubuntu:24.04 container with
# setup.sh's packages and runs it under Xvfb (X11, software rendering, no tray host), saving logs,
# a CPU sample and screenshots into results/docker/. Proves the build and that WebKitGTK 4.1 renders
# the pages; says nothing about GNOME Wayland, the tray or real CPU (that's the Latitude's job).
#   scripts/docker-verify.sh            build + render run
#   scripts/docker-verify.sh build      build only
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
MODE="${1:-render}"
mkdir -p "$HERE/results/docker"
docker run --rm --platform linux/amd64 \
  -v "$HERE:/src:ro" -v "$HERE/results/docker:/out" \
  -v s3linux-cargo:/root/.cargo -v s3linux-rustup:/root/.rustup -v s3linux-target:/work/app/target \
  -v s3linux-apt:/var/cache/apt/archives \
  -e MODE="$MODE" ubuntu:24.04 bash -euo pipefail -c '
    rm -f /etc/apt/apt.conf.d/docker-clean
    mkdir -p /work/app && cp -r /src/ui /src/scripts /work/
    cp -r /src/app/Cargo.toml /src/app/Cargo.lock /src/app/build.rs /src/app/tauri.conf.json /src/app/src /src/app/icons /work/app/
    cd /work
    bash scripts/setup.sh apt > /out/apt.log 2>&1 || { tail -30 /out/apt.log; exit 1; }
    bash scripts/setup.sh rust > /out/rustup.log 2>&1
    . /root/.cargo/env
    rustc --version | tee /out/build.txt
    dpkg-query -W -f="libwebkit2gtk-4.1-0 \${Version}\n" libwebkit2gtk-4.1-0 | tee -a /out/build.txt
    ( cd app && cargo build --release 2>&1 | tail -3 ) | tee -a /out/build.txt
    echo "linked libs:" >> /out/build.txt
    ldd app/target/release/s3-linux | grep -Ei "webkit|gtk-3|appindicator|xdo|ssl" | sed "s/ (0x.*//" >> /out/build.txt
    ls -la app/target/release/s3-linux | tee -a /out/build.txt
    [ "$MODE" = build ] && exit 0

    DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends xvfb xauth imagemagick dbus dbus-x11 python3 procps > /out/apt-test.log 2>&1
    export LIBGL_ALWAYS_SOFTWARE=1 NO_AT_BRIDGE=1
    Xvfb :99 -screen 0 1280x900x24 & sleep 2
    export DISPLAY=:99
    eval "$(dbus-launch --sh-syntax)"
    shoot() { # name, app flags...   (SHOOT_ENV="VAR=1 ..." adds env vars)
      local name=$1; shift
      env ${SHOOT_ENV:-} app/target/release/s3-linux --no-tray "$@" > "/out/$name.log" 2>&1 &
      local pid=$!; sleep 10
      import -window root "/out/$name.png"
      case $name in panel-deck*) python3 scripts/cpu60.py --seconds 20 --label "docker-xvfb-$name" > "/out/cpu-$name.txt" 2>&1 || true;; esac
      kill $pid 2>/dev/null; wait $pid 2>/dev/null || true
    }
    shoot panel-deck --page panel --skin deck --pos 0,0
    shoot panel-starship --page panel --skin starship --pos 0,0
    shoot dashboard --page dashboard
    # Fallbacks (no GPU here: the animated panel may not paint with the default renderer).
    SHOOT_ENV="WEBKIT_DISABLE_DMABUF_RENDERER=1" shoot panel-deck-nodmabuf --page panel --skin deck --pos 0,0
    SHOOT_ENV="WEBKIT_DISABLE_COMPOSITING_MODE=1" shoot panel-deck-nocomp --page panel --skin deck --pos 0,0
    # cpu-all.sh end to end (probe => OK expected), then against a page that ignores the contract
    # (the dashboard as --skins-url: expect "probe ... => MISMATCH" and exit 3).
    bash scripts/cpu-all.sh --only "deck static" > /out/cpu-all.txt 2>&1 || echo "cpu-all exit $?" >> /out/cpu-all.txt
    bash scripts/cpu-all.sh --skins-url dashboard/index.html --only deck > /out/cpu-all-mismatch.txt 2>&1 || echo "cpu-all exit $?" >> /out/cpu-all-mismatch.txt
    cp results/cpu-summary.txt /out/cpu-summary.txt
    # Window-test sequence (no window manager here, so only the log flow means anything).
    timeout 70 app/target/release/s3-linux --page panel --no-tray --window-test --quit-after 55 > /out/window-test.log 2>&1 || true
    echo done
  '
echo "results in $HERE/results/docker/"
