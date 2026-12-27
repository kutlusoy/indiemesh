# IndieMesh: open points

Only what is open; what is done is in the code, its tests and the documents, the history is in Git. Aim: a small, open, permissionless network with `.indie` services ([Scope](IM-Architecture.md#9-scope)). Each item is done with `cargo fmt`, `clippy -D warnings`, tests and current documents.

**Rules.** `.indie` is the only active address suffix, `.anon` stays reserved. English in the repository, no promises beyond what tests show. Every new bound is configurable and tested at its limit. Features that are off by default (gateway, auto update) stay off. Nothing is added that the one job does not need. A finding that a test exposes is fixed in the same change, with a test.

## 1. Before 1.0 (all open points in one place)

The 1.0 tag and the publishing of releases are Ali's decision. Nothing below changes the protocol; the wire format is frozen only when this list is closed ([IM-Releases](IM-Releases.md)).

**Needs real devices (Ali, helpers)**
- Run the [device test](IM-Devicetest.md) on two phones and a PC: chat, contact request, phone book, pairing, files, rooms, offers, background service, update. The Android screens and the Qt window have only been seen in CI screenshots and compile checks.
- Hardware validation of the radio path (REV-V1): two standalone ESP32 relays, a two hop chain with identical payload both ways, failover when a relay is removed and restored, IP to ESP-NOW through host, dongle and relay, heap, stack, flash, airtime, current, a 24 hour soak, range steps where legal. The firmware and the dongle build in CI but have not run on a board.
- Static ARM programs (Raspberry Pi, OpenWrt, DD-WRT with an ARM CPU): built and released, never run on a board or router; memory use not measured.
- LoRa: pieces for small frames are built and tested against software radios; a real slow rate and a LoRa board are open.
- IPv6 link-local beacons: unit tested only; a run on a real IPv6 LAN is open.
- Real LAN and public network runs of the address book (two radio islands over an authorised bridge); no NAT traversal claim.
- iOS wrapper.

**Needs people or a decision**
- Independent review of routing, the handshake, sealed messages and (before it ships) the cell layer ([IM-Anonymity](IM-Anonymity.md)). Critical findings closed before the freeze.
- Post-quantum scope (REV-Q1): no general claim without a reviewed key agreement and authentication; HQC only with a stable reviewed library; no custom hash chain signatures; LMS only with crash and clone safe state; suite selection authenticated, no fallback for protected suites; known answer vectors. The personally exchanged secret already protects the session key against a later quantum computer; a secret transferred through a contact request does not ([IM-PostQuantum](IM-PostQuantum.md)).
- Android developer verification and the release key: Ali registers `com.kutlusoy.indiemesh` and sets the environment `android-release` ([signing guideline](../platform/android/guideline-distribution-and-signing.md)); signed builds checked.
- Usability test with five people.
- Cell layer M2 (frame kind 6, padding, rendezvous): only after an outside review.

**Code and tests still open**
- Updates (REV-U): the rollback of a crashing image depends on the bootloader; evaluate the vendor bootloader with app rollback and the watchdog, provisioned at USB time per chip. Failure injection on every supported chip with the production bootloader and partition table before any unattended install. Policy stays: auto install off, boards opt in only after this gate.
- Release gate (REV-V2): cross transport regression tests for the admission rules, address book and file limits; a kept fuzz corpus for longer runs; the documents tell implemented, simulated, measured and planned apart.
- Compact radio handshake (K2): pinned vectors and outside review before the freeze.
- Radio side of the address book sends no payload yet (endpoints on the air travel in the service record).
- Cleanup: the handshake still derives a next secret that the node ignores (vectors keep it); removing the derivation is optional.
- ESP32-S3: the relay builds (`firmware/relay/build-s3.sh`, CI job "Core (ESP32-S3 firmware)", image `relay-esp32s3.bin` in the release, board choice in the flasher, status light only from the profile). LoRa is prepared and dormant: driver `im_radio::sx126x`, adapter `im_relay::lora` with a `Gate` (default `Closed`), board pins behind the feature `lora` (no release enables it); tested on the PC with simulated chips only. The country table (`im_radio::region`) and the airtime gate (`im_relay::lora::Limited`) exist, but the EU868 entry is unchecked (`checked: None`): somebody must read the current regulation for each country, fill in the date, and add other countries one by one. To switch on: call it from `main`, a record field for country and LoRa (the `IMC1` record needs a versioned extension; missing or damaged radio settings must mean no transmission), the flasher's country choice, a real board. Open: first run on the Ulegqin/Heltec V3 board (flash, boot, ESP-NOW with a C3; confirm GPIO 35), dongle, SX1262 driver, country and airtime table.
- Expert view: a look at all of it on a device; manual trust editor, log and state export exist as commands, the screens are minimal.
- Chat: default history length and room lifetime are open decisions; files of a room as the newest entry of the room; mute and alert for rooms and in Qt; a sound for an offered file.
- Files: a lossy link test belongs to the radio and datagram links; the limits (16 MiB per file, 4 MiB for automatic pictures, 256 MiB kept) and shrinking pictures by default are open decisions; room files after 1.0.
- Gateway: a run to a real web site through a contact's gateway; services with more than four records.
- Android: more screens in the screenshot run (Add, Backup, Settings); the battery savers of some makers still stop the service, so the hint and shortcut need a device test.
- Qt: no connections page; the neighbour list in expert mode is plain text.

## 2. Notes for the owner

- Mesh admission is open, contacts are not: a plain session with a contact that holds a secret is a neighbour session and serves no protected service. Replacing or removing a secret ends open protected channels.
- The contact request exchanges a secret after accept (`GRANT`), confirmed only after durable saving; a held different secret answers `CONFLICT` and keeps the own secret.
