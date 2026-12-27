#!/usr/bin/env bash
# Builds the relay firmware for the ESP32-S3 (Xtensa). Needs the Espressif Rust toolchain
# (`espup install --targets esp32s3 --toolchain-version 1.100.0.0`, then `. ~/export-esp.sh`):
# the other chips are built by build.sh with the normal toolchain. With ESPFLASH=<path to espflash>
# and OUT=<folder> it also writes OUT/relay-esp32s3.bin (4 MB layout, as build.sh) and
# OUT/relay-esp32s3.app.bin.
set -euo pipefail
cd "$(dirname "$0")"
# espup registers its toolchain with rustup as `esp`; its cargo is a nightly, which -Z needs.
tc=()
if rustup toolchain list 2>/dev/null | grep -q '^esp'; then tc=(+esp); fi
here="$(pwd -P)"
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
sysroot="$(rustc "${tc[@]}" --print sysroot)"
export RUSTFLAGS="-C link-arg=-Tlinkall.x --remap-path-prefix=$here=/src --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$sysroot=/rustc"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-0}"
export IM_VERSION="${IM_VERSION:-$(awk -F. '{print $1*10000+$2*100+$3}' ../../VERSION)}"
target=xtensa-esp32s3-none-elf
cargo "${tc[@]}" build --release --locked --target "$target" -Zbuild-std=core,alloc \
  --no-default-features --features esp32s3
if [ -n "${ESPFLASH:-}" ] && [ -n "${OUT:-}" ]; then
  mkdir -p "$OUT"
  "$ESPFLASH" save-image --chip esp32s3 --merge --flash-size 4mb --partition-table partitions.csv \
    "target/$target/release/indiemesh-relay" "$OUT/relay-esp32s3.bin"
  "$ESPFLASH" save-image --chip esp32s3 \
    "target/$target/release/indiemesh-relay" "$OUT/relay-esp32s3.app.bin"
fi
