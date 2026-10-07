#!/bin/bash
# Signs a built "Switchyard S2.app" with the self-signed identity in signing/ (setup-signing.sh). Mirrors what
# the Tauri bundler does when given an identity: the sidecar gets the same entitlements and hardened runtime
# as the main binary (tauri-bundler marks externalBin targets is_an_executable).
#
# Signer: rcodesign (apple-codesign, built into .tools/ by build-all.sh) reading signing/key.pem + cert.pem
# directly. Apple's codesign answers "no identity found" for the same identity in a dedicated keychain file
# that is neither on the search list nor trusted, and changing either is off limits for this spike.
# The designated requirement is rcodesign's default, the same form codesign uses for a non-Apple chain:
#   identifier "<id>" and certificate root = H"<sha1 of the cert>"   -> same cert => same DR.
#
# Usage: ./sign-bundle.sh "<path>/Switchyard S2.app"
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
APP="$1"
RC="$HERE/.tools/bin/rcodesign"
SIDECAR_REL="Contents/MacOS/claude-open"
# The identifier codesign picks for the sidecar by default: CFBundleIdentifier of its embedded __info_plist.
SIDECAR_ID="$(otool -X -s __TEXT __info_plist "$APP/$SIDECAR_REL" | cut -f2 | xxd -r -p 2>/dev/null \
    | plutil -extract CFBundleIdentifier raw - 2>/dev/null || echo claude-open)"

"$RC" sign --pem-file "$HERE/signing/key.pem" --pem-file "$HERE/signing/cert.pem" --timestamp-url none \
    --code-signature-flags runtime --entitlements-xml-file "$HERE/src-tauri/entitlements.plist" \
    --binary-identifier "$SIDECAR_REL:$SIDECAR_ID" "$APP" >/dev/null 2>&1

echo "signed: $APP"
echo "cert SHA-1: $(/usr/local/bin/openssl x509 -in "$HERE/signing/cert.pem" -outform der | shasum -a 1 | cut -d' ' -f1)"
for p in "$APP" "$APP/$SIDECAR_REL"; do
    echo "--- ${p#"$APP"}"
    codesign -dvvv -r- "$p" 2>&1 | grep -E '^(Identifier|CodeDirectory|CDHash|Authority|designated)' || true
    codesign -d --entitlements - --xml "$p" 2>/dev/null | grep -o 'com.apple.security[a-z.-]*' || echo "(no entitlements)"
done
echo "--- codesign --verify --deep --strict"
codesign --verify --deep --strict -v "$APP" 2>&1 || true
