# ESP32 radio dongle (C3 and C6)

Firmware for the serial radio dongle of [IM-Radio](../../doc/IM-Radio.md#3-radio-port): a USB device that speaks the framed serial protocol of `im-radio` to a PC or phone and sends and hears frames over ESP-NOW (broadcast, up to 250 octets). It uses the same `frame` code as the host driver.

**Status: builds, not yet run on a board.** Nobody has flashed it. Expect to fix things on the first real test.

Build (needs Rust 1.100 or newer and the target):

```sh
rustup target add riscv32imc-unknown-none-elf
cd firmware/dongle
cargo build --release                     # ESP32-C3
cargo build --release --target riscv32imac-unknown-none-elf --no-default-features --features esp32c6   # ESP32-C6
```

Flash: plug the board in over USB and run [`tools/flash.py`](../../tools/flash.py) (the release has it with `espflash` and the image). It finds the board by itself, asks which chip it is and writes the matching `dongle-<chip>.bin`. Make the image from a build with `espflash save-image --chip esp32c3 --merge --flash-size 4mb <elf> dongle-esp32c3.bin`. On Windows the release folder holds `espflash.exe`, `flash.cmd` and the images: double click `flash.cmd`: a menu (install, only look, list chips, quit) guides you, and nothing is written before you confirm with Y. Chips: ESP32-C3 and ESP32-C6 (both RISC-V). The ESP32-S3 is not built: it is an Xtensa chip and needs the separate Espressif Rust toolchain. Other chips are refused with a message. Before anything is written, the flasher shows the chip and the port it found and asks you to type YES; it never writes on its own, because it erases the whole board.

Known limits: ESP-NOW only (no LoRa yet: a board with an SX126x needs its own driver); no duty cycle budget (not needed for ESP-NOW); the signal-to-noise value is always 0; a frame is sent only after the host has sent a region (`SetRegion`, any value).
