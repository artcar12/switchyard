#!/usr/bin/env bash
# Screenshots on GNOME 46 Wayland. Apps can't capture the screen themselves there (the Shell's
# screenshot D-Bus API is restricted), so use GNOME's own shortcuts, then let this script collect:
#   Alt+Print     the focused window, saved at once   <- use this one, per window
#   Shift+Print   the whole screen, saved at once
#   Print         the interactive screenshot UI
# GNOME saves to ~/Pictures/Screenshots/ ("Screenshot From ....png"; the folder name follows the
# locale). This copies the newest N there into screenshots/ under the names you give, oldest first:
#   scripts/shots.sh deck starship dashboard-home dashboard-projects tray-menu
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
SRC="${SCREENSHOTS_DIR:-$(xdg-user-dir PICTURES 2>/dev/null || echo "$HOME/Pictures")/Screenshots}"
[ $# -gt 0 ] || { sed -n 2,9p "$0"; exit 2; }
mkdir -p "$HERE/screenshots"
mapfile -t files < <(ls -1t "$SRC"/*.png 2>/dev/null | head -n $# | tac)
[ ${#files[@]} -eq $# ] || { echo "found ${#files[@]} screenshots in $SRC, need $#" >&2; exit 1; }
i=0
for name in "$@"; do
  cp -v "${files[$i]}" "$HERE/screenshots/$name.png"
  i=$((i + 1))
done
