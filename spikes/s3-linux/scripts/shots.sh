#!/usr/bin/env bash
# Screenshots on GNOME 46 Wayland. Apps can't capture the screen themselves there (the Shell's
# screenshot D-Bus API is restricted), so use GNOME's own shortcuts, then let this script collect:
#   Alt+Print     the focused window only, saved at once   <- use this for every app window
#   Shift+Print   the whole screen, saved at once          <- only for the tray menu (cropped below)
# GNOME saves to ~/Pictures/Screenshots/ ("Screenshot From ....png"; the folder name follows the
# locale). This copies the newest N there into screenshots/ under the names you give, oldest first,
# and crops any name starting with "tray" to the top-right corner (top bar + menu), so the rest of
# the screen (terminal prompt with user@host, other windows) isn't kept. Look at every image before
# handing it back. screenshots/ is git-ignored until then.
#   scripts/shots.sh panel-deck panel-starship dashboard-home dashboard-project tray-menu
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
SRC="${SCREENSHOTS_DIR:-$(xdg-user-dir PICTURES 2>/dev/null || echo "$HOME/Pictures")/Screenshots}"
[ $# -gt 0 ] || { sed -n 2,11p "$0"; exit 2; }
mkdir -p "$HERE/screenshots"
mapfile -t files < <(ls -1t "$SRC"/*.png 2>/dev/null | head -n $# | tac)
[ ${#files[@]} -eq $# ] || { echo "found ${#files[@]} screenshots in $SRC, need $#" >&2; exit 1; }
i=0
for name in "$@"; do
  cp -v "${files[$i]}" "$HERE/screenshots/$name.png"
  case "$name" in tray*) python3 "$HERE/scripts/crop_png.py" "$HERE/screenshots/$name.png" ;; esac
  i=$((i + 1))
done
echo "Now open screenshots/ and check each image shows only the app (no prompt, names or other windows)."
