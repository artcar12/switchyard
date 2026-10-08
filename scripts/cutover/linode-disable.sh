#!/usr/bin/env bash
# linode-disable.sh: phase 8 step 2 (spec §5). Stops and disables the old dashboard stack on the
# Linode: the `ccdash-server` and `cloudflared` systemd units. Keeps everything else: the data
# (/var/lib/ccdash), the config (/etc/ccdash, /etc/cloudflared), the code (/opt/ccdash), the
# ccdash user, the unit files and the host hardening (firewall, sshd, unattended upgrades) are
# not touched, so re-enabling is `systemctl enable --now ccdash-server cloudflared`.
#
# Run as root on the Linode. Copy it over first, e.g. `scp scripts/cutover/linode-disable.sh <host>:`.
#
#   sudo bash linode-disable.sh            # dry run: shows what it would do, changes nothing
#   sudo bash linode-disable.sh --apply    # stop and disable both units
#
# Before and after, it prints each unit's state and a fingerprint of the kept paths (file count,
# total bytes, newest mtime), so the output shows the data was left alone. It prints no file
# contents.
set -euo pipefail

UNITS=(ccdash-server cloudflared)
KEPT=(/var/lib/ccdash /etc/ccdash /etc/cloudflared /opt/ccdash)

apply=0
case "${1:-}" in
  --apply) apply=1 ;;
  "") ;;
  *) echo "usage: $0 [--apply]" >&2; exit 2 ;;
esac

if [ "$(id -u)" -ne 0 ]; then
  echo "run as root (sudo)" >&2
  exit 2
fi
command -v systemctl >/dev/null || { echo "systemctl not found" >&2; exit 2; }

units() {
  for u in "${UNITS[@]}"; do
    if systemctl cat "$u" >/dev/null 2>&1; then
      printf '  %-14s active=%s enabled=%s\n' "$u" \
        "$(systemctl is-active "$u" 2>/dev/null || true)" \
        "$(systemctl is-enabled "$u" 2>/dev/null || true)"
    else
      printf '  %-14s (no such unit)\n' "$u"
    fi
  done
}

fingerprint() {
  for p in "${KEPT[@]}"; do
    if [ -e "$p" ]; then
      # files, bytes, newest mtime (epoch seconds); names and contents are not printed
      find "$p" -type f -printf '%s %T@\n' 2>/dev/null \
        | awk -v p="$p" '{n++; b+=$1; if ($2>m) m=$2} END {printf "  %-18s files=%d bytes=%d newest=%d\n", p, n, b, m}'
    else
      printf '  %-18s (absent)\n' "$p"
    fi
  done
}

echo "before:"
units
fingerprint
before=$(fingerprint)

if [ "$apply" -eq 0 ]; then
  echo
  echo "dry run; with --apply it would run:"
  for u in "${UNITS[@]}"; do
    systemctl cat "$u" >/dev/null 2>&1 && echo "  systemctl disable --now $u"
  done
  exit 0
fi

echo
for u in "${UNITS[@]}"; do
  if systemctl cat "$u" >/dev/null 2>&1; then
    echo "disabling $u"
    systemctl disable --now "$u"
  fi
done

echo
echo "after:"
units
fingerprint
after=$(fingerprint)

# The server is stopped, so its data can only have changed if something else wrote to it.
if [ "$before" != "$after" ]; then
  echo
  echo "note: a kept path's fingerprint changed between the two reads (see above)" >&2
fi

failed=0
for u in "${UNITS[@]}"; do
  if systemctl cat "$u" >/dev/null 2>&1 && systemctl is-active --quiet "$u"; then
    echo "$u is still active" >&2
    failed=1
  fi
done
exit "$failed"
