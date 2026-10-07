#!/bin/bash
# Creates a stable local self-signed code-signing identity in a DEDICATED keychain file under signing/
# (gitignored). Does not touch the login keychain, the keychain search list, the default keychain or any
# trust settings: Security.framework adds a newly created keychain to the search list only if it is the
# login or System keychain (StorageManager.cpp shouldAddToSearchList, rdar://13529331). This script checks
# that by snapshotting the search list and default keychain before and after.
# Idempotent: an existing identity is kept (that is the point: rebuilds reuse it).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
D="$HERE/signing"
KC="$D/s2-signing.keychain-db"
NAME="Switchyard S2 Local Signing"
OPENSSL="${OPENSSL:-/usr/local/bin/openssl}"   # OpenSSL 3 (needs -legacy for a p12 macOS can import)

if [ -f "$KC" ]; then
    echo "identity exists: $KC"
    security find-identity -p codesigning "$KC"
    exit 0
fi
mkdir -p "$D" && chmod 700 "$D"
PW="$("$OPENSSL" rand -hex 16)"
printf '%s' "$PW" > "$D/keychain-password" && chmod 600 "$D/keychain-password"

before="$(security list-keychains -d user; echo ---; security default-keychain -d user)"

"$OPENSSL" req -x509 -newkey rsa:2048 -nodes -days 3650 \
    -keyout "$D/key.pem" -out "$D/cert.pem" -subj "/CN=$NAME" \
    -addext "basicConstraints=critical,CA:false" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" 2>/dev/null
chmod 600 "$D/key.pem"
"$OPENSSL" pkcs12 -export -legacy -inkey "$D/key.pem" -in "$D/cert.pem" -name "$NAME" \
    -out "$D/identity.p12" -passout "pass:$PW"

security create-keychain -p "$PW" "$KC"
security set-keychain-settings "$KC"               # this keychain only: no auto-lock timeout
security unlock-keychain -p "$PW" "$KC"
security import "$D/identity.p12" -k "$KC" -f pkcs12 -P "$PW" -T /usr/bin/codesign
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$PW" "$KC" >/dev/null
rm -f "$D/identity.p12"

after="$(security list-keychains -d user; echo ---; security default-keychain -d user)"
if [ "$before" != "$after" ]; then
    echo "WARNING: keychain search list or default keychain changed" >&2
    echo "before: $before" >&2; echo "after: $after" >&2
    exit 1
fi
echo "search list and default keychain unchanged:"
echo "$after"
echo "cert SHA-1: $("$OPENSSL" x509 -in "$D/cert.pem" -noout -fingerprint -sha1 | sed 's/.*=//; s/://g')"
security find-identity -p codesigning "$KC"
