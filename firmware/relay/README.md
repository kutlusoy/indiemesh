# ESP32 standalone relay

Firmware for a board that is a node of IndieMesh by itself: no PC or phone needed after the first flash ([IM-Radio, section 9](../../doc/IM-Radio.md#9-standalone-esp32-relay-goal-after-10)). Power it and it is part of the network. The radio is ESP-NOW broadcast (up to 250 octets); the logic is `crates/im-relay` (identity, beacon, compact handshake, sessions, router).

**Status: builds, not yet run on a board.** Nobody has flashed it. Expect to fix things on the first real test. The relay and an ordinary node are tested together on the PC with software radios.

## Behaviour

- First start: the identity is made from the hardware random number generator and kept in flash (two alternating sectors at the start of the NVS partition, so a power failure never loses it). The boot counter in the same record raises the announcement sequence at every start.
- Beacon every 3 s. The smaller identity of a pair opens the session; anybody is accepted (the network is open). 12 neighbours on one radio by default, up to 16 (setting `neighbours`; lower it if a board restarts by itself, the memory of a real board is not measured yet).
- Relays by default under the `lite` limits: announcements, data, service records and topics of others.
- Status LED: short blink every 2 s alone, 1 Hz with a neighbour, fast while forwarding.

## Settings

The settings are chosen when the board is flashed, without building (the flasher window also has fields for the common ones and saves your choice as `relay.conf` after a successful flash): copy [tools/relay.conf.example](../../tools/relay.conf.example) (every setting, with its default and a comment), change what you need and put it as `relay.conf` beside the flasher program, which writes it after the firmware. It writes a 308 octet record (`tools/flasher`) into the third sector of the NVS partition, which the firmware reads at every start; a missing or damaged record means the build settings below. The same file with `mode = antenna` makes the flasher start with the antenna choice, which flashes the dongle firmware instead ([dongle](../dongle/README.md)), which has no settings.

### Build settings (defaults when the board holds no record)

| Variable | Default | Meaning |
| --- | --- | --- |
| `IM_RELAY` | 1 | 0 builds an endpoint that forwards nothing |
| `IM_BEACON_MS` | 3000 | beacon interval |
| `IM_NEIGHBOURS` | 12 | neighbours, 1 to 16 |
| `IM_VERIFY_PER_SECOND` | 5 | signature checks per second |
| `IM_LED_PIN` | 8 | GPIO of the status light |
| `IM_LED_ACTIVE_LOW` | 1 | 1 if the light is on when the pin is low |
| `IM_AUTO_UPDATE` | 0 | 1 lets the board install a newer image that its owner authorized by itself; 0 only reports it and, as a board has no screen, never installs it: a board that nobody can reach later needs 1 (see [IM-Radio](../../doc/IM-Radio.md#9-standalone-esp32-relay-goal-after-10), updates over the air) |
| `IM_VERSION` | 1 | the version of this image as `major*10000 + minor*100 + patch`; an update must be higher (`build.sh` takes it from `VERSION`) |
| `IM_BOARD` | 0 | the board model for manifests that name one (0: any) |
| `IM_SEED` | none | 64 hexadecimal digits: a fixed identity for tests (everybody with the image shares it) |

## Build

Needs Rust 1.100 or newer and the targets `riscv32imc-unknown-none-elf` and `riscv32imac-unknown-none-elf`.

```sh
firmware/relay/build.sh             # every RISC-V chip
firmware/relay/build-s3.sh          # ESP32-S3 (Xtensa), needs the Espressif toolchain from espup
```

The S3 build has no status light by default (`IM_LED_PIN` 255); the flasher writes the pin of the board profile you choose (Heltec V3 compatible: GPIO 35). `ESPFLASH=<espflash> OUT=<folder> build-s3.sh` also writes the images `relay-esp32s3.bin` and `.app.bin`.

One chip by hand (`cd firmware/relay`): `IM_LED_PIN=2 cargo build --release` for the C3, or for example `cargo build --release --target riscv32imac-unknown-none-elf --no-default-features --features esp32c6`. Boards and chips are the same as for the [dongle](../dongle/README.md); the C6 DevKit light is an addressable LED and needs another pin or a plain LED. The partition table must hold an NVS partition of at least 8 KiB (the default one does).

## Flash layout and updates

The standalone image is a 4 MB image with the partition table [partitions.csv](partitions.csv): `nvs` (identity and settings), `otadata`, `phy_init` and two app slots of 1.875 MB. The board runs from one slot; when it hears a newer image for its chip (`indiemesh/update/<chip>`) it fetches it from its neighbours, writes it chunk by chunk to the other slot and, with auto update on, selects that slot and restarts. With auto update off (the default) it checks the manifest and stops. A board with 2 MB of flash cannot be a standalone node (the flasher refuses); it can still be an antenna. `build.sh` with `ESPFLASH` and `OUT` writes `relay-<chip>.bin` (the whole 4 MB, for the flasher) and `relay-<chip>.app.bin` (the bare app image: this is the file the owner authorizes and the boards pass on; the owner secret is not part of any image, the flasher writes it into the settings record: [IM-Radio](../../doc/IM-Radio.md#9-standalone-esp32-relay-goal-after-10), owner-authorized updates). The prebuilt bootloader has no rollback of its own, so the image does it: the first start of an installed image is a trial (OTA state `New`, then `PendingVerify`), it counts as good after two minutes of running (`Valid`), a hang is caught by the RTC watchdog (20 s), and a start that finds an unconfirmed trial (crash, hang, power cut) selects the old slot again and raises the version floor above the failed version (a fourth NVS sector), so the same image is not taken twice. Nothing is fetched while a trial runs. Only an image that crashes before its own code runs cannot be caught; the tag and the hash checks make that unlikely.

