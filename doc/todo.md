# IndieMesh: Work list

Only what is open. What is done is in the code, its tests and the documents; the history is in Git. The aim is in [Scope](IM-Architecture.md#9-scope): a small, open, permissionless alternative network with `.indie` services. Items are done in order, one commit each, with `cargo fmt`, `clippy -D warnings`, tests and the touched documents current.

Legend: `[ ]` open, `[-]` waits for hardware, people or an outside decision.

## Done in short

Identity and `.indie` addresses, open handshake, UDP and TCP links with reliable transport, routing with service records and topics, routed sessions and streams, local bridge (`expose`, `dial`), gateway with SOCKS5, backup and recovery, sealed messages and mailboxes, names, beacons, the desktop node (`indiemesh`, Qt window, services), the Android simple screens, vectors with an independent Python check, CI and the release workflow.

## Next

- [ ] P2. Address book, more reach with a small book: (a) share a random sample of verified endpoints instead of the newest, so knowledge spreads evenly; (b) keep two "far" links that rotate every ten minutes to a new network prefix, so clusters merge and partitions heal; (c) persist verified endpoints across restarts (the first dial after a start is the only bootstrap otherwise); (d) learn the own public endpoint from what neighbours see and pass it on; (e) carry the payload on radio links (size). The book stays small (256); reach comes from routing, the book only keeps the graph connected.

- [ ] M2. Cell layer ([IM-Anonymity](IM-Anonymity.md#4-cell-layer)): frame kind 6, layer keys, padding, rendezvous through service records, simulator tests of "no relay learns both ends". Ship only after an outside review.
- [ ] M5. Android: QR code and scan, Keystore wrapping of the identity, screenshots in CI; then no more screens.
- [ ] K2. Compact radio profile ([IM-Radio](IM-Radio.md#4-compact-profile)): design, sizes, vectors.
- [ ] K3. Serial dongle protocol and host driver, tested against a software dongle; the beacon on radio carriers.
- [ ] B5. Fuzz targets for the decoders (`cargo-fuzz`, nightly), handshake transcript vectors.
- [ ] Beacon: IPv6 link-local, the capability bits for gateway and services, BLE and Wi-Fi Aware carriers.
- [ ] Closed handshake profile ([Records](IM-Links.md#3-records)) and the pinned TCP links: remove when nothing needs them (the open handshake replaces them), with their vectors.
- [x] Documents: one per area, restructured and tightened against the code. Re-read each against the code before 1.0 (open: the 1.0 review).
- [ ] Topics: lazy gossip. Names: a screen for suggestions. macOS keychain. QR code in the Qt window.

## Waiting

- [-] iOS wrapper and on-device checks (devices).
- [-] ESP32 firmware (ESP-NOW, LoRa), BLE link on Android, airtime and energy measurements (hardware).
- [-] Independent security review of routing, the handshake, the sealed messages and the cell layer (people).
- [-] Usability test with five people; installers and signed builds (people, certificates).
- [-] The 1.0 tag and publishing releases: Ali's decision, after the review.

## Rules

- `.indie` is the only active address suffix ([Address](IM-Identity.md#2-address)). `.anon` stays reserved.
- English in the repository, no marketing wording, no promises beyond what tests show.
- Every new bound is configurable and tested at its limit.
- A feature that is off by default (gateway) stays off by default; relaying is on by default.
- A finding that a test exposes is fixed in the same item, with a test.
- Nothing is added that the one job does not need.
