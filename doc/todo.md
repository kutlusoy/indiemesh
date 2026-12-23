# IndieMesh: Work list

Status of the work that remains after IM-0032 to IM-0041. Items are done in order, one commit each. An item is done when its tests pass, `cargo fmt`, `clippy -D warnings` are clean, the documents it touches are current and the commit is pushed to `init`. Nothing here is asked about before it is started; a question is asked only when the item cannot be decided from the documents (IM-0035 principles, IM-0032 decisions).

Legend: `[x]` done, `[ ]` open, `[-]` blocked on hardware, people or an outside decision.

## A. Applications

- [x] A1. SOCKS5 proxy (`im-app::socks`): CONNECT with no authentication on a loopback listener, IPv4, IPv6 and host names, reply codes mapped from gateway status, bounded connections and buffers, polled together with the node. Test with an echo service through gateway and proxy.
- [x] A2. Gateway selection and failover (`im-app::gateway::Client`): trusted gateway first, then nearest announced; opens the routed session when needed; the next candidate is used when one fails, with back-off; failed state is not reused silently.
- [x] A3. Router unit tests: forwarding, hop limit, errors, queues and rate limits without the simulator.

## B. Routing

- [x] B1. Simulator adversaries: lying neighbours (low metrics), black holes, partition and merge, replayed announcements, announcement and data flooding from several neighbours. Assertions on delivery, bounds and recovery time.
- [x] B2. Conformance vectors for routing frames (`doc/vectors.md`) and randomized corruption tests for the routing, application, gateway and SOCKS decoders. Open: handshake transcripts, record and fragment vectors, coverage guided fuzzing (tracked as B5).
- [x] B3. Proof of work design for announcements (IM-0034 section 8.1): work travels with the announcement, routers rank by work and never threshold. Implementation is tracked as B7 and waits for the wire format decision.
- [x] B4. Multipath stage 1 (IM-0034 section 5.1): sessions and handshakes move to the next candidate hop when the best one stalls. Open: using several paths at once (stage 2, not planned until a deployment needs it).

- [x] B7. Announcement work implemented: version 2 announcement with nonce, mining, eviction ranked by work (IM-0034 section 8.1). Simulator test with an identity flood done. Open: the freeze of the wire format.
- [ ] B5. Done: open handshake and fragmented profile vectors with fixed entropy (`im-session/tests/vectors.rs`, `doc/vectors.md`). Open: vectors for groups and multipath (IM-0029, IM-0030), `cargo-fuzz` targets for the decoders (needs a nightly toolchain, not run in CI).

- [x] B6. Per neighbour share of the 16 pending routed handshake slots, so one neighbour cannot hold them all.

## C. Links

- [x] C1. UDP listener with the reliable transport (`UdpListener` carries `RecordStream` sessions).
- [x] C2. Pacing and rate estimate in the reliable transport (IM-0040). Open: a wider selective acknowledgement field for long fat paths (tracked as C5).
- [x] C3. Open admission in the mDNS adapter and the route bridge (`Mdns::poll_open`, `DiscoveredRoutes::observe_open`, `poll_mdns_open`).
- [x] C4. IM-0036 open point 6: corruption tests for the handshake messages and proof records, Retry length bound. (The open profile already signs the handshake hash; the closed profiles of IM-0005 are unchanged.)

- [x] C5. Selective acknowledgement widened to 256 bits; `Config::window` up to 256 (default 64). Open: reordering tolerance in loss detection (tracked as C6).
- [x] C6. Reordering tolerance in the reliable transport: jitter larger than the packet spacing triggers spurious fast retransmits (loss detection by three later acknowledged packets) and collapses the window. Use a time threshold as in RACK.

## D. Platforms and interfaces

- [x] D1. C ABI version 1 (`im-capi`, `indiemesh.h`) for links, listeners, channels and datagrams with a C test in CI. Open: routing, gateway and SOCKS, trust store and backup functions in the ABI (tracked as D4); migration of the `im-mobile` functions onto it.
- [x] D2. The vectors run in the workspace test job of CI on Linux, macOS and Windows (`crates/im-route/tests/vectors.rs`). The bare-metal job builds every crate except `im-app` (a std crate; its build for RISC-V failed since the chat example and broke the job, now excluded).
- [x] D4. C ABI extended: routing, gateway operation, SOCKS proxy with automatic gateway choice, local trust (`im_trust_*`), identity backup (recovery code, password file, shares). Not in the ABI: keystore access on Android and iOS and the Kotlin and Swift wrappers (part of D3, needs devices).
- [-] D3. iOS wrapper and Android on-device checks: need devices. Radio adapters are section K.

