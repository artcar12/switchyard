#!/bin/sh
# Fetch the Deno release the plugin host runs on (plugin design §5, SY-44 P0: 2.9.8) into
# target/deno/<version>/deno (gitignored with target/), checksum verified, and print its path.
# The plugin host finds it there in a dev build and in tests; SWITCHYARD_DENO overrides.
set -eu
V=2.9.8
root=$(cd "$(dirname "$0")/.." && pwd)
dest="$root/target/deno/$V"
if [ -x "$dest/deno" ]; then echo "$dest/deno"; exit 0; fi
case "$(uname -s)-$(uname -m)" in
  Darwin-x86_64) T=x86_64-apple-darwin ;;
  Darwin-arm64) T=aarch64-apple-darwin ;;
  Linux-x86_64) T=x86_64-unknown-linux-gnu ;;
  Linux-aarch64) T=aarch64-unknown-linux-gnu ;;
  *) echo "no Deno build for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
mkdir -p "$dest"
cd "$dest"
U=https://github.com/denoland/deno/releases/download/v$V/deno-$T.zip
curl -fsSL -o deno.zip "$U"
curl -fsSL -o deno.zip.sha256sum "$U.sha256sum"
want=$(cut -d' ' -f1 deno.zip.sha256sum)
if command -v sha256sum >/dev/null; then got=$(sha256sum deno.zip | cut -d' ' -f1); else got=$(shasum -a 256 deno.zip | cut -d' ' -f1); fi
[ "$want" = "$got" ] || { echo "checksum mismatch: $got != $want" >&2; rm -f deno.zip; exit 1; }
unzip -oq deno.zip
rm -f deno.zip deno.zip.sha256sum
echo "$dest/deno"
