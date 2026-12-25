#!/usr/bin/env bash
# Checks that the firmware builds to the same bytes: builds the relay for one chip twice, each time
# from a clean copy of the checkout in the fixed folder /build/indiemesh (the folder is part of the
# build), and compares the app images. Needs espflash on the PATH and may ask for sudo once.
#   tools/reproduce.sh [chip]        (default esp32c3)
set -euo pipefail
chip="${1:-esp32c3}"
root="$(cd "$(dirname "$0")/.." && pwd -P)"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
mkdir -p /build 2>/dev/null || sudo mkdir -p /build; [ -w /build ] || sudo chown "$(id -un)" /build
build() {
  rm -rf /build/indiemesh && mkdir /build/indiemesh
  (cd "$root" && git ls-files -z | tar --null -T - -cf -) | tar -x -C /build/indiemesh
  (cd /build/indiemesh/firmware/relay && ESPFLASH="$(command -v espflash)" OUT="$1" ./build.sh >/dev/null)
}
build "$work/a"
sleep 2
build "$work/b"
a="$(sha256sum "$work/a/relay-$chip.app.bin" | cut -d' ' -f1)"
b="$(sha256sum "$work/b/relay-$chip.app.bin" | cut -d' ' -f1)"
echo "first   $a"
echo "second  $b"
[ "$a" = "$b" ] && echo "reproducible" || { echo "NOT reproducible"; exit 1; }