## E. Documents

- [x] E1. Anonymity layer design sketch (IM-0042): threat model, building blocks, candidate circuits and hidden services, costs, decisions needed before code, what is not promised.
- [x] E2. README, IM-0032 status and the review are current as of this list; repeat after each larger change.
- [x] E4. A new internal security review of routing, the routed handshake, the gateway, the SOCKS proxy, the UDP listener and the C ABI, written as a document with findings and fixes (`doc/security-review-2026-12-22.md`). Follow-up: a per neighbour share of the pending routed handshakes (tracked as B6).
- [-] E3. Independent security review and audit.

## Rules

- `.indie` is the only active address suffix (IM-0038). `.anon` stays reserved for E1.
- English in the repository, no marketing wording, no promises beyond what tests show.
- Every new bound is configurable and tested at its limit.
- A feature that is off by default (gateway, forwarding for others) stays off by default.
- Findings from tests that expose a defect are fixed in the same item, with a test.
- [x] F0. Freeze plan written (IM-0043): meaning, version carriers, inventory, conditions, steps.
- [x] F1. Pinned vectors exist for every format of IM-0043 section 4: routing, open and closed handshakes, Retry, profiles (datagram, fragmented, reliable, record stream), groups, transport packets, application frames, gateway, routed packets, address, backup (`doc/vectors.md`).
- [x] F2. Independent check in Python (`tools/conformance/check.py`, runs in CI, shares no code with the crates): routing announcements with signature and work, the complete open handshake (own Noise XX implementation, both proofs and the first record), application frames, gateway requests, address, transport packets, multipath group records.
- [x] F3. Open points decided in IM-0043 section 6 (strict decoding rule, compact announcement and route privacy out of scope for 1.0, frame header and transport unchanged); IM-0034 updated.
- [~] F4. Deprecation rule written (IM-0043 section 7). Open: the 1.0 tag, only after F1, F2 and the review state are settled (needs E3 for "reviewed"); the tag is Ali's decision.

## G. Usability: simple mode and expert mode (IM-0044)

- [x] G1. Facade `im-app::easy` (`Easy::start`, `status`, contacts, block, `BackupReminder`, expert flag, `node_mut` as the expert door) with tests over loopback TCP, including the Mesh state (a node two hops away) and MeshWithInternet (an announced gateway, only while the bridge is allowed). Persistence is wired in the desktop app (`im-desktop` store); the Android app uses it when G4 lands.
- [x] G2. `Limits` (validated, defaults of the node) and the saved state (`Easy::save`, `Easy::restore`: settings, limits, contacts with labels and blocks, backup reminder; strict format `IMST` 1). The platform stores the file.
- [x] G3. String catalogue `i18n/en.json` and `de.json` (50 keys for the simple screens), `tools/strings.py check` (same keys and placeholders, no technical term in `simple.*`, no long dash; in CI) and the Android resource files generated from it (`strings.py android`, up to date check in CI). Other platforms read the same JSON.
- [ ] G4. (Plan: IM-0049; steps 1 to 4 written (`SimpleActivity`, `SimpleHost`, `SimpleService`; first compile is CI); open: QR code and scan, Keystore wrapping, screenshots.) Android simple screens: welcome, home with QR code, add contact, contact, backup and restore, settings with three switches. Replace the current test form (kept as expert screen).
- [ ] G5. Android expert screens: state, limits, manual links, trust editor, raw backup formats, log, SOCKS5 and gateway.
- [ ] G6. Backup reminder logic (once after first use, then at intervals until done, then never).
- [-] G7. Usability test with five people (needs real people and devices).
- [x] G8. C ABI: `im_easy_*` (new with saved state, status, address, contacts, block, save, settings, backup reminder) over the same `ImNode`; header and test updated. `im_node_new` keeps its behaviour (no routing until asked).

## H. Versions and releases (IM-0045)

