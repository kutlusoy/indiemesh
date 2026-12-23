# ESP32-C3 radio dongle

Firmware for the serial radio dongle of [IM-Radio](../../doc/IM-Radio.md#3-radio-port): a USB device that speaks the framed serial protocol of `im-radio` to a PC or phone and sends and hears frames over ESP-NOW (broadcast, up to 250 octets). It uses the same `frame` code as the host driver.

**Status: builds, not yet run on a board.** Nobody has flashed it. Expect to fix things on the first real test.

Build (needs Rust 1.100 or newer and the target):

```sh
rustup target add riscv32imc-unknown-none-elf
cd firmware/esp32c3-dongle
cargo build --release
```

Flash: plug the board in over USB and run [`tools/flash.py`](../../tools/flash.py) (the release has it with `espflash` and the image). It finds the board by itself, asks which chip it is and writes the matching `dongle-<chip>.bin`. Make the image from a build with `espflash save-image --chip esp32c3 --merge --flash-size 4mb <elf> dongle-esp32c3.bin`. Only the ESP32-C3 has firmware so far; other chips are refused with a message.

Known limits: ESP-NOW only (no LoRa yet: a board with an SX126x needs its own driver); no duty cycle budget (not needed for ESP-NOW); the signal-to-noise value is always 0; a frame is sent only after the host has sent a region (`SetRegion`, any value).
