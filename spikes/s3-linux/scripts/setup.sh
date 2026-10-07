#!/usr/bin/env bash
# S3 setup on Ubuntu 24.04 (the Latitude).
#   scripts/setup.sh apt    needs sudo: the -dev packages from spec §7 (+ pkg-config, curl)
#   scripts/setup.sh rust   no sudo: rustup, stable toolchain, minimal profile, into ~/.cargo
#   scripts/setup.sh env    no sudo: records versions into results/env.txt
# Nothing is uploaded; apt and rustup download from their usual sources only.
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
SUDO=sudo; [ "$(id -u)" = 0 ] && SUDO=

# Spec §7 list, plus pkg-config (the -sys crates call it), curl and ca-certificates (for rustup).
# Not needed: libxdo-dev (Tauri 2 only links it with its linux-libxdo feature, off here).
PKGS=(build-essential pkg-config curl ca-certificates libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libssl-dev)

case "${1:-}" in
  apt)
    $SUDO apt-get update
    DEBIAN_FRONTEND=noninteractive $SUDO apt-get install -y --no-install-recommends "${PKGS[@]}"
    ;;
  rust)
    if command -v rustup >/dev/null; then rustup update stable; else
      curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
    fi
    echo 'Run: . "$HOME/.cargo/env"   (or open a new shell)'
    ;;
  env)
    mkdir -p "$HERE/results"
    out="$HERE/results/env.txt"
    {
      echo "# S3 environment, $(date -u +%FT%TZ)"
      . /etc/os-release; echo "os: $PRETTY_NAME"
      echo "kernel: $(uname -r) $(uname -m)"
      echo "cpu: $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2- | xargs) x $(nproc)"
      echo "gpu: $(lspci 2>/dev/null | grep -Ei 'vga|3d|display' | cut -d: -f3- | xargs || echo '?')"
      echo "session: XDG_SESSION_TYPE=${XDG_SESSION_TYPE:-?} XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP:-?} WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-?}"
      echo "gnome-shell: $(gnome-shell --version 2>/dev/null || echo '?')"
      for p in libwebkit2gtk-4.1-0 libwebkit2gtk-4.1-dev libayatana-appindicator3-1 libayatana-appindicator3-dev \
               gnome-shell-extension-appindicator gnome-shell-extension-ubuntu-dock libgtk-3-0t64 xdg-desktop-portal-gnome; do
        echo "pkg $p: $(dpkg-query -W -f='${Version}' "$p" 2>/dev/null || echo 'not installed')"
      done
      echo "extensions enabled:"; gnome-extensions list --enabled 2>/dev/null | sed 's/^/  /' || echo "  ?"
      echo "rustc: $(rustc --version 2>/dev/null || echo none)"
      echo "cargo: $(cargo --version 2>/dev/null || echo none)"
      echo "node: $(node --version 2>/dev/null || echo none)"
    } | tee "$out"
    echo "wrote $out"
    ;;
  *) sed -n 2,6p "$0"; exit 2 ;;
esac
