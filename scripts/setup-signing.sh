#!/usr/bin/env bash
# setup-signing.sh: one-time macOS setup for signing Switchyard builds (spec §7, S2). Run once per Mac.
#
#   scripts/setup-signing.sh
#
# 1. A stable local self-signed code-signing key, as PEM files: $SWITCHYARD_BUILD_HOME/signing/key.pem and
#    cert.pem (default ~/.local/share/switchyard-build, outside the repo; key.pem is mode 600). No keychain,
#    trust setting or keychain search list is read or changed: Apple's codesign can't use an identity that
#    is untrusted and off the search list (S2), so the post-build step signs with rcodesign and these files.
#    An existing key is kept: the same key on every rebuild keeps the designated requirement, so TCC's
#    Automation consent survives a rebuild.
# 2. rcodesign (apple-codesign), if neither $RCODESIGN nor one on PATH is there:
#    cargo install into $SWITCHYARD_BUILD_HOME/bin.
#
# scripts/sign-macos-app.sh (run by `npm run tauri build` on macOS) uses both.
set -euo pipefail

[ "$(uname -s)" = Darwin ] || { echo "setup-signing: macOS only" >&2; exit 1; }
home="${SWITCHYARD_BUILD_HOME:-$HOME/.local/share/switchyard-build}"
d="$home/signing"
name="Switchyard Local Signing"
openssl="${OPENSSL:-openssl}"
rcodesign_version=0.29.0

if [ -f "$d/key.pem" ] && [ -f "$d/cert.pem" ]; then
  echo "key exists: $d"
else
  mkdir -p "$d" && chmod 700 "$d"
  (umask 077 && "$openssl" req -x509 -newkey rsa:2048 -nodes -days 3650 \
    -keyout "$d/key.pem" -out "$d/cert.pem" -subj "/CN=$name" \
    -addext "basicConstraints=critical,CA:false" \
    -addext "keyUsage=critical,digitalSignature" \
    -addext "extendedKeyUsage=critical,codeSigning" 2>/dev/null)
  chmod 600 "$d/key.pem"
  echo "key created: $d"
fi
echo "cert: $("$openssl" x509 -in "$d/cert.pem" -noout -subject) SHA-1 $("$openssl" x509 -in "$d/cert.pem" -outform der | shasum -a 1 | cut -d' ' -f1)"

if [ -n "${RCODESIGN:-}" ] && [ -x "$RCODESIGN" ]; then
  echo "rcodesign: $RCODESIGN"
elif [ -x "$home/bin/rcodesign" ]; then
  echo "rcodesign: $home/bin/rcodesign"
elif command -v rcodesign >/dev/null; then
  echo "rcodesign: $(command -v rcodesign)"
else
  echo "installing rcodesign $rcodesign_version into $home/bin (cargo install, a few minutes)"
  cargo install apple-codesign --version "$rcodesign_version" --locked --root "$home" --bin rcodesign
  echo "rcodesign: $home/bin/rcodesign"
fi
