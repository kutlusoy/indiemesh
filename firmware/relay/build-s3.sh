#!/usr/bin/env bash
# Builds the relay firmware for the ESP32-S3 (Xtensa). Needs the Espressif Rust toolchain
# (`espup install --targets esp32s3 --toolchain-version 1.100.0.0`, then `. ~/export-esp.sh`):
# the other chips are built by build.sh with the normal toolchain.
set -euo pipefail
cd "$(dirname "$0")"
export IM_VERSION="${IM_VERSION:-$(awk -F. '{print $1*10000+$2*100+$3}' ../../VERSION)}"
cargo build --release --locked --target xtensa-esp32s3-none-elf -Zbuild-std=core,alloc \
  --no-default-features --features esp32s3
