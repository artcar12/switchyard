#!/bin/sh
# Type-check the plugin host, the SDK, the test plugins and the first-party plugins with the Deno the host runs on
# (scripts/fetch-deno.sh), switchyard:sdk mapped as the host maps it. CI runs this on macOS.
set -eu
root=$(cd "$(dirname "$0")/.." && pwd)
deno=${SWITCHYARD_DENO:-$("$root/scripts/fetch-deno.sh")}
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cat >"$tmp/map.json" <<JSON
{"imports": {"switchyard:sdk": "file://$root/plugins/sdk/mod.ts", "switchyard:sdk-runtime": "file://$root/plugins/sdk/runtime.ts"}}
JSON
export DENO_DIR="$tmp/deno" DENO_NO_UPDATE_CHECK=1 NO_COLOR=1
"$deno" check --no-remote --no-npm --no-config --no-lock --import-map="$tmp/map.json" \
  "$root/plugins/host/main.ts" "$root/plugins/sdk/mod.ts" "$root/plugins/sdk/runtime.ts" \
  "$root"/plugins/test/*/plugin.ts "$root"/plugins/first-party/*/plugin.ts
echo "deno check: ok"
