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
- [ ] K3. Radio: fragments for MTUs below 96 octets; the protocol, driver, radio link and the PC side (serial port, beacons) are done ([IM-Radio](IM-Radio.md#3-radio-port)).
- [ ] B5. Fuzzing: eight `cargo-fuzz` targets run in CI (30 seconds each); open: the datagram session, the open handshake over TCP and UDP, fragments, chat records, long runs with a kept corpus; handshake transcript vectors.
- [ ] PQ-1. Shared secret in the handshake: done on TCP, UDP and radio (session, link, node, tests), saved with the state, pairing code (`qr pair`, `?k=` link); endpoints without a key (address book, beacon, `connect`) are redialled under the secret once a contact answers there (the first session is plain; strict contacts need their address or a hint); the re-pair hint (contact row: "Not protected. Pair again in person.") is done. Known answer vectors for the stream, datagram and compact radio handshakes are done (checked by `tools/conformance/check.py` against a separate Noise implementation) (also fragmented and in-session reliable).
- [ ] PQ. Decide the [post-quantum draft](IM-PostQuantum.md) (D1 and D4 decided: fast and secure from the start on every path; HQC as the KEM for strangers on IP and fragment links, the contact secret on LoRa; the library is the gate, until then the risk is documented) before the wire freeze: PSK handshake, address version 2, suite octet, certificate slot; then build, with NIST known answer vectors.
- [ ] Beacon: IPv6 link-local, the gateway bit (when the daemon runs a gateway), BLE and Wi-Fi Aware carriers.
- [x] Documents: one per area, restructured and tightened against the code. Re-read each against the code before 1.0 (open: the 1.0 review).
- [ ] Topics: lazy gossip. Names: a screen for suggestions. macOS keychain.

## UI and UX (feedback on 0.1.0-rc1)

- [x] U1. Android: Pause and Stop in the notification, a Pause button on Home, the state in the notification, a battery guard and a watch that restarts the node (IM-Clients: android). Left: a run on a real device (does the system keep the service alive and show the actions), start after reboot (decide), a proper small icon with U4.
- [x] U2. Desktop: the switch "Keep running in the background" writes a per user login entry and shows a tray icon (Open, Quit), close and minimise go to the tray, `--background` starts hidden, no administrator rights (IM-Clients: desktop). Left: seen only offscreen (no tray there), so try it on Windows and Linux; Pause for the desktop node; the icon file of the executable (U4).
- [x] U3. People in reach are offered under "People nearby" in the Add screen by the nick they chose (`nick@abc12345.indie`), the own nickname is set in Settings, the Add screen takes the short form. They are deliberately not listed as contacts (a long list of strangers is impractical). Left: show the own short form on Home.
- [x] U4. The "IM" mark: Android adaptive and notification icons, the Windows icon of `indiemesh-gui.exe`, the drawn window and tray icon, one script (`tools/icon.py`) and a CI check. Left: look at them on a device and in the Windows Explorer; an icon for `indiemesh.exe` and the Linux archive; a light variant of the launcher icon if wanted.
- [x] U5. Screen review done (Qt screenshots of every screen in two languages, the Android code, the photos of rc1). Findings, nothing changed yet (they are U9):
  - Nothing to do with a contact: no message, no call, no file. The list is a list of names. This is the biggest gap (U8 chat).
  - Home: the empty text says "plus button" but the button reads "Add contact"; no Share button on the desktop; the own nick and short form are not shown; the long address is cut mid-word on a phone and there is no way to see which part matters.
  - Contact: the catalogue has "Rename" and nothing uses it; the state is plain text, no dot; no last seen.
  - Add: no title; "People nearby" is a label above an empty white box when nobody is near (say "Nobody nearby" instead); phone buttons set the address in capitals, which is hard to read; no hint what the name is for; the desktop cannot scan (say "scan this code with the phone" or paste).
  - Backup: the button that confirms reads "Your account is saved." (the result text is used as its label); only the recovery code exists, "Backup file" and "Split among friends" (keys `simple.backup.file`, `simple.backup.friends`) are not built although IM-Backup has both; no warning to keep the code private.
  - Settings: no language choice (the system language only); "Keep running in the background" has no hint what it does (tray on the desktop, notification on the phone); "Expert mode" has no hint; "Save" for the nick is far from the field and its name is unclear; no About (licence, source, version is there).
  - Welcome and Restore: restore on the phone asks for a code only (no file, no friends), says nothing about the old phone still running.
  - Errors: a warning box with a catalogue sentence is the only form; there is no way to see why a connect failed (expert only).
  - Desktop window: no menu, no shortcuts, fixed small size; the tray exists only after the switch; Pause is missing.
- [x] U6. Android: "Scan a code" in the Add screen reads the QR code with the camera (Camera2, decoder `rqrr` in `im-simple`). Left: try it on a device (the emulator has no code to scan), tablets and landscape, and whether the desktop needs a scanner (probably not: it shows its code).
- [ ] U7. Expert view: today it shows the raw status lines and three fields (connect, offer, use). IM-Clients promises much more: neighbours and routes, quotas, gateway list, limits with defaults, manual links, trust editor, state export, log, SOCKS and gateway server. Neighbours, routes, limits and links done. Open: trust editor, state export, log, SOCKS and gateway server pages (only what is really needed).
- [ ] U8. Chat: design written ([IM-Applications](IM-Applications.md#36-chat)); strangers are refused (decided). C1, C3, C4 and a first C5/C6 (also rooms) done (`im-app::chat`, control commands, Android screen, Qt window, `indiemesh chat`; tested with two real nodes on the command line, the screens are untested on devices; unread count done; missing: a notification per message on Android); C7 vectors done ([IM-Vectors](IM-Vectors.md#chat-and-rooms)); C2 mailbox deposit is not needed for 1.0. Open: default history, room lifetime.
- [ ] U9. Screen findings of U5. Done: Home empty text and own short form, Add (nobody nearby), Backup (button text, privacy warning), Settings hints, contact Rename, contact actions (chat). Language choice done. Backup file and splitting among friends done. Add confirmation done. Restore feedback done (says the account is back, the address is on Home, do not use the old device at the same time). Desktop shortcuts done (Ctrl+N add, Ctrl+, settings, Esc back); Copy is the share button and the tray Quit is the pause, so no more of those. Left: last seen.

- [ ] U10. Modern light UI: redo the simple mode screens after the look in [IM-Clients](IM-Clients.md#1-simple-and-expert-mode) (Look and feel): bottom or side bar (Chats, People, Me), avatars, one accent, dark and light theme, one task per screen, same strings on phone and desktop. Done: "Pair in person" button on Home (Android, Qt); Qt: theme (light or dark like the system, one accent, rounded controls), Home with a bottom bar (Chats, Me), avatars in the list. Android: the same theme (light and dark through `values/styles.xml` and `values-night`), rounded controls, Home with a bottom bar and avatar rows, written but only syntax checked (no SDK here, never seen on a device). The nickname hint now says that only the part before the @ is chosen. The other pages follow: one main button per page (blue), Back and Later are quiet text buttons, hints are muted, the Add page has a title, the chat window uses the same theme (Qt, seen in screenshots except the chat window; Android: Add and Back only, syntax checked). Android Contact (large avatar, state, one blue button, Remove in red), Chat (header with back and avatar, message bubbles, rounded input with a blue Send, the menu for Clear, Leave and Invite) and Welcome and Restore buttons are done the same way, syntax checked only. Android Settings (cards for general, network, profile and advanced, muted hints, blue Save), Backup (code in a monospace card, blue Save, cards for file and friends) and the friends' shares follow. Room invitations as QR code, scanning them, and reading a QR code from a picture file (Android; Qt open). Device feedback: Home refreshed by rebuilding the page, which flickered (now it fills the open page in place); buttons were thin (now 56 dp high, bold, rounder). Device feedback: controls were hidden under the system bars (edge to edge on Android 15), fixed with window insets. Open: look at all of it on a device, a nicer empty state, screenshots in the docs.

## Waiting

- [-] iOS wrapper and on-device checks (devices).
- [-] ESP32 firmware (a board cannot run alone yet; host heap measurements say a `lite` relay should fit, flash size, stack and signature time are open; the parts list for a standalone relay is in [IM-Radio](IM-Radio.md#9-standalone-esp32-relay-goal-after-10)): the dongle (`firmware/dongle`, ESP32-C2, C3, C5, C6, C61) builds but has not run on a board. The PC side (serial wire, finding the dongle, beacons, first contact) is done and tested with software dongles; the Android app does not use a dongle yet; one dongle serves up to 4 neighbours. Xtensa chips (ESP32, S2, S3) need the Espressif toolchain. Goal after 1.0, decided by Ali: every ESP32 board as a standalone, fully automatic router and relay ([IM-Radio](IM-Radio.md#9-standalone-esp32-relay-goal-after-10)); first a memory feasibility test of the existing node on ESP-IDF for the C6. The USB port serves a plugged-in PC or phone with the mesh (serial protocol on the C3 and C6, network adapter on chips with a full USB controller); power output depends on the board. Also open: LoRa boards, BLE link on Android, airtime and energy measurements (hardware).
- [-] Independent security review of routing, the handshake, the sealed messages and the cell layer (people).
- [-] Android developer verification and the release key: Ali registers `com.kutlusoy.indiemesh` and sets the environment `android-release`, step by step in [the signing guideline](../platform/android/guideline-distribution-and-signing.md) (sections 3, 5 and 7).
- [-] Run the [device test](IM-Devicetest.md) on two phones and a PC (Ali). The static ARM programs (Raspberry Pi, OpenWrt, DD-WRT with an ARM CPU) are built in CI and released, but not yet run on a board or router.
- [-] Usability test with five people; installers and signed builds (people, certificates).
- [-] The 1.0 tag and publishing releases: Ali's decision, after the review.

## Rules

- `.indie` is the only active address suffix ([Address](IM-Identity.md#2-address)). `.anon` stays reserved.
- English in the repository, no marketing wording, no promises beyond what tests show.
- Every new bound is configurable and tested at its limit.
- A feature that is off by default (gateway) stays off by default; relaying is on by default.
- A finding that a test exposes is fixed in the same item, with a test.
- Nothing is added that the one job does not need.
