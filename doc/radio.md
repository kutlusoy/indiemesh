# Radio mesh

LoRa, ESP-NOW, BLE and other carriers without an IP network.

Contents: [Radio Mesh (LoRa, ESP-NOW, BLE)](#radio-mesh-lora-esp-now-ble); [Evaluation of NoModem as an Uplink Radio](#evaluation-of-nomodem-as-an-uplink-radio)


## Radio Mesh (LoRa, ESP-NOW, BLE)



The network must also run where there is no IP network at all: between radios. This document fixes the approach so that the first steps can be built and tested on the host before any hardware exists. Nothing here has been run on a radio yet.

### 1. Principles

1. **One network, one routing layer.** A radio link is only another kind of link under the routing of [Routing Design](routing.md#routing-design). A message may cross Wi-Fi, LoRa and BLE hops; the end to end session ([Routing Design](routing.md#routing-design) section 1) does not know. No radio specific logic enters `im-core`, `im-route` or `im-session`.
2. **Open and permissionless** as everywhere ([Open Network Principles](architecture.md#open-network-principles)). No central provisioning, no shared network key. Bluetooth SIG Mesh is not used: its provisioning and network keys assume an owner who admits devices, which is the opposite of the open network. BLE carries ordinary IndieMesh links.
3. **Relaying is on by default** ([Open Network Principles](architecture.md#open-network-principles) section 4). A radio node that hears neighbours forwards for them within its airtime budget; the owner can switch it off.
4. **Airtime is the scarce resource.** Every radio link has a budget (duty cycle, bytes per hour) that the router obeys; excess traffic is queued fairly or dropped, never sent past the legal or physical limit.

### 2. Link classes

| Class | Typical MTU | Rate | Range | Notes |
| --- | --- | --- | --- | --- |
| IP (TCP, UDP) | 1200 and up | high | any | existing |
| BLE (L2CAP channels, GATT as fallback) | 100 to 500 | 0.1 to 1 Mbit/s | 10 to 100 m | phones; connection based, low power |
| ESP-NOW (ESP32) | up to 250 | about 1 Mbit/s | 100 to 500 m | no pairing needed, broadcast and unicast |
| LoRa | 51 to 222 depending on spreading factor | 0.3 to 12 kbit/s | km | duty cycle limits (EU 868 MHz: 1 % per sub band) |

The routing frame of [Routing Design](routing.md#routing-design) (129 octets plus record overhead) fits ESP-NOW and LoRa at moderate spreading factors. Slower LoRa settings need the compact profile of section 4.

### 3. The radio port

The host side sees every radio through one small interface, in the spirit of IM-0032 section 5:

- `mtu()`, `cost()` (routing metric from the class and current rate), `airtime_budget()` (octets or microseconds still allowed in the current window);
- `send(frame)`: one bounded frame, no delivery guarantee (a radio link is a datagram link, like UDP; [Reliable transport over datagram links](links.md#reliable-transport-over-datagram-links) gives reliability on top where an application needs it);
- `receive(out, deadline)` and a neighbour list (short link addresses seen recently, with signal quality).

`im-app` gets a link variant that wraps a `RadioPort`, treated like `Udp`: unreliable, small MTU, a single lost frame does not end the link. **Dongle model:** most phones and PCs cannot drive LoRa or ESP-NOW directly, so a radio is a small device on USB or BLE that speaks one framed serial protocol (length prefixed, checksummed, with the commands above). One host driver then serves every radio; only the firmware differs per chip. An ESP32 with LoRa can also run the node itself (the `no_std` core builds for bare metal, see CI), then it is its own host.

### 4. Compact profile (to be designed and reviewed)

The open handshake ([Open Link Handshake Profile](links.md#open-link-handshake-profile)) does not fit a 51 to 222 octet frame at a few kbit/s. For radio links:

- **Pre-authenticated neighbours.** Two nodes first meet over any richer path (Wi-Fi, BLE, a contact exchange by QR code) or accept the first key they see (trust on first use, a local decision per [Open Network Principles](architecture.md#open-network-principles)) and cache each other's identity. Later radio sessions use a short handshake against the cached key with ephemeral keys, in the style of Noise IK, sized to fit a few frames.
- **Link addressing.** Neighbours are addressed by a 4 octet short id derived from the peer identifier, local to the link; the full identity is only inside the handshake.
- **Beacons** are short, unsigned hints that say only "a node is here, short id, capabilities"; they are verified by the handshake, never trusted.
- **Security level.** The compact profile is classical (X25519, Ed25519) unless a measured post-quantum variant fits; the end to end session on top still uses the full handshake, so the radio hop sees ciphertext only. The reduced level of the radio hop is documented and needs its own review (IM-0032 decision 5).

### 5. Airtime and routing

- Announcement interval and queue depth become **per link class**: on LoRa an announcement every few minutes, on IP every 20 s. The router already suppresses duplicates (Trickle style); radio classes use a stronger suppression factor.
- The router keeps one budget per radio link and spends it fairly across sources ([Routing Design](routing.md#routing-design) budgets); unicast is preferred over broadcast.
- Flooding is never used for data ([Routing Design](routing.md#routing-design) section 2).
- **Regional rules.** The radio driver needs the region (frequency plan, duty cycle, power). Until the owner sets it, a LoRa radio only listens.

### 6. Roles on devices

| Device | Radios | Role |
| --- | --- | --- |
| ESP32 with LoRa board | ESP-NOW, LoRa | standalone relay or leaf, solar or battery |
| Phone | BLE directly, LoRa through a dongle | endpoint and relay while charging ([Simple Mode and Expert Mode](clients.md#simple-mode-and-expert-mode)) |
| PC, Raspberry Pi | USB dongle | stationary relay, and a gateway when it has internet ([Application gateway](applications.md#application-gateway)) |

### 7. Steps

- **K1** (done in part) A simulated radio medium on loopback (200 octet MTU, loss, airtime budget) carries a datagram link in the `im-app` tests: routes form across IP and radio hops, routed datagrams arrive despite loss, an exhausted budget silences only the radio hop. First result: routed end to end sessions did not fit a radio hop, because a session record was 1200 octets. **K1b (done):** the session record size follows the path MTU, down to 96 octet datagrams. The `RadioPort` trait itself comes with K3, together with the compact profile, because the existing link handshakes are tied to UDP sockets.
- **K1b** (done) Session record size from the path MTU (`routed::session_mtu`, `RecordStream::constrained`): a session with a transfer crosses a lossy radio hop in the tests. A later switch to a path with smaller datagrams is not handled.
- **K2** Compact profile: design, size on paper, vectors, review notes. Host only.
- **K3** Serial dongle protocol and host driver, tested against a software dongle.
- **K4** Firmware for ESP32 (ESP-NOW, then LoRa) on the `no_std` core. Needs hardware.
- **K5** BLE link on Android (L2CAP channel, discovery through the existing Nearby code). Needs devices.
- **K6** Measurements of airtime, memory and energy, recorded with the profile. Needs hardware.

Exit: two ESP32 class devices exchange authenticated messages over a radio link, and a relay forwards between two different radio types (IM-0032 phase 6).


## Evaluation of NoModem as an Uplink Radio



### 1. What NoModem is

Firmware for the ESP32-S3 (ESP-IDF 6.1.1, C) that uses the chip's Wi-Fi radio as a software-defined radio and implements an LTE phone on it: a cell scanner (receive only) and a connected mode with a software SIM that gives an `esp_netif` with an IP address and normal sockets. Its own code is AGPL-3.0-or-later. `third_party/` and parts of `components/` carry srsRAN code (AGPL-3.0), esp-sdr (GPL-3.0) and onomondo-uicc (GPL-3.0, BSD-3-Clause for some files), esp-dsp (Apache-2.0).

### 2. Does it help IndieMesh

The only fit is the uplink of an internet gateway ([Application gateway](applications.md#application-gateway)): a small, cheap node that reaches the internet over a mobile network without a modem chip. Today it does not meet that need, by the project's own statement:

| Point | NoModem today | What a gateway needs |
| --- | --- | --- |
| Where it may transmit | A cabled, authorized test lab only; transmission is off by default | Public operator networks |
| Cells | One cell per build, with tables made for that cell number; 10 MHz band 1 (20 MHz experimental) | Any cell, roaming |
| Link | Ends after about a minute or 20 uplink packets, then reconnects | Hours |
| Packet size | MTU 80 octets, UDP payload 52 | At least the routed MTU ([Routing Design](routing.md#routing-design)) |
| Speed | 0.4 to 2 s per small packet | Interactive traffic |
| CPU | The radio owns core 1 | Room for a mesh node |

Receive-only scanning does nothing for a mesh. Using the Wi-Fi radio as a raw I/Q front end is a separate idea (a new link technology for IM-0008) and not evaluated here.

Verdict: not useful for IndieMesh now. It becomes interesting if its roadmap items (longer links, any cell, larger packets) are done and a legal operator path exists. This document records the seam so that the question can be answered quickly later.

### 3. License-safe way to use it later

IndieMesh is under the MIT license (decided 2026-12-22). MIT does not allow absorbing AGPL or GPL code: copying NoModem code into this repository would bind the whole combined work to AGPL-3.0-or-later, and the GPL files to GPL-3.0. Nothing from NoModem has therefore been copied.

If it is wanted later, this keeps the licenses apart:

1. NoModem stays unmodified, in its own repository, under AGPL.
2. An **uplink adapter** is a separate program that links NoModem's `lte_netif`. It is AGPL-3.0-or-later as a whole, lives in its own repository (or directory with its own LICENSE) and offers its source to its users, as the AGPL requires also for network use.
3. The adapter and IndieMesh talk only over a plain interface that carries no code: an IP link (UDP or TCP sockets, the way the gateway client already uses the internet) or a serial frame protocol. The IndieMesh side needs no change for that, since a gateway only needs "an internet connection" ([Application gateway](applications.md#application-gateway)).
4. The wire format and the C interface of IndieMesh stay under IndieMesh's own license; the adapter uses only the published interface.

Whether two programs that exchange data over a socket are separate works is the usual reading of the AGPL, but this is not legal advice; get a legal opinion before shipping a combined image.

### 4. Legal note

Transmitting on LTE frequencies without the operator's permission is illegal in most countries. IndieMesh does not support doing so. Any use of NoModem's transmit path is for a shielded lab with an authorized test cell, as its README requires.
