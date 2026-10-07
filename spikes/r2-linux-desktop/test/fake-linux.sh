#!/usr/bin/env bash
# Smoke test of collect.py's Linux path in an ubuntu:24.04 container, against a FAKE desktop install:
# fake records under ~/.config/Claude, a fake live file, a fake process tree (main + --type helper +
# CLI child), a fake claude:// .desktop file, a hostname containing the username, and a fake
# xdg-open that leaves a child holding its stdio (as gio does on a cold start). Runs collect, then
# deeplink with the app "running" and again "cold". Proves the script runs, scrubs and doesn't hang
# on Linux; says nothing about the real desktop beta. Output: test/out-fake/ (git-ignored).
set -euo pipefail
HERE="$(cd "$(dirname "$0")/.." && pwd)"
rm -rf "$HERE/test/out-fake"; mkdir -p "$HERE/test/out-fake"
docker run --rm --platform linux/amd64 --hostname tester-Latitude-5440 -v "$HERE:/r2:ro" -v "$HERE/test/out-fake:/out" ubuntu:24.04 bash -euo pipefail -c '
  apt-get update -qq >/dev/null && DEBIAN_FRONTEND=noninteractive apt-get install -y -qq python3 procps >/dev/null
  useradd -m tester; mkdir -p /opt/Claude
  install -m 755 /r2/test/fake_opener.py /usr/local/bin/xdg-open
  mkdir -p /home/tester/.local/bin && chown -R tester /home/tester
  su tester -c "cd ~ && mkdir -p /tmp/out/subdir && python3 /r2/test/fake_setup.py && sleep 1 && python3 /r2/collect.py --out /tmp/out --scrub secret-client"
  for state in running cold; do
    [ $state = cold ] && { pkill -f /opt/Claude/claude || true; sleep 1; }
    start=$(date +%s)
    printf "0\n\ny\nfake run\n" | su tester -c "timeout 60 python3 /r2/collect.py deeplink --out /tmp/out" > /tmp/dl-$state.txt 2>&1 || echo "deeplink $state FAILED rc=$?"
    echo "deeplink $state took $(( $(date +%s) - start )) s"
  done
  cp -r /tmp/out/. /out/
'
echo "--- leak check (expect nothing):"
grep -rniE "PRIVATE|secret|someone@|tester|latitude|client-crm|API_TOKEN|acme|type=py" "$HERE/test/out-fake" || echo "none"
echo "--- deeplink files:"
cat "$HERE"/test/out-fake/deeplink-*.md
