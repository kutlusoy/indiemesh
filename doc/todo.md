# IndieMesh: Work list

Only what is open. What is done is in the code, its tests and the documents; the history is in Git. The aim is in [Scope Review and Refocus](architecture.md#scope-review-and-refocus): a small, open, permissionless alternative network with `.indie` services. Items are done in order, one commit each, with `cargo fmt`, `clippy -D warnings`, tests and the touched documents current.

Legend: `[ ]` open, `[-]` waits for hardware, people or an outside decision.

## Done in short

Identity and `.indie` addresses, open handshake, UDP and TCP links with reliable transport, routing with service records and topics, routed sessions and streams, local bridge (`expose`, `dial`), gateway with SOCKS5, backup and recovery, sealed messages and mailboxes, names, beacons, the desktop node (`indiemesh`, Qt window, services), the Android simple screens, vectors with an independent Python check, CI and the release workflow.

## Next

- [ ] P1. Address book and peer exchange (doc/routing.md, last part): frame, bounded book, dial from the book, public-endpoint report, test with five nodes where only one pair can reach each other directly. Decided 2026-12-23; first in line.

- [ ] M2. Cell layer ([Scope Review and Refocus](architecture.md#scope-review-and-refocus) section 4.3): frame kind 6, layer keys, padding, rendezvous through service records, simulator tests of "no relay learns both ends". Ship only after an outside review.
- [ ] M5. Android: QR code and scan, Keystore wrapping of the identity, screenshots in CI; then no more screens.
- [ ] K2. Compact radio profile ([Radio Mesh (LoRa, ESP-NOW, BLE)](radio.md#radio-mesh-lora-esp-now-ble)): design, sizes, vectors.
- [ ] K3. Serial dongle protocol and host driver, tested against a software dongle; the beacon on radio carriers.
- [ ] B5. Fuzz targets for the decoders (`cargo-fuzz`, nightly), handshake transcript vectors.
- [ ] Beacon: IPv6 link-local, the capability bits for gateway and services, BLE and Wi-Fi Aware carriers.
- [ ] Closed handshake profile ([Authenticated Ordered Sessions](links.md#authenticated-ordered-sessions)) and the pinned TCP links: remove when nothing needs them (the open handshake replaces them), with their vectors.
- [ ] Documents: read every document once against the code and cut what is stale.
- [ ] Topics: lazy gossip. Names: a screen for suggestions. macOS keychain. QR code in the Qt window.

## Waiting

- [-] iOS wrapper and on-device checks (devices).
- [-] ESP32 firmware (ESP-NOW, LoRa), BLE link on Android, airtime and energy measurements (hardware).
- [-] Independent security review of routing, the handshake, the sealed messages and the cell layer (people).
- [-] Usability test with five people; installers and signed builds (people, certificates).
- [-] The 1.0 tag and publishing releases: Ali's decision, after the review.

## Rules

- `.indie` is the only active address suffix ([Address Format](identity.md#address-format)). `.anon` stays reserved.
- English in the repository, no marketing wording, no promises beyond what tests show.
- Every new bound is configurable and tested at its limit.
- A feature that is off by default (gateway) stays off by default; relaying is on by default.
- A finding that a test exposes is fixed in the same item, with a test.
- Nothing is added that the one job does not need.
