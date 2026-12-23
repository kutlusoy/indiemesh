# Architecture and principles

How the network is built and why; the principles every other document follows.

Contents: [Open Network Principles](#open-network-principles); [Scope Review and Refocus](#scope-review-and-refocus)


## Open Network Principles




### 1. Principle

The public IndieMesh network is open and permissionless. Anyone can join, relay, offer a service and talk to anyone else without asking anybody. No person, organization or software component can exclude a node from the network as a whole.

"Trustless" here means that no trusted third party is needed for the network to function: no certificate authority, registry, account server, bootstrap server or approval step. It does not mean that nothing is authenticated. An identity is a key pair that anyone can create for free. Cryptography proves that a peer holds a key; whether to believe anything about the person behind it is a local, optional decision ([Peer Trust Model](identity.md#peer-trust-model)).

### 2. Requirements

1. **Permissionless participation.** A node needs only a generated key pair and the specification. No registration, certificate, license or approval exists, and none can be added without breaking the protocol.
2. **No global authority.** The protocol MUST NOT contain a global block list, revocation authority, kill switch, mandatory directory or mandatory internet service (no required DNS name, server address, time server or app store). Self-revocation by a key holder ([Peer Trust Model](identity.md#peer-trust-model)) is allowed because only the holder can issue it.
3. **Local freedom only.** Each node decides whom it serves, forwards for or blocks. Such a decision affects only that node and cannot spread as an obligation to others. Voluntary shared lists are an application feature, never part of the protocol.
4. **Identity-independent fairness.** Identities cost nothing, so limits MUST NOT depend on how trusted or well known an identity is. Defenses use resources that cannot be created for free: bandwidth, airtime, memory and computation, accounted per link and per neighbour.
5. **Redundancy.** No single transport, gateway, bootstrap path or operator may be required. Several independent ways to find first neighbours MUST exist (local discovery, an exchanged contact, a configured static neighbour, a provisioned list).
6. **Permissionless gateways.** Anyone may offer an internet gateway. Clients choose among gateways; an operator sets its own policy for its own gateway and cannot dictate a policy to others.
7. **Cheap identity.** Losing or replacing a key MUST remain a minor event: a new key is created in seconds and works immediately. Nothing of value may depend on a network identity that cannot be recreated; value belongs to application keys.
8. **Open specification and conformance.** The specification, test vectors and reference implementation stay public, so that independent implementations can interoperate.

### 3. What resisting a shutdown means

The design aims at censorship resistance through decentralization and redundancy. It does not promise invulnerability.

| Threat | Position of the design |
| --- | --- |
| Takedown of a company, server, domain or account | No such component exists, so there is nothing to take down |
| Blocking by one network operator | Several transports and path diversity; protocol obfuscation is not yet designed |
| Jamming, power loss, seizure of devices | Cannot be prevented. Redundant nodes, several radios and delay tolerant delivery limit the damage |
| Legal pressure on individual node owners | Cannot be prevented by protocol. Relays carry only encrypted traffic; owners remain responsible under their local law |
| Eclipse by an attacker controlling all neighbours of a node | Multipath, diverse neighbours and out-of-band bootstrap raise the cost; a fully isolated node stays isolated |
| Spam, flooding and Sybil identities | Open participation makes these unavoidable. Resource based limits (section 5) keep their effect bounded and equal for all |

Open participation has an unavoidable price: an attacker is also admitted. The design therefore bounds what an attacker can consume and makes every limit independent of identity, instead of trying to keep attackers out.

### 4. Trust becomes a preference, not a gate

In the public network the local trust store ([Peer Trust Model](identity.md#peer-trust-model)) does not decide admission. An unknown identity may open sessions, announce destinations and relay, within the resource limits below. Trust raises priority and quotas, selects preferred forwarders and gateways, and is required for sensitive local decisions such as accepting introductions.

Two admission policies exist:

| Policy | Use | Behaviour |
| --- | --- | --- |
| Open | The public network (default) | Unknown identities are admitted within resource limits; trust only raises priority |
| Closed | Private or provisioned deployments | Only identities authorized by the trust store are admitted |

**Relaying is on by default.** A mesh only exists if its members forward for each other, so every app starts with relaying on, within the node's own budgets ([Routing Design](routing.md#routing-design)) and the device policy (a phone relays on battery only within the limits it sets). The owner can turn it off with one switch at any time ("Help others reach each other"); a node with relaying off still reaches everyone and can be reached. The low level node interface (`im-app::Node`) starts without forwarding until an embedder enables routing; the simple mode (`im-app::easy`), the desktop app, the C interface and the Android app default to on.

Continuity pinning after first contact MAY be offered by platforms. It shows that the same key reappears, not who holds it, and MUST NOT be presented to users as verification.

### 5. Consequences for the protocol

#### 5.1 Open link handshake

The earlier closed profiles bound the expected identities of both endpoints in the Noise prologue. They are removed. The open profile:

- The responder accepts an unknown initiator and learns the initiator's identity during the handshake.
- Each side's identity proof MUST sign the current handshake hash together with its role and both static keys, so a proof cannot be moved to a different handshake (identity misbinding). The classical profile signs only the static key; it relies on pinned identities and cannot be reused unchanged.
- The application decides after the handshake whether the learned identity is accepted for the requested purpose.
- Host TLS profiles keep a pinned certificate where the server is known. For open services the server MAY present a self-signed certificate, with authentication by the application proof only.

The profile is specified in [Open Link Handshake Profile](links.md#open-link-handshake-profile) and needs review before implementation.

#### 5.2 Stateless defense against unauthenticated work

An open responder performs work for strangers. The first flight MUST therefore be answered cheaply:

- A stateless cookie or retry (as in WireGuard and DTLS) before any key generation or signature.
- Replies never larger than the request that triggered them, by padding the first flight to the size of the reply. This removes the amplification noted in [Host Handshake Input and Idle Link Handling](links.md#host-handshake-input-and-idle-link-handling).
- An adaptive proof of work that rises with load. Verification is stateless and cheap, the cost falls on the initiator.
- Per-neighbour and per-address fair shares from [Host Handshake Admission and Ordered Record Limits](links.md#host-handshake-admission-and-ordered-record-limits), applied identically to every identity.

#### 5.3 Routing

[Routing Design](routing.md#routing-design) follows this document: any neighbour may be a next hop and any identity may announce a destination, within quotas. Selection prefers measured good behaviour through the local link, and penalties attach to the link or address rather than the identity, because an identity can be replaced at no cost. Proof of work for announcements of unknown identities rises with table pressure.

#### 5.4 Discovery

Under the open policy, discovery admits unknown identities as bounded, rate limited hints per source. Trust only changes their order and the connection priority.

#### 5.5 Gateways

Any node may announce a gateway. A gateway sees the destinations of the traffic it exits; the protocol provides no anonymity and does not hide exit operators. Clients keep several gateways and fail over. Quotas and destination policy at a gateway apply to everyone equally.

### 6. Open points and tradeoffs

- Sybil resistance without identity cost is inherently limited. Proof of work penalizes small devices more than powerful ones; the difficulty schedule needs simulation.
- Open acceptance raises the attack surface of every responder. The stateless first flight must be implemented and tested before any public deployment.
- Local reputation from observed delivery can be gamed by an attacker who behaves well first. It MUST remain a local preference and MUST NOT be shared as authority.
- Content cannot be filtered (it is end-to-end encrypted). Relay and gateway operators bear the legal consequences of their local jurisdiction; this is a project and owner decision that the protocol cannot make for them.
- Obfuscation against protocol blocking, anonymity and censorship-resistant software distribution are separate research topics.

## Scope Review and Refocus




### 1. The one job

IndieMesh is an **alternative network**: any program can talk to any other without the internet, over cable, wireless or radio. It stays open to everybody, needs no permission and has no central authority, so nobody can stop it. A node that offers a service is reached by a **`.indie` address** that is its key. Where it can be enforced, the network gives anonymity by default.

Rules that follow from it, and that every change is measured against:

1. **Small.** The protocol carries addressed, authenticated, optionally reliable data between nodes over any link. It does not know about chat, chains, names or mail.
2. **Every host is a server and a relay.** One program, one role set: it forwards for others (default on), it may offer services, it may be a gateway when it has internet. No second kind of node.
3. **No central authority.** No directory, registry, certificate authority, bootstrap server or vote. Trust is a local choice ([Open Network Principles](#open-network-principles)).
4. **Find each other without help.** Bootstrap is by beacons on every link class (section 5).
5. **All platforms.** One wire format, one core in `no_std` Rust, thin platform layers.
6. **Anonymity is stated honestly** (section 4): what holds by default, what is added by a layer, what is never promised.

### 2. The layers that are the network

| Layer | What it is | Where | State |
| --- | --- | --- | --- |
| Identity and address | Ed25519 key, `.indie` host name from the key ([Address Format](identity.md#address-format)) | `im-core` | done |
| Link security | open Noise XX handshake, authenticated records ([Open Link Handshake Profile](links.md#open-link-handshake-profile)) | `im-session` | done |
| Links | TCP, UDP with reliable transport ([Reliable transport over datagram links](links.md#reliable-transport-over-datagram-links)), radio links through the datagram adapter | `im-link` | IP done, radio simulated only |
| Routing | signed announcements, routes, forwarding, path MTU, bounds ([Routing Design](routing.md#routing-design)) | `im-route` | done |
| Services and topics | signed service records (frame 4) and topic messages (frame 5) | `im-route` | done |
| End to end | routed sessions and stream channels, datagrams | `im-app` | done |
| Local bridge | `expose` and `dial`: unchanged TCP programs on the mesh | `im-app` | done |
| Gateway | optional exit to the internet, SOCKS5 on the client side ([Application gateway](applications.md#application-gateway)) | `im-app` | done |

That is the whole protocol. Everything below this line is an application on the protocol or an optional profile.

### 3. Review: what to keep, what to demote, what to stop

The work list grew past the one job. Verdicts, with the reason:

| Part | Verdict | Reason |
| --- | --- | --- |
| Open handshake, routing, services, topics, routed sessions, bridge, gateway | **core**, in the freeze ([Wire Format Freeze Plan](releases.md#wire-format-freeze-plan)) | the network itself |
| Announcement work (B7) | keep, default 0 bits, no further work | already built; a knob, not a feature |
| Sealed messages and mailboxes (L7), names and petnames (L6) | **applications**: stay in `im-app` as optional modules, not in the freeze, no UI work now | useful, but not the protocol |
| Example programs (L5) | keep as tests of the interface | they prove the bridge and topics work |
| Backup in shares ("split among friends") | **drop from the simple mode**; recovery code and file stay | one way back is enough for 1.0 |
| Qt window | keep, **no new screens** | the command line and the service are the desktop core |
| Android simple screens | finish (QR, Keystore), then **stop adding screens** | one platform layer, thin |
| Documents | 52 files | merged into nine, one per area (section 6) |

Not planned: a second routing protocol, a name registry, accounts, any server component, a token or payment layer, a browser version (no raw sockets there).

**Legacy is removed** (Ali, 2026-12-23: everything unnecessary goes). Gone: `im-pq` and the post-quantum TLS profiles, multipath groups and the framing of the first design, the association lifecycle, the scoped discovery and route pool, the Android test form with its Nearby and multipath code, the frame codec and path bookkeeping of `im-core`, mDNS. Their documents are deleted; Git keeps them. Still to go: the closed handshake profile ([Authenticated Ordered Sessions](links.md#authenticated-ordered-sessions)) and the pinned TCP links.

### 4. Anonymity

#### 4.1 What "anonymous by default" can and cannot mean

Anonymity is not a switch. It is a statement about an adversary. The network can only promise what holds against a stated adversary:

| Adversary | Sees today | Can it be hidden by default |
| --- | --- | --- |
| The internet and anybody outside the mesh | nothing of the mesh interior, but a gateway sees its clients | yes for the interior; a gateway client is visible to its gateway |
| A relay | routing ids of source and destination of every frame it forwards, sizes, timing | only with layered encryption (4.3) |
| A neighbour | the IP address or radio id of the link it shares | no: a neighbour is a neighbour; the link address is the price of a direct link |
| A service provider | the identity of a client that opens a session | yes if the client uses a fresh identity per purpose (already possible, [Application Interface](applications.md#application-interface) section 2) |
| A client | the identity of the provider (that is the address it dialled) | not hidden, by design: the address is the key |
| A person with a radio receiver nearby | that a transmitter is there, its timing and volume, its direction | **never**: radio cannot hide that it radiates |
| Somebody who watches the whole mesh | everything by timing correlation | **never** promised |

So "complete anonymity" is **not enforceable** and the interface MUST NOT say it. What can be enforced is the second row: **no relay learns both ends**.

#### 4.2 What holds without any new code

- No account, no registry, no name that ties to a real person; an address is a key, and anybody can make a fresh one in a moment.
- A service is found by its key, never by an IP address; the application layer never carries a network address.
- Application identities separate from the node identity ([Application Interface](applications.md#application-interface)).
- Sealed mailbox messages hide their content from the mailbox ([Programs on the Mesh (an offline internet)](applications.md#programs-on-the-mesh-an-offline-internet) section 10).

This is **pseudonymity**. It must be called that.

#### 4.3 What it takes to hide the ends from relays

A relay sees `source` and `destination` in the routing frame because it must forward by destination. To hide the pair, the sender needs layered encryption over a path of at least two relays it chooses (a "cell" that each relay peels once). That is the onion idea of [Anonymity Layer (design sketch)](anonymity.md#anonymity-layer-design-sketch), and it is the only mechanism that gives the property. The lean form, which I recommend instead of the circuit design of [Anonymity Layer (design sketch)](anonymity.md#anonymity-layer-design-sketch) section 5:

- **One mechanism, one frame kind** (kind 6, fixed size cell): the sender picks `k` relays (default 2 or 3) from its routing table, wraps the payload in `k` layers keyed to those relays' identities (the keys exist already: the X25519 form of the identity, as used for sealed messages), and sends the cell to the first relay. Each relay removes one layer and learns only the next hop. The last relay delivers to the destination as a normal routed frame or to a local service.
- **Services and clients meet through service records** (frame 4): a provider that wants to hide its position publishes, instead of its own routing id, the routing id of a **rendezvous relay** that forwards cells to it. A client sends a cell to that relay. This replaces introduction points and a distributed store; it reuses what exists. Its weakness: the relay that the provider chose knows the provider. The provider can pick several and change them.
- **Fixed cell size** equal to the smallest path MTU of the mesh profile; on the radio profile the cell is about 180 octets and a three relay path costs up to nine radio hops, so the layer is **off on radio hops by default** and on across IP; a path that would cross a radio hop is sent plainly and the user interface says so.
- **Without cover traffic** the layer resists a relay and a minority of colluding relays, not an observer of several links. That is said in the interface.
- **A small mesh has no anonymity**: with fewer than about ten relays that forward, a cell path is attributable by exclusion. The interface shows "protected" only when enough relays are known.

**Default policy that I propose:** cells are on by default for sessions across IP links when at least a set number of relays are known, and plain routing is used otherwise, with the state visible. Mailbox and topics are not layered in the first version.

**Costs, stated plainly:** one new frame kind (so before the wire freeze or never), a path choice in the router, a key per relay layer, padding, and a review of the construction by somebody else ([Anonymity Layer (design sketch)](anonymity.md#anonymity-layer-design-sketch) section 7 item 5 stands: a homemade anonymity protocol is not trusted without review). The sealed message and cell construction should be reviewed together. It is a real addition to a protocol that is meant to be small; it should be taken only if anonymity at this level is a goal worth the size.

### 5. Bootstrap by beacons

A node that is on air or on a cable MUST be able to find neighbours with no list, no server and no setup. One beacon, on every link class:

- **Content (about 16 octets):** magic, version, capability bits (relay, gateway, services present), a 4 octet short id derived from the identity, the port or radio channel to answer on. Unsigned: a beacon is a hint and is verified by the handshake, never trusted ([Radio Mesh (LoRa, ESP-NOW, BLE)](radio.md#radio-mesh-lora-esp-now-ble) section 4). A forged beacon can only make a node attempt a handshake, which the admission limits bound.
- **Rhythm:** a randomised interval (IP: about 5 s while few neighbours are known and slowing to about 60 s when enough are, radio: minutes and per regional duty cycle), with a hard cap per link and per minute on received beacons.
- **Link classes:**
  - **Cable and Wi-Fi (IP):** a UDP datagram to the link-local multicast group (IPv6 `ff02::`, IPv4 `224.0.0.x`) and to the IPv4 broadcast address of each interface. Cable and any wireless that carries IP use the same code.
  - **Wi-Fi without an access point and BLE:** the platform's own advertising (Wi-Fi Aware or Direct, BLE advertisements) carries the same payload; Android first.
  - **LoRa, ESP-NOW:** the same payload as a broadcast frame, at the airtime budget of the region ([Radio Mesh (LoRa, ESP-NOW, BLE)](radio.md#radio-mesh-lora-esp-now-ble) section 5).
- **mDNS is dropped as the base mechanism.** It needs one more dependency, differs per platform and carries more than needed. The beacon replaces it; platform helpers (NSD on Android) MAY stay as an additional source.
- **Beyond one link:** a node that has an internet path announces its reachable `ip:port` in its service record as a hint field, so islands joined by the internet can find each other; this is a hint, never a list that anybody maintains. Manual `connect` and the contact link stay for the rest.

State: **built for IPv4** (`im-discovery::beacon`; format below, pinned in the tests). The node answers a heard beacon by one UDP handshake of at most one second, at most once every 8 seconds (a dial blocks the loop, so forged beacons must not be able to hold it) while it has fewer than eight neighbours; of two nodes that hear each other the one with the lower random number dials first, the other waits 20 seconds, so two nodes that start together do not block each other. With four or more neighbours it beacons once a minute. The `visible` switch of the first design is gone, because a beacon shows no identity. Open: IPv6 link-local, BLE and radio carriers, the capability bits for gateway and services.

Wire form (12 octets): `49 42` magic, `01` version, capability bits (1 relay, 2 gateway, 4 services; unknown bits are refused), TCP port and UDP port (u16 big endian, not both zero), 4 random octets that change at every start and only let a node ignore its own beacon. Example: `4942 01 05 b972 b972 01020304`.

### 6. Documents

One document per area, no numbers: [architecture](architecture.md) (this one), [identity](identity.md), [links](links.md), [routing](routing.md), [applications](applications.md), [anonymity](anonymity.md), [radio](radio.md), [clients](clients.md), [releases](releases.md), plus [vectors](vectors.md), [todo](todo.md) and the reviews. A document describes what exists and what is planned; it is updated in the same commit as the code it describes.

### 7. Decisions

1. **Anonymity:** open. Design and prototype the cell layer now, decide to ship it after an outside review, because after the wire freeze a new frame kind is expensive (section 4.3 and [anonymity](anonymity.md)).
2. **Legacy:** decided, deleted (section 3).
3. **mDNS:** decided, replaced by the beacon (section 5).