- [x] H1. One version file per program (`VERSION`, `platform/android/VERSION`), `tools/version.py` (check in CI), `im_version()`, `indie-chat --version`, version in the Android app.
- [x] H2. Release workflow for Linux, macOS, Windows and Android, draft release only. Not yet run; the first run may need corrections (runner labels, packaging).
- [~] H3. Tag driven release (`v0.0.x` pushes build and publish every file; Android signed with the release key from the environment `android-release`, else with the public test key and marked pre-release; `.aab` for Google with the release key). Open: the first real run, the release key and Google developer registration (maintainer), iOS release (needs the iOS wrapper, D3), package formats for distributions.

## I. Licensing and outside components

- [x] I1. License decided: MIT (`LICENSE`, `license = "MIT"` in every crate). All dependencies are MIT, Apache-2.0 or BSD compatible. Rule: no AGPL or GPL code is copied into the repository (IM-0046).
- [x] I2. NoModem evaluated (IM-0046): not useful now, no code taken over; license-safe seam described.

## J. Desktop apps for Windows and Linux (IM-0047, IM-0048)

- [x] J1. Crate `im-desktop`: `text`, `store`, `model` without a window, 12 tests.
- [x] J2. Control channel (IM-0048): `control` module with server (local port, token file, one line per connection, strict limits) and client `request`; 3 tests incl. wrong token and oversized line. `connect` follows with J7.
- [x] J3. Program `indiemesh`: `run` (daemon with model and control channel), `status`, `address`, `contacts [add|block|unblock|remove]`, `backup [done]`, `stop`, `--data-dir`, `--version`; output in the system language; end to end test with a real daemon process (restart keeps address and contacts).
- [x] J4. Linux service: `indiemesh service install|uninstall|start|stop|status [--system]`; user unit by default, system unit with `DynamicUser`, `StateDirectory=indiemesh` and hardening; uninstall keeps data and identity; 4 tests with a recording systemctl. Not run against a real systemd here (the container has none): to be tried by hand.
- [x] J5. Windows service (`winservice`, crate `windows-service`): install with automatic start under LocalService, data in `%ProgramData%\IndieMesh` restricted with `icacls`, start, stop, status, uninstall (keeps data), entry point `run --service` with stop and shutdown handling. Type-checked and clippy clean for `x86_64-pc-windows-gnu`; never run on Windows: to be tried by hand from an administrator prompt (the CI Windows host builds and tests the rest).
- [x] J6. Qt 6 window `indiemesh-gui` (`platform/desktop/qt`, CMake, client of the control channel, starts a node for the session if none runs): welcome, home with contacts, add with nearby list, contact (block with confirmation, remove), backup, restore, settings (bridge, background service, visible to nearby, expert switch with confirmation); texts from `i18n`; self test and screenshots offscreen in `CI Desktop` on Linux and Windows. Open (G4/G5 level): QR code, relay switch (no control command yet), connect screen for experts.
- [x] J7. Network glue (`net`, `nearby`): the daemon listens on TCP and UDP (default port 47474, else a free one, saved in `net.conf`), accepts every peer (open network), `connect HOST:PORT` / `udp:HOST:PORT`, remembers up to 16 addresses (`known.txt`) and redials them every 30 s while alone; multicast DNS browsing on every IPv4 interface, nearby people are dialled with their identity pinned (one every 2 s, retry after 60 s), announcing yourself is opt-in (`indiemesh visible on`, off by default, IM-0006) with a switch in the Qt settings and a nearby list on its add page; `nearby` command. Tested: TCP, UDP, ports, memory, interface selection; two real daemons found each other through mDNS on this host. Open: a TCP handshake runs on the node thread (a slow client delays it up to 5 s); mDNS is IPv4 only (the adapter's limit); the visible switch is global, not per network.
- [x] J8. Release: desktop archives with the node program and the window: Linux x86_64 and arm64 (Qt libraries bundled, checked here with a clean library path and the offscreen self test) and Windows x86_64 (`windeployqt`), licenses included; the workflow is not run yet (Qt install on Windows through `aqtinstall` is from memory). macOS and installers later (J10).
- [x] J9. Identity in the system store (`vault.rs`: DPAPI on Windows, Secret Service through `secret-tool` on Linux), file fallback, marker against silent loss, migration of an existing file (IM-0047 section 4). Open: macOS keychain (needs a native call, no secret in arguments), real runs on both systems.
- [x] J0. Workflows: one `CI` workflow for every push (no downloadable files) and one `Release (all platforms)` workflow that creates the files; duplicate tests removed from the release workflow, Android signing in the release workflow through the protected environment `android-release` (secrets, expected fingerprint, registration challenge rejected); needs the secrets set up by the maintainer and a first real run.
- [-] J10. Installers (MSI, `.deb`, AppImage), signed builds, usability test on both systems (needs certificates and people).

## K. Radio mesh (IM-0050)

- [x] K0. Relaying on by default in every app (`Settings::default`, desktop `relay on|off`, `relay` line in `home`, Qt switch, C ABI bit 1 applies at once; `Node::set_forwarding` switches the router while running). Docs changed from opt-in to on-by-default and switchable (IM-0012, IM-0019, IM-0032, IM-0034, IM-0035, IM-0044).
- [x] K1. Simulated radio medium (200 octet MTU, loss, airtime budget) under a datagram link; routing and routed datagrams tested across IP and radio hops. Found: end to end sessions do not fit a radio hop (record 1200 octets, see K1b). The `RadioPort` trait moves to K3.
- [x] K1b. Session record size follows the path MTU (`routed::session_mtu`, `RecordStream::constrained` from 96 octets): a session and a transfer cross a lossy 200 octet radio hop in the test. Open: a session does not resize if its path later changes to a smaller one.
- [ ] K2. Compact radio profile: design, sizes, vectors, review notes.
- [ ] K3. Serial dongle protocol and host driver, tested against a software dongle.
- [-] K4. ESP32 firmware (ESP-NOW, LoRa) on the `no_std` core: needs hardware.
- [-] K5. BLE link on Android: needs devices.
- [-] K6. Airtime, memory and energy measurements on real hardware.

## L. Programs on the mesh (IM-0051)

The goal is an offline internet for any program; the chain tip sync over radio is the first concrete case. Order: L1, L3, L2, L4, L5, then L6 and L7.

- [x] L1. Service announcements: signed records with hashed service ids, bounded and expiring, so a node can list who offers `chain/1` (IM-0051 section 5, wire frame kind 4).
- [x] L2. Local bridge (IM-0051 section 7): `indiemesh expose <service> <host:port>` and `indiemesh dial <address>.indie <service> <port>`, so unchanged TCP programs (chain nodes) use the mesh.
- [x] L3. Topics: signed messages, duplicate suppression, bounded fanout flooding, validation callback (IM-0051 section 6, wire frame kind 5); lazy gossip is not built.
- [x] L4. Scenario test (`im-app` node tests, module `radio`): ten nodes, one hub, one gateway; the tip reaches everyone, also without the gateway; and with some nodes behind a simulated radio hop (needs K1b, L1, L3).
- [x] L5. Example applications (`crates/im-app/examples/minichain.rs` and `webpage.rs`, both tested) on L1 to L3: a chain like program and a web page over the bridge.
- [x] L6. Names (IM-0051 section 9; the simple mode UI for suggestions is open): petnames and signed name suggestions for services (IM-0051 section 9).
- [x] L7. Deferred delivery (store and forward) for offline receivers (IM-0051 section 10: `im_session::sealed`, `im_app::mail`; no daemon command or screen yet).


## M. Refocus (IM-0052)

The review of the plan against the one job (an open, permissionless, small alternative network with `.indie` services, honest anonymity and beacon bootstrap). Decisions are in IM-0052 section 7.

- [x] M0. Review written (IM-0052): the layers that are the protocol, keep and demote list, anonymity analysis, beacon design.
- [ ] M1. Beacon (IM-0052 section 5): format, vectors, IP multicast and broadcast sender and receiver in `im-discovery`, bounded, tested on loopback; mDNS demoted to an extra source.
- [ ] M2. Cell layer design (IM-0052 section 4.3): frame kind 6, layer keys, padding, rendezvous through service records, simulator tests of the claim "no relay learns both ends"; ship only after an outside review.
- [ ] M3. Mark the legacy parts (IM-0013 to IM-0016, IM-0021 to IM-0030, `im-pq`) as history and out of the freeze; default build excludes what the open network does not use.
- [ ] M4. Normative document set for the freeze (IM-0052 section 6).
- [ ] M5. Finish G4 (QR, Keystore) and stop adding screens; drop "split among friends" from the simple mode.
