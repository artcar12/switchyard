#!/bin/sh
# Fetch the Deno release the plugin host runs on (plugin design §5, SY-44 P0: 2.9.8) into
# target/deno/<version>/deno (gitignored with target/), checked against the sha256 pinned here
# (not the one published next to the zip, which a replaced release would replace too), and print
# its path.
# The plugin host finds it there in a dev build and in tests; SWITCHYARD_DENO overrides.
set -eu
V=2.9.8
root=$(cd "$(dirname "$0")/.." && pwd)
dest="$root/target/deno/$V"
if [ -x "$dest/deno" ]; then echo "$dest/deno"; exit 0; fi
case "$(uname -s)-$(uname -m)" in
  Darwin-x86_64) T=x86_64-apple-darwin; want=4b2f5edd2639b7470f034238b321d7002d8dfb4726d8558f52c17afac370eb2c ;;
  Darwin-arm64) T=aarch64-apple-darwin; want=9f0bf660393da2eaff044cdc7444cb08c73f235849b61d224d825a194ce7c98e ;;
  Linux-x86_64) T=x86_64-unknown-linux-gnu; want=e890975bc2549807bbcc0b584ffafda72cc7c93349dd99c80483dd784f6c4609 ;;
  Linux-aarch64) T=aarch64-unknown-linux-gnu; want=d49596c20b9788cf8f5d8ddf644103d4bde56ed239753f0bdb92ba9361d51905 ;;
  *) echo "no Deno build for $(uname -s)-$(uname -m)" >&2; exit 1 ;;
esac
mkdir -p "$dest"
cd "$dest"
U=https://github.com/denoland/deno/releases/download/v$V/deno-$T.zip
curl -fsSL -o deno.zip "$U"
if command -v sha256sum >/dev/null; then got=$(sha256sum deno.zip | cut -d' ' -f1); else got=$(shasum -a 256 deno.zip | cut -d' ' -f1); fi
[ "$want" = "$got" ] || { echo "checksum mismatch: $got != $want" >&2; rm -f deno.zip; exit 1; }
# Into a fresh folder, then moved into place, so an interrupted unzip never leaves a deno that
# a later run would take as fetched.
rm -rf unpack
mkdir unpack
unzip -q deno.zip -d unpack
mv -f unpack/deno deno
rm -rf unpack deno.zip
echo "$dest/deno"
