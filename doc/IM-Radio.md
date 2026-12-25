# Radio mesh

The network must also run where there is no IP network: between radios (LoRa, ESP-NOW, BLE) and over carriers that are not the internet. Nothing here has run on a radio yet; the approach is fixed so the first steps can be built and tested on the host.

Contents: [1 Principles](#1-principles); [2 Link classes](#2-link-classes); [3 Radio port](#3-radio-port); [4 Compact profile](#4-compact-profile); [5 Airtime and routing](#5-airtime-and-routing); [6 Other carriers](#6-other-carriers); [7 Roles](#7-roles); [8 Steps](#8-steps).

## 1. Principles

1. **One network, one routing layer.** A radio link is another kind of link under [IM-Routing](IM-Routing.md#1-decision-and-model). A message may cross Wi-Fi, LoRa and BLE hops; the end to end session does not know. No radio logic enters `im-core`, `im-route` or `im-session`.
2. **Open and permissionless.** No provisioning, no shared network key. Bluetooth SIG Mesh is not used: its provisioning assumes an owner who admits devices. BLE carries ordinary IndieMesh links.
3. **Relaying is on by default** within the airtime budget; the owner can switch it off.
4. **Airtime is the scarce resource.** Every radio link has a budget (duty cycle, bytes per hour) the router obeys; excess is queued fairly or dropped, never sent past the legal or physical limit.

## 2. Link classes

| Class | Typical MTU | Rate | Range | Notes |
| --- | --- | --- | --- | --- |
| IP (TCP, UDP) | 1200 and up | high | any | exists |
| BLE (L2CAP, GATT fallback) | 100 to 500 | 0.1 to 1 Mbit/s | 10 to 100 m | phones; connection based |
| ESP-NOW (ESP32) | up to 250 | about 1 Mbit/s | 100 to 500 m | no pairing, broadcast and unicast |
| LoRa | 51 to 222 by spreading factor | 0.3 to 12 kbit/s | km | duty cycle (EU 868 MHz: 1 % per sub band) |

The routing frame (129 octets plus record overhead) fits ESP-NOW and LoRa at moderate spreading factors; slower LoRa needs the compact profile.

## 3. Radio port

The host sees every radio through one small interface: `mtu()`, `cost()` (metric from class and current rate), `airtime_budget()`, `send(frame)` (one bounded frame, no delivery guarantee, like UDP; [IM-Links](IM-Links.md#6-reliable-stream-over-udp) adds reliability where an application needs it), `receive(out, deadline)` and a neighbour list (short link addresses with signal quality). `im-app` gets a link variant that wraps a `RadioPort`, treated like UDP: unreliable, small MTU, one lost frame does not end the link.

**Serial protocol** (`im-radio`). Each message is COBS encoded and ended by a zero octet; decoded it is type (1), body, CRC-16/CCITT-FALSE over both (2). A bad frame is dropped and the stream resynchronises at the next zero.

| Type | Direction | Body |
| --- | --- | --- |
| 1 Ask | host to dongle | none |
| 2 Info | dongle to host | class (1 LoRa, 2 ESP-NOW), MTU (2), budget in octets per hour (4), cost (2) |
| 3 SetRegion | host to dongle | 1 EU868, 2 US915, 3 AS923, 4 open carrier |
| 4 Send | host to dongle | one frame of at most 255 octets |
| 5 Refused | dongle to host | 1 no region, 2 budget spent, 3 too large |
| 6 Recv | dongle to host | RSSI (1), SNR (1), frame |

The host driver `Dongle` implements `RadioPort` over any byte `Wire`; `soft::Soft` is the same protocol as a software dongle on a shared `Medium`, used by the tests and as the check for a firmware port. `im_app::radio::RadioLink` wraps a `RadioPort` as a node link (`Node::attach_radio`): it opens the session with the compact handshake (the initiator repeats message 1 every 400 ms, the responder repeats its reply until the first record arrives) and then carries one record per frame, like a datagram link, with the dongle's cost as routing metric. One radio serves several neighbours: on the PC every link reads through one shared dongle and each frame is passed to all links, which keep what authenticates and drop the rest (a failed authentication costs one AEAD check, and no id travels in the frame). The frame needs an MTU of at least 96 octets. Not yet: fragments for MTUs below 96.

**On the PC (`indiemesh`).** The program looks for a dongle by itself: a USB serial port of Espressif, WCH or Silicon Labs (or the port named by `radio=PORT` in `net.conf`), opened without DTR so that boards are not reset, 115200 baud. An ESP-NOW dongle gets the region `Open`; a LoRa dongle stays silent until its owner sets a region. Without a link the node sends a radio beacon every 3 seconds: one frame of 33 octets, the tag `0x42` and the 32 octet public key of the identity. Hearing a beacon of another identity is the first contact (trust on first use, a local decision, nothing is stored): the node with the smaller identity starts the compact handshake, the other waits for exactly that identity, for 4 seconds, and a failed attempt is tried again at the next beacon. A beacon proves nothing; the handshake does. The node keeps beaconing and links with every node it hears, up to 4 per dongle (a node it is already linked to is ignored); a lost neighbour is linked again at its next beacon. If the dongle is unplugged the node scans again every 5 seconds.

**Dongle model.** Most phones and PCs cannot drive LoRa or ESP-NOW, so a radio is a small device on USB or BLE speaking one framed serial protocol (length prefixed, checksummed). One host driver serves every radio; only the firmware differs per chip. An ESP32 with LoRa can run the node itself (the `no_std` core builds for bare metal), then it is its own host.

## 4. Compact profile

The open handshake ([IM-Links](IM-Links.md#2-open-handshake)) takes four flights and 428 octets, too much for 51 to 222 octet frames at a few kbit/s. Two nodes that already know each other use a shorter one.

- **Pre-authenticated neighbours.** Two nodes first meet over a richer path (Wi-Fi, BLE, a QR contact, or the open handshake over fragments) or accept the first key they see (trust on first use, a local decision) and cache each other's identity. Radio sessions between them use the compact handshake and are datagram sessions (sequence numbers and a replay window, because a radio loses and reorders frames). A stranger is not served on radio; it must meet the node over another path first.
- **Shared secret.** Contacts with a shared secret use `Noise_IKpsk2_25519_ChaChaPoly_SHA256`: the first message is the suite octet `1` and the 96 octet message (97 octets), the second is unchanged (48). The responder reads message 1 once to learn the caller, takes the secret of that contact, and reads it again under it; a plain first message (96 octets) from a contact that has a secret is refused. The secret is renewed after each session as in [IM-Links](IM-Links.md#41-shared-secret). A frame of 96 octets cannot carry it: such links stay plain.
- **Handshake.** `im_session::compact`, Noise `IK` with the prologue `IndieMesh/IM-0036/v1/compact`: message 1 is 96 octets (`e`, the encrypted static key, tag), message 2 is 48 octets (`e`, tag), 144 octets in two flights. Each message fits one frame down to 96 octets (LoRa at SF9 and faster); at SF10 to SF12 (51 octets) message 1 needs two frames from the fragment layer. The static keys are the X25519 forms of the identities (as in the sealed messages), so holding the key proves the identity and no signature travels. The responder maps the proven static key to a cached identity and refuses all others.
- **Limits.** The initiator's identity is hidden from passive observers but not from someone who later learns the responder's key. Message 1 can be replayed to make the responder answer; the replaying party cannot read or send records, so the responder delivers nothing before the first record of the initiator opens. Classical level (X25519); the end to end session on top uses the full handshake, so the radio hop sees ciphertext only.
- **Link addressing.** A 4 octet short id derived from the peer identifier, local to the link; the full identity appears only inside the cache.
- **Beacons** are short unsigned hints (short id, capabilities), verified by the handshake ([IM-Architecture](IM-Architecture.md#8-bootstrap-by-beacons)).
- **Open.** Pinned vectors and outside review before the wire freeze; the link address format and how a radio link starts the handshake (K3).

## 5. Airtime and routing

- Announcement interval and queue depth are per link class: minutes on LoRa, 20 s on IP, with stronger duplicate suppression on radio.
- One budget per radio link, spent fairly across sources; unicast preferred over broadcast; flooding is never used for data.
- The driver needs the region (frequency plan, duty cycle, power). Until the owner sets it, a LoRa radio only listens.
- The address book payload ([IM-Routing](IM-Routing.md#9-address-book-and-peer-exchange)) is IP only for now; radio neighbours are found by beacon and routing.

## 6. Other carriers

- **AREDN** (amateur radio high speed mesh) is an IP network, so it works as a plain IP link with no special code. It is routed, so the broadcast beacon does not cross its subnets; use explicit beacon targets or `connect`. On amateur bands encrypting content is prohibited in most countries (for example US Part 97, Germany) and station identification is required, which does not fit IndieMesh's end to end encrypted, anonymous traffic. Use AREDN hardware on licence free channels or leave IndieMesh off the amateur bands.
- **NoModem** (ESP32-S3 software LTE phone, AGPL and GPL code) is not useful now: it may transmit only in a cabled authorized lab, supports one cell, links end after about a minute, MTU 80. It could someday be the uplink of a gateway. Nothing of it is copied here; the MIT license does not allow absorbing AGPL code. If wanted later, it stays unmodified in its own repository and an adapter program, AGPL as a whole in its own repository, talks to IndieMesh only over an IP link (get a legal opinion first). Transmitting on LTE frequencies without the operator's permission is illegal in most countries and not supported.

## 7. Roles

| Device | Radios | Role |
| --- | --- | --- |
| ESP32 with LoRa board | ESP-NOW, LoRa | standalone relay or leaf, solar or battery |
| Phone | BLE directly, LoRa through a dongle | endpoint, and relay while charging |
| PC, Raspberry Pi | USB dongle | stationary relay, gateway when online |

## 8. Steps

- **K1, K1b (done).** A simulated radio medium on loopback (200 octet MTU, loss, airtime budget) carries a datagram link in the `im-app` tests: routes form across IP and radio hops, routed datagrams arrive despite loss, an exhausted budget silences only the radio hop. The session record size follows the path MTU down to 96 octets. A later switch to a path with smaller datagrams is not handled.
- **K2 (done).** Compact handshake in `im_session::compact` with tests; vectors and review remain.
- **K3 (done).** Serial protocol, `RadioPort` and host driver in `im-radio`, the radio link in `im-app`; two nodes join over software dongles and routes form. Several neighbours per radio and the serial `Wire` came later. Left: small MTUs.
- **K4** ESP32 boards as standalone relays. Done: the PC side (serial `Wire`, finding the dongle, beacons, first contact; tested with software dongles, never with a board). Started: the dongle firmware in `firmware/dongle` (ESP32-C2, C3, C5, C6 and C61: the serial protocol over USB or the board's serial bridge, ESP-NOW broadcast) builds in CI; it has not run on a board. The goal beyond it is below.
- **K5** BLE link on Android (L2CAP, discovery). Needs devices.
- **K6** Measurements of airtime, memory and energy. Needs hardware.

Exit: two ESP32 class devices exchange authenticated messages over a radio link, and a relay forwards between two different radio types.

## 9. Standalone ESP32 relay (goal after 1.0)

Every ESP32 board should work as a router and relay by itself, with nothing to configure: power on and it is part of the network. The dongle of the steps above is only a radio adapter for a host; this is the node on the chip.

**Behaviour.** First start makes the identity and keeps it in flash. The board beacons, accepts the open handshake from anybody, relays by default, forwards announcements and data under the airtime and memory limits of its `Config`, and needs no screen, no account and no pairing. A status LED shows: alone, neighbour found, relaying. Signed updates over the air come later. Owners can still set the LoRa region (without it a LoRa radio only listens).

**Boards.** First the RISC-V chips (ESP32-C3 and C6: ESP-NOW, and Wi-Fi as an IP link), then the Xtensa chips (ESP32, S3), which need the separate Espressif toolchain, then boards with a LoRa chip (an SX126x driver).

**Way.** The node of `im-app` needs `std` (sockets, clocks, hash maps), the layers below it are `no_std`. A relay needs only part of a node, so the first standalone relay is a cut `no_std` relay core, not the ESP-IDF build of the whole node: `crates/im-relay` (identity, beacon, compact handshake with every neighbour heard, one datagram session each, the router) and the firmware `firmware/relay` around it. The core is the same code the PC runs for those steps (`im-session`, `im-route`); only the glue is new. It forms no channels, services or topics of its own, it forwards them. It is tested on the PC against ordinary nodes over software radios (`crates/im-relay/tests/interop.rs`: two nodes that hear only the relay get routes to each other, with the relay both as the smaller and as the larger identity of each pair). The ESP-IDF build of the whole node stays an option for later and is not needed for this.

**Built.** The firmware (`firmware/relay`, [README](../firmware/relay/README.md)) builds for ESP32-C2, C3, C5, C6 and C61: first start makes the identity from the hardware random number generator and keeps it with a boot counter in two alternating sectors of the NVS partition (a write cut short by a power failure leaves the older record; the boot counter raises the announcement sequence at every start); beacon every 3 s, handshake with whoever is heard (up to 4 neighbours, shared radio, one record per frame), relaying on by default under the `lite` limits; the status LED shows alone (short blink every 2 s), neighbour linked (1 Hz), relaying (fast); the settings are chosen when the board is flashed from a text file (template `tools/relay.conf.example`, all parameters: relay on or off, beacon interval, neighbours, signature checks per second, LED pin and polarity, auto update with its keys and threshold, an optional fixed identity for tests), which `relay_config.py` turns into a 308 octet record in the third sector of the NVS partition; the build settings are the defaults when there is none. The flasher (`flash.py`, `flash.cmd`) asks whether the board becomes a **standalone** node (`relay-<chip>.bin`) or an **antenna** for another system (`dongle-<chip>.bin`). Size at the time of writing: about 780 to 900 KB of flash and 90 KB of static RAM plus the 72 KB heap, in the release profile.

**Not possible yet.** No board has run this firmware: nothing is flashed, so the first test may show faults in the radio glue, the LED pin, the flash region or timing. Open: the time of one signature check on the chip (bounds `verify_per_second`), stack use, ESP-NOW and Wi-Fi together, Xtensa chips, the SX126x driver for LoRa, configuring fixed neighbours or bootstrap endpoints (a relay on ESP-NOW has no IP neighbours), signed updates over the air (design: [IM-Radio, updates](#9-standalone-esp32-relay-goal-after-10)), and the USB port serving a host while the relay runs. The dongle firmware stays the radio adapter for a host.

**Feasibility so far (host measurements, step 1 only in part).** `crates/im-route/tests/footprint.rs` and `crates/im-app/tests/footprint.rs` count heap bytes on the PC (64 bit, so a 32 bit chip needs somewhat less). A router with the `lite` limits (4 neighbours, 256 destinations, 32 service records) holds 320 offered destinations in about 90 KiB of heap; an idle node with 4 peers, small windows and routing is a 3.7 KB struct and no heap of note. Sessions, queued frames and channels come on top, so a relay with a few neighbours should fit into the 400 KB of RAM of a C6 with room to spare; this is an estimate until it runs on a chip. Not measured: program size in flash, stack use, the time of one signature check on a RISC-V chip at 160 MHz (it bounds how many announcements per second a relay can verify, `verify_per_second`), and the radio stack running beside the node. The ESP-IDF build of `im-app` needs the Espressif toolchain and a board, and has not been tried.

**Parts for one standalone relay** (what to buy once the firmware exists; sizes and ranges are estimates, nothing is measured):

| Part | What and why |
| --- | --- |
| Board | First choice ESP32-C6 or C3 (RISC-V, ESP-NOW and Wi-Fi, 4 MB flash, USB serial). For kilometres a board with an ESP32-S3 and an SX1262 LoRa chip (for example Heltec or LilyGO T-Beam class), but only after the Xtensa toolchain and the LoRa driver exist |
| Antenna | The board's own antenna is enough at first (ESP-NOW: roughly 100 to 300 m in the open, much less in houses). LoRa needs an antenna tuned to the band of the region (868 MHz in Europe, 915 MHz in the US); never power a LoRa radio without an antenna |
| Power, indoors | A USB charger (5 V, about 1 W; a relay never sleeps, so plan for about 0.1 to 0.3 W with ESP-NOW, more with Wi-Fi) |
| Power, outdoors | A single cell Li-ion (18650 or LiPo, 2000 mAh or more) with a charger and protection board (TP4056 class or better with a battery protection circuit), plus a 5 V, 1 to 2 W solar panel for a sunny place, 5 W or more where winters are dark. A board with a charger and a battery connector saves the extra parts |
| Case | A weatherproof box with a clear window or a vent for the panel, for outdoor use |
| Not needed | A screen, a SIM card, an account, a phone or a PC after the first flash. A GPS is not used |

**What one board cannot do.** A single relay is a node with nobody to talk to: the mesh only exists when at least two devices are in radio range (two boards, or a board and a phone or PC with a dongle or its own radio). It carries no internet: for that a gateway on a PC, a Raspberry Pi or a router with a connection is needed, and a board can only relay traffic to it. Flashing the board needs a PC (or phone) once.

**USB side.** A relay board also serves what is plugged into its USB port. As network: the relay offers the mesh to a PC or phone, which then needs no radio of its own. The ESP32-C3 and C6 have a fixed USB serial port, so there it is the framed serial protocol of the dongle turned around (the host talks to the node on the board as one neighbour); the S2, S3 and P4 have a full USB controller and could appear as a network adapter (CDC-ECM or NCM). As power: most boards only take power through USB and cannot give any, so powering other devices depends on the board (a few pass the battery through a boost converter) and is not a goal of the firmware.

**Updates over the air (manifest, checks and transport built; flash slots and the apps' switch not).** The transport (`im_update::fetch`) asks a direct neighbour for the manifest, the hash list and the chunks in parts of 128 octets, so a radio record carries one; it travels as frame UPDATE 11 over any link ([IM-Applications](IM-Applications.md#2-sessions-and-channels)), a neighbour that holds an image answers (`Held::serve`), and the client checks every answer against what it asked, then the signatures, the hash list, each chunk and the whole image, so a lying neighbour only costs time (tested over a software radio: a relay fetches a 20 KB image from a node). Only a neighbour is asked, not a far node. The same manifest and checks serve every device: the boards, the desktop program and the phone app (`crates/im-update`, the field `target` names the chip or system; the signed part is 81 octets, signed by up to three of at most eight pinned keys; a chunk is 4 KiB, checked against a hash list that the manifest commits to, then the whole image against its hash). Auto update is a setting of every device and **off by default**: with it on the device fetches and installs a newer valid image by itself; with it off it only reports that one exists and the owner installs it by hand after a confirmation (on Android the system asks anyway). A board has no screen, so for it the setting is chosen when the firmware is built (`IM_AUTO_UPDATE`) until a host can switch it; the switch in the apps (Settings) follows with the transport. Rules: (1) an image is accepted only with a signature of a release key pinned in the firmware (hash based, as the post quantum decisions prefer: verification is cheap on a chip; until then Ed25519), over a signed manifest (version, size, SHA-256 of every 4 KiB chunk, the chip and the board); (2) the version in the manifest only goes up (rollback protection, also in an eFuse counter where the chip has one); (3) two image slots and a self test after the first start, the old slot returns when the test fails (`esp-bootloader-esp-idf` has the OTA slots); (4) the owner decides: off (report only, the default) or on (install on its own), and a device is never forced; (5) the image is data, so it travels as a file over the sessions that exist (any neighbour can serve chunks, the chunk hashes make relays untrusted), with the announcement as a small signed topic message; over LoRa only the announcement travels (an image of about 800 KB is days of airtime), the board takes the image over ESP-NOW, Wi-Fi or USB; (6) the apps get the signed program the same way and keep their system's own check on top; (7) no single point of power: a threshold of release keys (for example 2 of 3), the key set is a build setting so a fork ships its own, builds are reproducible so anybody can check that the signed hash is the source; old versions keep working because the wire stays compatible. Needs flash for two slots (4 MB boards; the 2 MB dongle layout has no room).

**Signing tool and keys.** `cargo run -p im-update --example sign -- ...` (head of `crates/im-update/examples/sign.rs`): `keygen` makes a release key, `sign IMAGE VERSION TARGET BOARD OUT SEED...` writes the signed manifest `OUT` and the chunk hashes `OUT.list` (one signature per seed given), `check` verifies a manifest against a key list and a threshold, `test-key N` prints the three **public test keys** (1 to 3) for bring-up: their seeds are in the source, so they protect nothing and must never be pinned in a release. Release keys are Ed25519 keys made for this purpose, one per holder, kept offline; they are **not** the Android app signing key (that is an RSA or EC key in the Java key store, held by the protected environment `android-release`, which `im-update` cannot verify, and one key for two jobs would let one leak break both). Until the holders exist a board takes the test keys: `IM_UPDATE_KEYS=<public 1>,<public 2>,<public 3> IM_UPDATE_THRESHOLD=2`, or `update_keys` in `relay.conf`.

**Announcement.** A device that holds a newer image publishes 39 octets (version, target, board, image hash; `im_update::announce`) on the topic `indiemesh/update/<target>`, one per kind of device, so every node of that kind that is subscribed hears it through the normal topic routing and asks the publisher (or any neighbour) with the transport above. It is a hint only: anybody may publish one, it carries no trust, and `Announcement::worth_asking` merely skips what is not for this device or not newer; the manifest and chunks that follow are checked as always, so a false hint costs one request.

**The relay acts on it.** `im_relay::update::Updater` subscribes to the topic of the board's device kind, and on a worthwhile announcement asks its neighbours in turn (a silent or wrong neighbour is skipped after 3 s or at once), checks every answer and hands each verified chunk to the board's image slot (`Sink::write`). With auto update on it runs to `Status::Ready` (whole image matches the signatures: mark the slot bootable and restart); with it off it stops at `Status::Available` after the signed manifest, downloads nothing, and `approve()` goes on. After 30 misses or a failed write it rests for a minute (`Failed`). Tested over a software radio: a node announces and serves, the relay ends with the 20 KB image; with auto update off it only reports; announcements for another device kind or an old version start nothing.

**The image slot on the board.** `firmware/relay` has the OTA layout (`partitions.csv`: two app slots of 1.875 MB, `otadata`, 4 MB flash; the flasher refuses a standalone node on a smaller flash) and gives `Updater` a `Sink` that erases and writes the other slot sector by sector; when the whole image checks out it selects that slot (`OtaUpdater::activate_next_partition`) and restarts. The file that is signed and sent is the bare app image `relay-<chip>.app.bin`. Not yet: rollback (the prebuilt bootloader has no `APP_ROLLBACK`, so a signed image that does not start needs USB), and nothing has run on a board.

**Programs.** The desktop programs and the Android app use the same manifest, checks, announcement and transport (`im-desktop::update`, switch and state on the expert page, [IM-Clients](IM-Clients.md)); `Node::keep_subscribed` keeps the announcement topic next to the program's own topics. They save the verified file and install nothing by themselves.
