#!/usr/bin/env bash
# Signs the board images of a release (IM-Releases: update keys and signing).
#   tools/sign_release.sh sign  UNPACKED_ZIP VERSION OUT INDEX:SEED [INDEX:SEED ...]
#   tools/sign_release.sh cosign OUT INDEX:SEED
# `sign` makes OUT/relay-<chip>.manifest for every update/relay-<chip>.app.bin of the unpacked
# indiemesh-esp32-<version>.zip (VERSION like 0.1.1). The next holder runs `cosign` on the same
# folder; the manifests are ready when the threshold of update-keys.txt is met. Seeds are secret:
# run this on your own machine, never in CI.
set -euo pipefail
sign() { cargo run -q -p im-update --example sign -- "$@"; }
case "${1:-}" in
  sign)
    [ $# -ge 5 ] || { sed -n 2,9p "$0"; exit 2; }
    dir="$2"; version="$3"; out="$4"; shift 4
    IFS=. read -r a b c <<<"$version"
    number=$((a * 10000 + b * 100 + c))
    mkdir -p "$out"
    for image in "$dir"/update/relay-*.app.bin; do
      chip="$(basename "$image" .app.bin)"; chip="${chip#relay-}"
      sign sign "$image" "$number" "$chip" 0 "$out/relay-$chip.manifest" "$@"
      cp "$image" "$out/relay-$chip.bin"
    done
    ;;
  cosign)
    [ $# -eq 3 ] || { sed -n 2,9p "$0"; exit 2; }
    for manifest in "$2"/relay-*.manifest; do sign cosign "$manifest" "$3"; done
    ;;
  *) sed -n 2,9p "$0"; exit 2 ;;
esac
