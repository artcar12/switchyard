#!/bin/bash
# Signs a built "Switchyard S2.app" with the self-signed identity in signing/ (setup-signing.sh). Mirrors what
# the Tauri bundler does when given an identity (read from tauri-bundler source, not measured): the sidecar
# gets the same entitlements and hardened runtime as the main binary.
#
# Signer: rcodesign (apple-codesign, built into .tools/ by build-all.sh) reading signing/key.pem + cert.pem
# directly. Apple's codesign answers "no identity found" for the same identity in a dedicated keychain file
# that is neither on the search list nor trusted, and changing either is off limits for this spike.
#
# rcodesign's unscoped --code-signature-flags / --entitlements-xml-file reach only the main executable, not
# the nested Mach-O, so every sidecar setting is scoped to its bundle-relative path.
#
# The sidecar's signing identifier, com.artcar12.switchyard.s2spike.claude-open, matches the CFBundleIdentifier
# that build-claude-open.sh patches into its embedded __info_plist (CFBundleName "Switchyard S2 Open"). Neither
# is Session Tiles' com.arthurcarroll.SessionTiles.claude-open (the installed SessionTiles.app's claude-open),
# so whichever of the two TCC keys a non-bundled client by, the spike can't land on Session Tiles' record.
#
# DR = rcodesign's default, the form codesign uses for a single self-signed cert:
#   identifier "<id>" and certificate root = H"<sha1 of the cert>"   -> same cert => same DR.
#
# Usage: ./sign-bundle.sh "<path>/Switchyard S2.app"
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
APP="$1"
RC="$HERE/.tools/bin/rcodesign"
ENT="$HERE/src-tauri/entitlements.plist"
SIDECAR_REL="Contents/MacOS/claude-open"
SIDECAR_ID="com.artcar12.switchyard.s2spike.claude-open"

"$RC" sign --pem-file "$HERE/signing/key.pem" --pem-file "$HERE/signing/cert.pem" --timestamp-url none \
    --code-signature-flags "runtime" --entitlements-xml-file "$ENT" \
    --code-signature-flags "$SIDECAR_REL:runtime" --entitlements-xml-file "$SIDECAR_REL:$ENT" \
    --binary-identifier "$SIDECAR_REL:$SIDECAR_ID" "$APP" >/dev/null 2>&1

echo "signed: $APP"
echo "cert SHA-1: $(/usr/local/bin/openssl x509 -in "$HERE/signing/cert.pem" -outform der | shasum -a 1 | cut -d' ' -f1)"
fail=0
for p in "$APP" "$APP/$SIDECAR_REL"; do
    echo "--- ${p#"$APP"}"
    info="$(codesign -dvvv -r- "$p" 2>&1)"
    echo "$info" | grep -E '^(Identifier|CodeDirectory|CDHash|Authority|designated)' || true
    ent="$(codesign -d --entitlements - --xml "$p" 2>/dev/null | grep -o 'com.apple.security[a-z.-]*' || true)"
    echo "entitlements: ${ent:-(none)}"
    echo "$info" | grep -q 'flags=0x10000(runtime)' || { echo "ERROR: not hardened" >&2; fail=1; }
    [ "$ent" = com.apple.security.automation.apple-events ] || { echo "ERROR: apple-events entitlement missing" >&2; fail=1; }
done
echo "--- codesign --verify --deep --strict"
codesign --verify --deep --strict -v "$APP" 2>&1 || fail=1
exit $fail
