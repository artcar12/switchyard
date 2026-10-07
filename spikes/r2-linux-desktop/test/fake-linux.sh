#!/usr/bin/env bash
# Smoke test of collect.py's Linux path in an ubuntu:24.04 container, against a FAKE desktop install:
# fake records under ~/.config/Claude, a fake live file, a fake process tree (main + --type helper +
# CLI child) and a fake claude:// .desktop file. Proves the script runs and scrubs on Linux; says
# nothing about the real desktop beta. Output: test/out-fake/ (git-ignored).
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
rm -rf "$HERE/test/out-fake"; mkdir -p "$HERE/test/out-fake"
docker run --rm --platform linux/amd64 -v "$HERE:/r2:ro" -v "$HERE/test/out-fake:/out" ubuntu:24.04 bash -euo pipefail -c '
  apt-get update -qq >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq python3 procps >/dev/null
  useradd -m tester; mkdir -p /opt/Claude
  mkdir -p /home/tester/.local/bin && chown -R tester /home/tester
  su tester -c "cd ~ && mkdir -p /tmp/out/subdir && python3 /r2/test/fake_setup.py && sleep 1 && python3 /r2/collect.py --out /tmp/out --scrub secret-client"
  cp -r /tmp/out/. /out/
'
echo "--- leak check (expect nothing):"
grep -rniE "PRIVATE|secret|someone@|tester|client-crm|API_TOKEN|acme|type=py" "$HERE/test/out-fake" || echo "none"
