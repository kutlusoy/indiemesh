#!/usr/bin/env bash
# Builds the dongle firmware for every supported chip. With ESPFLASH=<path to espflash>
# and OUT=<folder> it also writes the flashable images OUT/dongle-<chip>.bin.
set -euo pipefail
cd "$(dirname "$0")"
# The same source gives the same bytes wherever the paths of the checkout, the cargo registry and
# the toolchain are replaced; build from the fixed folder /build/indiemesh for identical images.
here="$(pwd -P)"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
sysroot="$(rustc --print sysroot)"
export RUSTFLAGS="-C link-arg=-Tlinkall.x --remap-path-prefix=$here=/src --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$sysroot=/rustc"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-0}"
chips="esp32c2:riscv32imc esp32c3:riscv32imc esp32c5:riscv32imac esp32c6:riscv32imac esp32c61:riscv32imac"
for entry in $chips; do
  chip="${entry%%:*}"
  target="${entry##*:}-unknown-none-elf"
  cargo build --release --locked --target "$target" --no-default-features --features "$chip"
  if [ -n "${ESPFLASH:-}" ] && [ -n "${OUT:-}" ]; then
    mkdir -p "$OUT"
    "$ESPFLASH" save-image --chip "$chip" --merge --flash-size 2mb \
      "target/$target/release/indiemesh-dongle" "$OUT/dongle-$chip.bin"
  fi
done
