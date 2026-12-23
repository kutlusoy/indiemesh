# IndieMesh: Work list

Only what is open. What is done is in the code, its tests and the documents; the history is in Git. The aim is in [Scope](IM-Architecture.md#9-scope): a small, open, permissionless alternative network with `.indie` services. Items are done in order, one commit each, with `cargo fmt`, `clippy -D warnings`, tests and the touched documents current.

Legend: `[ ]` open, `[-]` waits for hardware, people or an outside decision.

## Done in short

Identity and `.indie` addresses, open handshake, UDP and TCP links with reliable transport, routing with service records and topics, routed sessions and streams, local bridge (`expose`, `dial`), gateway with SOCKS5, backup and recovery, sealed messages and mailboxes, names, beacons, the address book with peer exchange, the compact radio handshake with a radio port and link over software dongles, the desktop node (`indiemesh`, Qt window, services), the Android simple screens, vectors with an independent Python check, CI and the release workflow.

## Next

- [ ] P2. Address book on radio links: a smaller payload for 100 to 200 octet frames. Done: random sample, far links, endpoints kept across restarts. Own public endpoint behind a port forward (UPnP) is not planned until needed.

- [ ] M2. Cell layer ([IM-Anonymity](IM-Anonymity.md#4-cell-layer)): frame kind 6, layer keys, padding, rendezvous through service records, simulator tests of "no relay learns both ends". Ship only after an outside review.
- [ ] M5. Android: more screens in the screenshot run (Add, Backup, Settings). The first CI run showed the Keystore sealing, the QR code and the Welcome and Home screens working on the emulator. After that no more screens.
- [ ] K2. Compact radio handshake ([IM-Radio](IM-Radio.md#4-compact-profile)): built; pinned vectors and outside review before the wire freeze.
- [ ] K3. Radio: several neighbours on one radio (a short id per frame), fragments for MTUs below 96 octets, a serial port `Wire`; the protocol, driver and radio link are done ([IM-Radio](IM-Radio.md#3-radio-port)).
- [ ] B5. Real fuzzing with `cargo-fuzz` (nightly) on top of the random-input test `crates/im-app/tests/decoders.rs`; handshake transcript vectors.
- [ ] Beacon: IPv6 link-local, the gateway bit (when the daemon runs a gateway), BLE and Wi-Fi Aware carriers.
- [x] Documents: one per area, restructured and tightened against the code. Re-read each against the code before 1.0 (open: the 1.0 review).
- [ ] Topics: lazy gossip. Names: a screen for suggestions. macOS keychain.

## UI and UX (feedback on 0.1.0-rc1)

- [ ] U1. Android: a way to pause and stop. The foreground service exists but only runs while "keep running in the background" is on; there is no stop or pause in the notification, no status text, no battery guard (pause relaying below a charge level or on power saving, resume while charging) and no supervisor that restarts the node after the system killed it. Design after the working pattern of elektron-net-mobile; notification with Pause and Stop actions and the status line.
- [ ] U2. Desktop: run in the background. Minimise to the notification area (tray icon with Show, Pause, Quit), start at login without administrator rights (a per-user entry instead of the service; the service stays for servers), and a clear message when something needs administrator rights. In rc1 the switch "Im Hintergrund weiterlaufen" fails on Windows without them.
- [ ] U3. Peers found nearby enter the address book by themselves: a peer that completed a handshake is listed as a contact with a short name from its address (renamable), marked as not confirmed, without any trust capability; blocking still works. The nick a host chose for itself (its signed name claim, fetched after the handshake) is shown as `nick@kuvvqb.indie` with the first two and the last four characters of the address ([IM-Identity](IM-Identity.md#2-address)); a nick never counts as identity, a clash is shown with the full addresses, and a screen to set the own nick is part of this item. The Add screen also accepts the short form (for example `ali@kuvvqb.indie`): it is looked up among the peers heard or connected now, and the confirmation shows the full address; unknown or ambiguous short forms ask for the full address. Decide the exact meaning before building: a contact in the simple mode must not grant anything by itself.
- [ ] U4. App and program icon: a simple "IM" mark, light on dark or dark on light by colour scheme (Android adaptive icon, Windows and Linux icon files, tray icon).
- [ ] U5. Go through every screen on a phone and a desktop (long addresses, empty states, the status line, the expert pages) and write what is unclear or missing here before changing any.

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
