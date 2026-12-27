# Architecture and principles

What the network is, how it is built and the rules every other document follows.

Contents: [1 The one job](#1-the-one-job); [2 Principles](#2-principles); [3 Layers](#3-layers); [4 Shutdown resistance](#4-shutdown-resistance); [5 Trust and admission](#5-trust-and-admission); [6 Consequences for the protocol](#6-consequences-for-the-protocol); [7 Anonymity](#7-anonymity); [8 Bootstrap by beacons](#8-bootstrap-by-beacons); [9 Scope](#9-scope); [10 Documents](#10-documents).

## 1. The one job

IndieMesh is an **alternative network**: any program can talk to any other without the internet, over cable, wireless or radio. It is open to everybody, needs no permission and has no central authority, so nobody can stop it. A node that offers a service is reached by a **`.indie` address** that is its key. Where it can be enforced, anonymity is the default ([IM-Anonymity](IM-Anonymity.md)).

Rules every change is measured against:

1. **Small.** The protocol carries addressed, authenticated, optionally reliable data between nodes over any link. It knows nothing of chat, chains, names or mail.
2. **Every host is a server and a relay.** One program, one role set: it forwards for others (default on), may offer services, and is a gateway when it has internet. No second kind of node.
3. **No central authority.** No directory, registry, certificate authority, bootstrap server or vote.
4. **Find each other without help.** Bootstrap by beacons on every link class (section 8).
5. **All platforms.** One wire format, one `no_std` Rust core, thin platform layers.
6. **Anonymity is stated honestly.**

## 2. Principles

The public network is open and permissionless. Anyone can join, relay, offer a service and talk to anyone without asking. No person, organization or component can exclude a node from the network as a whole. "Trustless" means no trusted third party is needed for the network to function; it does not mean nothing is authenticated. An identity is a free key pair; whether to believe anything about the person behind it is a local, optional decision ([IM-Identity](IM-Identity.md#3-trust)).

1. **Permissionless participation.** A key pair and the specification are enough. No registration, certificate, license or approval exists or can be added without breaking the protocol.
2. **No global authority.** No global block list, revocation authority, kill switch, mandatory directory or mandatory internet service (no required DNS name, server address, time server or app store). Self-revocation by the key holder is allowed because only the holder can issue it.
3. **Local freedom only.** Each node decides whom it serves, forwards for or blocks; that decision never becomes an obligation for others. Shared lists are an application feature, not protocol.
4. **Identity-independent fairness.** Identities cost nothing, so limits never depend on how trusted an identity is. Defenses use what cannot be created for free: bandwidth, airtime, memory and computation, accounted per link and per neighbour.
5. **Redundancy.** No single transport, gateway, bootstrap path or operator is required.
6. **Permissionless gateways.** Anyone may offer one; clients choose; an operator sets policy only for its own gateway.
7. **Cheap identity.** Losing a key is a minor event; value belongs to application keys.
8. **Open specification.** Specification, vectors and reference implementation stay public so that independent implementations interoperate.

## 3. Layers

| Layer | What it is | Crate | Document | State |
| --- | --- | --- | --- | --- |
| Identity and address | Ed25519 key, `.indie` host name from the key | `im-core` | [IM-Identity](IM-Identity.md) | done |
| Link security | open Noise XX handshake, authenticated records | `im-session` | [IM-Links](IM-Links.md#2-open-handshake) | done |
| Links | TCP, UDP with a reliable stream, radio through the datagram adapter | `im-link` | [IM-Links](IM-Links.md) | IP done, radio simulated |
| Discovery | beacons, address book and peer exchange | `im-discovery`, `im-app::book` | section 8, [IM-Routing](IM-Routing.md#9-address-book-and-peer-exchange) | done |
| Routing | signed announcements, routes, forwarding, path MTU, bounds | `im-route` | [IM-Routing](IM-Routing.md) | done |
| Services and topics | signed service records (frame 4), topic messages (frame 5) | `im-route` | [IM-Routing](IM-Routing.md) | done |
| End to end | routed sessions, stream channels, datagrams | `im-app` | [IM-Applications](IM-Applications.md) | done |
| Local bridge | `expose` and `dial`: unchanged TCP programs on the mesh | `im-app` | [IM-Applications](IM-Applications.md) | done |
| Gateway | optional internet exit, SOCKS5 on the client side | `im-app` | [Gateway](IM-Applications.md#4-gateway) | done |

That is the whole protocol. Everything else is an application on it or an optional profile.

## 4. Shutdown resistance

The design aims at censorship resistance through decentralization and redundancy, not invulnerability.

| Threat | Position |
| --- | --- |
| Takedown of a company, server, domain or account | No such component exists |
| Blocking by one network operator | Several transports and path diversity; protocol obfuscation not designed yet |
| Jamming, power loss, seizure of devices | Cannot be prevented; redundancy, several radios and delay tolerant delivery limit the damage |
| Legal pressure on node owners | Cannot be prevented by protocol; relays carry only encrypted traffic, owners answer under local law |
| Eclipse of a node by controlling all its neighbours | Diverse neighbours and out-of-band bootstrap raise the cost; a fully isolated node stays isolated |
| Spam, flooding, Sybil identities | Unavoidable with open participation; resource limits keep the effect bounded and equal for all |

Open participation admits attackers too. The design therefore bounds what an attacker can consume and makes every limit independent of identity instead of trying to keep attackers out.

## 5. Trust and admission

Trust is a preference, not a gate. In the public network an unknown identity may open sessions, announce destinations and relay within resource limits; trust raises priority and quotas and selects preferred forwarders and gateways. Two admission policies exist: **open** (the public default) and **closed** (private deployments: only identities authorized by the trust store).

**Relaying is on by default.** A mesh exists only if its members forward for each other, so every app starts with relaying on, within the node's own budgets and device policy (a phone relays on battery only within limits it sets). One switch turns it off ("Help others reach each other"); such a node still reaches everyone and can be reached. The low level `im-app::Node` starts without forwarding until an embedder enables routing; the simple mode, the desktop app, the C interface and the Android app default to on.

## 6. Consequences for the protocol

- **Link:** the open handshake accepts unknown initiators and learns their identity; the proof signs the handshake hash, so it cannot move to another handshake ([IM-Links](IM-Links.md#2-open-handshake)).
- **Stateless defense:** the first flight is answered by a cookie before any key generation or signature; a reply is never larger than its request; an adaptive proof of work under load (format open); fair shares per neighbour and address, equal for every identity.
- **Routing:** any neighbour may be a next hop and any identity may announce a destination, within quotas. Selection prefers measured good behaviour of the link; penalties attach to the link or address, not the identity, which can be replaced for free ([IM-Routing](IM-Routing.md)).
- **Discovery:** unknown identities are bounded, rate limited hints per source.
- **Gateways:** any node may announce one; a gateway sees the destinations it exits, so there is no anonymity towards it; clients keep several and fail over.
- **Trade-offs:** Sybil resistance without identity cost is limited and proof of work hurts small devices more; open acceptance raises every responder's attack surface; local reputation can be gamed by an attacker who behaves well first, so it stays local; content cannot be filtered (it is encrypted), so relay and gateway operators carry their own legal exposure; obfuscation against protocol blocking is a separate research topic.

**Time without internet.** No part of the protocol needs a clock that agrees with anybody else's: sessions, routes, retransmissions and the airtime budget run on the time since the start of the device, and what has to grow across restarts is a counter, not a date. The wall clock of a device (phones and PCs have one, boards and many routers have none and may start in 1970) is used only for what is local to that device: how long a contact request or an ignore lasts, the times shown in a chat, the expiry a person set on a trust entry. A wrong or reset clock changes those local things and nothing else. Two places had to be hardened: the announcement number of a node starts from the wall clock, so a restart with a clock set back would have been numbered below what the neighbours remember and ignored, which is why the state now keeps a mark that a restart never falls below (`Node::sequence_mark`, section `N` of the state, lifted in blocks of 8192 so it changes rarely); and kept times that lie more than a day ahead of a clock that went back are taken as made now (`request.rs`). There is no time server and no consensus on time; if a display of time is wanted without a source, the median of what neighbours report is a hint for the screen, never a basis for a right.

## 7. Anonymity

Pseudonymous today; anonymous towards relays only with a planned cell layer that needs a new frame kind and an outside review before the wire freeze. Adversaries, what holds and what is never promised: [IM-Anonymity](IM-Anonymity.md).

## 8. Bootstrap by beacons

A node that is on air or on a cable MUST be able to find neighbours with no list, no server and no setup. One beacon, on every link class:

- **Content (about 16 octets):** magic, version, capability bits (relay, gateway, services present), a 4 octet short id derived from the identity, the port or radio channel to answer on. Unsigned: a beacon is a hint and is verified by the handshake, never trusted ([IM-Radio](IM-Radio.md#4-compact-profile)). A forged beacon can only make a node attempt a handshake, which the admission limits bound.
- **Rhythm:** a randomised interval (IP: about 5 s while few neighbours are known and slowing to about 60 s when enough are, radio: minutes and per regional duty cycle), with a hard cap per link and per minute on received beacons.
- **Link classes:**
  - **Cable and Wi-Fi (IP):** a UDP datagram to the link-local multicast group (IPv6 `ff02::1` on the port after the IPv4 one, built; IPv4 `224.0.0.x`, not built) and to the IPv4 broadcast address of each interface. A beacon from IPv6 counts only from a link-local source, and the neighbour is dialled on the interface it was heard on. The capability bit "gateway" is set while the node shares its internet connection (the bridge switch). Cable and any wireless that carries IP use the same code.
  - **Wi-Fi without an access point and BLE:** the platform's own advertising (Wi-Fi Aware or Direct, BLE advertisements) carries the same payload; Android first.
  - **LoRa, ESP-NOW:** the same payload as a broadcast frame, at the airtime budget of the region ([IM-Radio](IM-Radio.md#5-airtime-and-routing)).
- **mDNS is dropped as the base mechanism.** It needs one more dependency, differs per platform and carries more than needed. The beacon replaces it; platform helpers (NSD on Android) MAY stay as an additional source.
- **Beyond one link:** a node that has an internet path announces its reachable `ip:port` in its service record as a hint field, so islands joined by the internet can find each other; this is a hint, never a list that anybody maintains. Manual `connect` and the contact link stay for the rest.

State: **built for IPv4** (`im-discovery::beacon`; format below, pinned in the tests). The node answers a heard beacon by one UDP handshake of at most one second, at most once every 8 seconds (a dial blocks the loop, so forged beacons must not be able to hold it) while it has fewer than eight neighbours; of two nodes that hear each other the one with the lower random number dials first, the other waits 20 seconds, so two nodes that start together do not block each other. With four or more neighbours it beacons once a minute. The `visible` switch of the first design is gone, because a beacon shows no identity. The daemon sets the relay bit while relaying and the services bit while it exposes a service, and dials a beacon that says relay before one that does not; the gateway bit is set once a daemon runs a gateway. Open: IPv6 link-local, BLE and radio carriers.

Wire form (12 octets): `49 42` magic, `01` version, capability bits (1 relay, 2 gateway, 4 services; unknown bits are refused), TCP port and UDP port (u16 big endian, not both zero), 4 random octets that change at every start and only let a node ignore its own beacon. Example: `4942 01 05 b972 b972 01020304`.

## 9. Scope

What is in and out, with the reason:

| Part | Verdict |
| --- | --- |
| Open handshake, routing, services, topics, routed sessions, bridge, gateway | **core**, in the wire freeze ([Wire format freeze](IM-Releases.md#4-wire-format-freeze)) |
| Announcement work (proof of work) | kept, default 0 bits; a knob, not a feature |
| Sealed messages and mailboxes, names and petnames | **applications**: optional modules in `im-app`, not in the freeze |
| Example programs | tests of the interface |
| Backup in shares ("split among friends") | not in the simple mode; recovery code and file stay |
| Qt window | no new screens; the command line and the service are the desktop core |
| Android | finish QR code and Keystore, then no more screens |

Not planned: a second routing protocol, a name registry, accounts, any server component, a token or payment layer, a browser version (no raw sockets there). Removed on 2026-12-23: the post-quantum TLS profiles and `im-pq`, multipath groups, the association lifecycle, scoped discovery and route pool, the Android test form with Nearby and multipath code, the old frame codec and path bookkeeping, mDNS, and the closed handshake profiles. Git keeps them.

Decisions: anonymity cell layer is designed and prototyped now and shipped only after an outside review; legacy is deleted; mDNS is replaced by the beacon.

## 10. Documents

One document per area: [IM-Architecture](IM-Architecture.md) (this one), [IM-Identity](IM-Identity.md), [IM-Links](IM-Links.md), [IM-Routing](IM-Routing.md), [IM-Applications](IM-Applications.md), [IM-Anonymity](IM-Anonymity.md), [IM-Radio](IM-Radio.md), [IM-Clients](IM-Clients.md), [IM-Releases](IM-Releases.md), plus [IM-Vectors](IM-Vectors.md), [todo](todo.md). A document describes what exists and what is planned and is updated in the same commit as the code it describes.
