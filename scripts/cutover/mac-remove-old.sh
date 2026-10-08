#!/usr/bin/env bash
# mac-remove-old.sh: phase 8 step 1 (spec §5). Stops the old Mac services, ccsessiond and
# ccdash-uplink (launchd user agents), and moves their plists out of ~/Library/LaunchAgents into
# ~/Library/LaunchAgents.switchyard-cutover/, so they don't come back at login. Nothing is
# deleted: their code, state and logs stay where they are, and undoing it is moving the plists
# back and `launchctl bootstrap gui/$(id -u) <plist>`.
#
#   scripts/cutover/mac-remove-old.sh            # dry run: shows what it would do
#   scripts/cutover/mac-remove-old.sh --apply    # stop both agents and move their plists aside
set -euo pipefail

LABELS=(com.github.artcar12.ccsessiond com.github.artcar12.ccdash-uplink)
AGENTS="$HOME/Library/LaunchAgents"
ASIDE="$HOME/Library/LaunchAgents.switchyard-cutover"
DOMAIN="gui/$(id -u)"

apply=0
case "${1:-}" in
  --apply) apply=1 ;;
  "") ;;
  *) echo "usage: $0 [--apply]" >&2; exit 2 ;;
esac

state() {
  for l in "${LABELS[@]}"; do
    local loaded=no plist=absent
    launchctl print "$DOMAIN/$l" >/dev/null 2>&1 && loaded=yes
    [ -f "$AGENTS/$l.plist" ] && plist=present
    [ -f "$ASIDE/$l.plist" ] && plist="$plist, set aside"
    printf '  %-36s loaded=%s plist=%s\n' "$l" "$loaded" "$plist"
  done
}

echo "before:"
state

if [ "$apply" -eq 0 ]; then
  echo
  echo "dry run; with --apply it would run:"
  for l in "${LABELS[@]}"; do
    launchctl print "$DOMAIN/$l" >/dev/null 2>&1 && echo "  launchctl bootout $DOMAIN/$l"
    [ -f "$AGENTS/$l.plist" ] && echo "  mv $AGENTS/$l.plist $ASIDE/"
  done
  exit 0
fi

mkdir -p "$ASIDE"
for l in "${LABELS[@]}"; do
  if launchctl print "$DOMAIN/$l" >/dev/null 2>&1; then
    echo "stopping $l"
    launchctl bootout "$DOMAIN/$l" || true
  fi
  if [ -f "$AGENTS/$l.plist" ]; then
    mv "$AGENTS/$l.plist" "$ASIDE/"
  fi
done

# bootout can return before launchd has removed the service; give it up to 5 s.
for _ in 1 2 3 4 5 6 7 8 9 10; do
  pending=0
  for l in "${LABELS[@]}"; do
    launchctl print "$DOMAIN/$l" >/dev/null 2>&1 && pending=1
  done
  [ "$pending" -eq 0 ] && break
  sleep 0.5
done

echo
echo "after:"
state

failed=0
for l in "${LABELS[@]}"; do
  if launchctl print "$DOMAIN/$l" >/dev/null 2>&1; then
    echo "$l is still loaded" >&2
    failed=1
  fi
done
exit "$failed"
