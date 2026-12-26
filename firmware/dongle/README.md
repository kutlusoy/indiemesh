# ESP32 radio dongle

Firmware for the serial radio dongle of [IM-Radio](../../doc/IM-Radio.md#3-radio-port): a USB device that speaks the framed serial protocol of `im-radio` to a PC or phone and sends and hears frames over ESP-NOW (broadcast, up to 250 octets). It uses the same `frame` code as the host driver. It is only a radio adapter: it does not route and holds no keys. Standalone relays are a later goal ([IM-Radio, section 9](../../doc/IM-Radio.md#9-standalone-esp32-relay-goal-after-10)).

**Status: builds, not yet run on a board.** Nobody has flashed it. Expect to fix things on the first real test. The PC side exists (`indiemesh` finds the dongle, beacons and links, [IM-Radio](../../doc/IM-Radio.md#3-radio-port)) and is tested only with software dongles. One dongle serves up to 4 neighbours.

## Boards

| Chip | Feature | USB | Typical boards |
| --- | --- | --- | --- |
| ESP32-C3 | `esp32c3` (default) | built in (USB serial/JTAG) | C3 DevKitM/DevKitC, XIAO ESP32C3, many small C3 boards |
| ESP32-C6 | `esp32c6` | built in | C6 DevKitC/DevKitM, XIAO ESP32C6 |
| ESP32-C5 | `esp32c5` | built in | C5 DevKitC |
| ESP32-C61 | `esp32c61` | built in | C61 DevKitC |
| ESP32-C2 | `esp32c2` | through the serial bridge chip of the board (UART0, 115200 baud) | C2 (ESP8684) boards |

Not built: ESP32, ESP32-S2 and ESP32-S3 (Xtensa: they need the separate Espressif Rust toolchain, `espup`), ESP32-H2 and ESP32-P4 (no Wi-Fi, so no ESP-NOW), and boards with only a LoRa chip (an SX126x driver is missing). Which pins carry USB on each chip is checked by the compiler; the UART pins of the C2 (GPIO19 receive, GPIO20 send) come from the chip data sheet and are not tried on a board.

## Build

Needs Rust 1.100 or newer.

```sh
rustup target add riscv32imc-unknown-none-elf riscv32imac-unknown-none-elf
firmware/dongle/build.sh            # every chip
```

One chip by hand (`cd firmware/dongle`): `cargo build --release` for the C3, or for example `cargo build --release --target riscv32imac-unknown-none-elf --no-default-features --features esp32c6`. The C2 and C3 use the target `riscv32imc-unknown-none-elf`, the others `riscv32imac-unknown-none-elf`. With `ESPFLASH=<path of espflash> OUT=<folder>` the script also writes the flashable images `dongle-<chip>.bin` (2 MB, bootloader and partition table included).

## Flash

The flasher also installs the [standalone relay](../relay/README.md) (a node on its own); it asks which of the two the board should become.

Plug the board in over USB and start the flasher; it finds the board by itself, asks which chip it is and writes the matching `dongle-<chip>.bin`. The release has one file `indiemesh-esp32-<version>.zip` with the images, the flasher for every system and a `README.txt`.

Start the flasher of your system from the folder of the zip: `indiemesh-flasher.exe` (Windows), `indiemesh-flasher-linux` or `indiemesh-flasher-macos`. It is one small window, no Python and no other tool needed ([tools/flasher](../../tools/flasher)).

The flasher looks for the board by itself, shows the chip and the port it found and writes the image only after you tick that it is the board you want. A standalone relay keeps its address, its settings and its update floor by default (the program and the slot choice are rewritten, the identity is not touched; the settings file is written again); a factory reset, which also erases the address, is an unticked box with its own warning. An antenna has no identity and is always erased. Chips without an image are refused with a message.

## Limits

ESP-NOW only (no LoRa yet); no duty cycle budget (not needed for ESP-NOW); the signal-to-noise value is always 0; a frame is sent only after the host has sent a region (`SetRegion`, any value).
