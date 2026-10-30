#!/bin/sh
# Fetch the official Deno release this spike measured into bin/ (gitignored), checksum verified.
set -eu
V=2.9.8
cd "$(dirname "$0")"
case "$(uname -s)-$(uname -m)" in
  Darwin-x86_64) T=x86_64-apple-darwin ;;
  Darwin-arm64) T=aarch64-apple-darwin ;;
  Linux-x86_64) T=x86_64-unknown-linux-gnu ;;
  Linux-aarch64) T=aarch64-unknown-linux-gnu ;;
  *) echo "no Deno build for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
mkdir -p bin
cd bin
U=https://github.com/denoland/deno/releases/download/v$V/deno-$T.zip
curl -fsSL -o deno.zip "$U"
curl -fsSL -o deno.zip.sha256sum "$U.sha256sum"
want=$(cut -d' ' -f1 deno.zip.sha256sum)
if command -v sha256sum >/dev/null; then got=$(sha256sum deno.zip | cut -d' ' -f1); else got=$(shasum -a 256 deno.zip | cut -d' ' -f1); fi
[ "$want" = "$got" ] || { echo "checksum mismatch: $got != $want" >&2; exit 1; }
unzip -oq deno.zip
./deno --version | head -1
echo "zip $(wc -c < deno.zip) bytes, binary $(wc -c < deno) bytes, sha256 $got"
