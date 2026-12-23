# ESP32-C3 radio dongle

Firmware for the serial radio dongle of [IM-Radio](../../doc/IM-Radio.md#3-radio-port): a USB device that speaks the framed serial protocol of `im-radio` to a PC or phone and sends and hears frames over ESP-NOW (broadcast, up to 250 octets). It uses the same `frame` code as the host driver.

**Status: builds, not yet run on a board.** Nobody has flashed it. Expect to fix things on the first real test.

Build (needs Rust 1.100 or newer and the target):

```sh
rustup target add riscv32imc-unknown-none-elf
cd firmware/esp32c3-dongle
cargo build --release
```

Flash with [espflash](https://github.com/esp-rs/espflash) (`cargo install espflash`) over the USB port of an ESP32-C3 board:

```sh
espflash flash target/riscv32imc-unknown-none-elf/release/indiemesh-esp32c3-dongle
```

Known limits: ESP-NOW only (no LoRa yet: a board with an SX126x needs its own driver); no duty cycle budget (not needed for ESP-NOW); the signal-to-noise value is always 0; a frame is sent only after the host has sent a region (`SetRegion`, any value).
