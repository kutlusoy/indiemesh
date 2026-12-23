# IndieMesh: Work list

Only what is open. What is done is in the code, its tests and the documents; the history is in Git. The aim is in [Scope](IM-Architecture.md#9-scope): a small, open, permissionless alternative network with `.indie` services. Items are done in order, one commit each, with `cargo fmt`, `clippy -D warnings`, tests and the touched documents current.

Legend: `[ ]` open, `[-]` waits for hardware, people or an outside decision.

## Done in short

Identity and `.indie` addresses, open handshake, UDP and TCP links with reliable transport, routing with service records and topics, routed sessions and streams, local bridge (`expose`, `dial`), gateway with SOCKS5, backup and recovery, sealed messages and mailboxes, names, beacons, the address book with peer exchange, the compact radio handshake with a radio port and link over software dongles, the desktop node (`indiemesh`, Qt window, services), the Android simple screens, vectors with an independent Python check, CI and the release workflow.

## Next

- [ ] P2. Address book on radio links: a smaller payload for 100 to 200 octet frames. Done: random sample, far links, endpoints kept across restarts. Own public endpoint behind a port forward (UPnP) is not planned until needed.

- [ ] M2. Cell layer ([IM-Anonymity](IM-Anonymity.md#4-cell-layer)): frame kind 6, layer keys, padding, rendezvous through service records, simulator tests of "no relay learns both ends". Ship only after an outside review.
- [ ] M5. Android: Keystore wrapping of the identity, screenshots in CI; then no more screens. Done: QR code on Home (Android, Qt, terminal), `indiemesh:` links open the Add screen. The Java and manifest changes are not compiled here (no Android SDK): CI is the first check.
- [ ] K2. Compact radio handshake ([IM-Radio](IM-Radio.md#4-compact-profile)): built; pinned vectors and outside review before the wire freeze.
- [ ] K3. Radio: several neighbours on one radio (a short id per frame), fragments for MTUs below 96 octets, a serial port `Wire`; the protocol, driver and radio link are done ([IM-Radio](IM-Radio.md#3-radio-port)).
- [ ] B5. Real fuzzing with `cargo-fuzz` (nightly) on top of the random-input test `crates/im-app/tests/decoders.rs`; handshake transcript vectors.
- [ ] Beacon: IPv6 link-local, the gateway bit (when the daemon runs a gateway), BLE and Wi-Fi Aware carriers.
- [x] Documents: one per area, restructured and tightened against the code. Re-read each against the code before 1.0 (open: the 1.0 review).
- [ ] Topics: lazy gossip. Names: a screen for suggestions. macOS keychain.

## Waiting

- [-] iOS wrapper and on-device checks (devices).
- [-] ESP32 firmware (ESP-NOW, LoRa), BLE link on Android, airtime and energy measurements (hardware).
- [-] Independent security review of routing, the handshake, the sealed messages and the cell layer (people).
- [-] Android developer verification and the release key: Ali registers `com.kutlusoy.indiemesh` and sets the environment `android-release`, step by step in [the signing guideline](../platform/android/guideline-distribution-and-signing.md) (sections 3, 5 and 7).
- [-] Usability test with five people; installers and signed builds (people, certificates).
- [-] The 1.0 tag and publishing releases: Ali's decision, after the review.

## Rules

- `.indie` is the only active address suffix ([Address](IM-Identity.md#2-address)). `.anon` stays reserved.
- English in the repository, no marketing wording, no promises beyond what tests show.
- Every new bound is configurable and tested at its limit.
- A feature that is off by default (gateway) stays off by default; relaying is on by default.
- A finding that a test exposes is fixed in the same item, with a test.
- Nothing is added that the one job does not need.
