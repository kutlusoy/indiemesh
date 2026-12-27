#!/usr/bin/env bash
# Builds the relay firmware for every supported chip. With ESPFLASH=<path to espflash>
# and OUT=<folder> it also writes the flashable images OUT/relay-<chip>.bin (4 MB) and the app images
# OUT/relay-<chip>.app.bin (what an update signs).
set -euo pipefail
cd "$(dirname "$0")"
# The same source gives the same bytes wherever it is built: paths of the checkout, of the cargo
# registry and of the toolchain are replaced, and the folder is part of the build, so the official
# images are built in /build/indiemesh (tools/reproduce.sh builds twice there and compares).
here="$(pwd -P)"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
sysroot="$(rustc --print sysroot)"
export RUSTFLAGS="-C link-arg=-Tlinkall.x --remap-path-prefix=$here=/src --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$sysroot=/rustc"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-0}"
# The version the board reports and compares updates by: VERSION as major*10000+minor*100+patch
# (the same number the programs use).
export IM_VERSION="${IM_VERSION:-$(awk -F. '{print $1*10000+$2*100+$3}' ../../VERSION)}"
chips="esp32c2:riscv32imc esp32c3:riscv32imc esp32c5:riscv32imac esp32c6:riscv32imac esp32c61:riscv32imac"
for entry in $chips; do
  chip="${entry%%:*}"
  target="${entry##*:}-unknown-none-elf"
  cargo build --release --locked --target "$target" --no-default-features --features "$chip"
  if [ -n "${ESPFLASH:-}" ] && [ -n "${OUT:-}" ]; then
    mkdir -p "$OUT"
    # The whole flash (4 MB, two app slots, see partitions.csv) for the flasher, and the bare
    # app image that is signed and sent over the air.
    "$ESPFLASH" save-image --chip "$chip" --merge --flash-size 4mb --partition-table partitions.csv \
      "target/$target/release/indiemesh-relay" "$OUT/relay-$chip.bin"
    "$ESPFLASH" save-image --chip "$chip" \
      "target/$target/release/indiemesh-relay" "$OUT/relay-$chip.app.bin"
  fi
done
