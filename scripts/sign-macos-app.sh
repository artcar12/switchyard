#!/usr/bin/env bash
# sign-macos-app.sh: signs a built Switchyard .app with the local key from scripts/setup-signing.sh (spec
# §7, S2), then checks the result. `npm run tauri build` runs it on macOS after bundling (scripts/tauri.sh).
#
#   scripts/sign-macos-app.sh <path>/Switchyard.app
#
# Signer: rcodesign with key.pem + cert.pem, no keychain. Hardened runtime and app/entitlements.plist
# (com.apple.security.automation.apple-events) go on the main executable and, scoped explicitly, on
# Contents/MacOS/claude-open: rcodesign's unscoped flags and entitlements reach only the main executable,
# not the nested Mach-O (S2). The sidecar's signing identifier is the bundle id that
# scripts/build-claude-open.sh patches into its embedded Info.plist. With one self-signed cert the
# designated requirement is `identifier "<id>" and certificate root = H"<cert SHA-1>"`, so the same key
# gives the same requirement on every rebuild.
#
# Exit 0 when signed and every check passes; 1 when a check fails; 2 on a usage or setup error.
set -euo pipefail

root="$(cd "$(dirname "$0")/.." && pwd)"
app="${1:-}"
[ -n "$app" ] && [ -d "$app/Contents/MacOS" ] || { echo "usage: scripts/sign-macos-app.sh <path>.app" >&2; exit 2; }
home="${SWITCHYARD_BUILD_HOME:-$HOME/.local/share/switchyard-build}"
key="$home/signing/key.pem"
cert="$home/signing/cert.pem"
[ -f "$key" ] && [ -f "$cert" ] || { echo "sign-macos-app: no key in $home/signing; run scripts/setup-signing.sh" >&2; exit 2; }
rc="${RCODESIGN:-}"
if [ -z "$rc" ]; then
  if [ -x "$home/bin/rcodesign" ]; then rc="$home/bin/rcodesign"; else rc="$(command -v rcodesign || true)"; fi
fi
[ -n "$rc" ] && [ -x "$rc" ] || { echo "sign-macos-app: rcodesign not found; run scripts/setup-signing.sh" >&2; exit 2; }
ent="$root/app/entitlements.plist"
sidecar_rel="Contents/MacOS/claude-open"
sidecar_id="com.artcar12.switchyard.claude-open"   # = CFBundleIdentifier patched by build-claude-open.sh

args=(sign --pem-file "$key" --pem-file "$cert" --timestamp-url none
  --code-signature-flags runtime --entitlements-xml-file "$ent")
targets=("$app")
if [ -f "$app/$sidecar_rel" ]; then
  args+=(--code-signature-flags "$sidecar_rel:runtime" --entitlements-xml-file "$sidecar_rel:$ent"
    --binary-identifier "$sidecar_rel:$sidecar_id")
  targets+=("$app/$sidecar_rel")
else
  echo "sign-macos-app: warning: no $sidecar_rel in the bundle (built without the sidecar)" >&2
fi
log=$(mktemp)
trap 'rm -f "$log"' EXIT
"$rc" "${args[@]}" "$app" >"$log" 2>&1 || { cat "$log" >&2; echo "sign-macos-app: rcodesign failed" >&2; exit 1; }

echo "signed: $app"
echo "cert SHA-1: $("${OPENSSL:-openssl}" x509 -in "$cert" -outform der | shasum -a 1 | cut -d' ' -f1)"
fail=0
for p in "${targets[@]}"; do
  echo "--- $(basename "$app")${p#"$app"}"
  info=$(codesign -dvvv -r- "$p" 2>&1)
  echo "$info" | grep -E '^(Identifier|CodeDirectory|Authority|designated)' || true
  got=$(codesign -d --entitlements - --xml "$p" 2>/dev/null | grep -o 'com\.apple\.security[a-z.-]*' || true)
  echo "entitlements: ${got:-(none)}"
  echo "$info" | grep -q 'flags=0x10000(runtime)' || { echo "sign-macos-app: ${p#"$app"}: not hardened" >&2; fail=1; }
  [ "$got" = com.apple.security.automation.apple-events ] \
    || { echo "sign-macos-app: ${p#"$app"}: apple-events entitlement missing" >&2; fail=1; }
done
echo "--- codesign --verify --deep --strict"
codesign --verify --deep --strict -v "$app" 2>&1 || fail=1
exit $fail
