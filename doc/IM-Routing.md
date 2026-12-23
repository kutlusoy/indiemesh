# Routing

How a packet finds its way: announcements, service records, topics, forwarding.

Contents: [Routing Design](#routing-design)


## Routing Design




### 1. Scope and decision

This document designs multi-hop forwarding for IndieMesh: how a node learns where a destination identity is reachable, how packets are forwarded without relays reading them, and how forwarding stays bounded and hard to abuse. It resolves decision 2 of IM-0032 (routing family). It does not change the wire format of any existing profile. The network is open and permissionless as required by [Principles](IM-Architecture.md#2-principles): no routing decision depends on a granted trust or an identity class.

**Decision.** One mechanism for all node classes: signed destination announcements with distance-vector selection and a loop-free feasibility rule (the Babel approach, RFC 8966), end-to-end sessions between endpoints, and link-layer authentication between neighbours. Bounded flooding is used only to carry announcements and optional path requests. Reasons:

| Alternative | Why not the base |
| --- | --- |
| Pure flooding of data (Bitchat style) | Airtime grows with node count and traffic; unusable on LoRa beyond small groups. Kept only as a possible profile for tiny BLE groups |
| Link state (OLSR style) | Every node holds the full topology; too much state and control traffic for constrained nodes |
| On-demand discovery only (AODV style) | Per-destination discovery floods; unauthenticated in the classic form; high latency on slow links |
| Source routing | Leaks the full path to every relay and needs path signatures; poor fit for dynamic radio links |

Reticulum (announces plus path requests) and Babel (feasibility, metrics, sequence numbers) are the reference designs. No wire compatibility with either is claimed.

### 2. Model

Layers, from bottom to top:

1. **Link.** An authenticated, encrypted session between two neighbours ([Records](IM-Links.md#3-records), [Records](IM-Links.md#3-records) to [Records](IM-Links.md#3-records). Everything a relay receives is decrypted by the link session and re-encrypted for the next hop. An observer on one radio link sees neither routing headers nor payloads.
2. **Routing.** Announcements and forwarding headers, defined here. Carried inside link records.
3. **End to end.** An authenticated session between the two endpoint identities (the same handshakes, carried as routed datagrams). Relays never hold these keys and see only ciphertext.

Roles:

| Role | Forwards for others | Holds table | Typical device |
| --- | --- | --- | --- |
| Router | Yes, on by default, the owner can switch it off | Yes | Host, Android, gateway hardware |
| Leaf | No | No, one or two upstream neighbours | IndieMesh Lite, sensor nodes |
| Endpoint | No | Only its own sessions | Any node with forwarding disabled |

A node MUST NOT forward for others unless its owner enabled it. A node that does not forward still announces its own destination through its neighbours and still originates and terminates traffic.

### 3. Destination identifiers

Routing identifies destinations by a 16 octet value derived from the [Identity](IM-Identity.md#1-identity) identity: the first 16 octets of SHA-256 over the ASCII string `IndieMesh/IM-0034/v1/destination:` followed by the 38 octet peer identifier. An attacker needs about 2^128 work to find a second identity with the same value, so truncation is acceptable; collisions found by an attacker among their own identities are harmless.

Destination identifiers are routing handles, not identity proof. The full identity appears only inside announcements, where the signature is checked. The trust store ([Trust](IM-Identity.md#3-trust)) SHOULD index its entries by destination identifier so that an endpoint can map a header's source to a trusted peer in constant time.

### 4. Announcements

An announcement states that a destination exists and how far away it is. It is signed by the destination's own identity key, so no relay can invent or alter a destination.

| Field | Octets | Signed | Meaning |
| --- | --- | --- | --- |
| Version and kind | 2 | yes | `2`, announcement |
| Destination peer identifier | 38 | yes | [Identity](IM-Identity.md#1-identity) identity |
| Sequence number | 4 | yes | Increases with every new announcement of this destination |
| Lifetime | 2 | yes | Seconds the information stays valid, counted from receipt on each node |
| Flags | 2 | yes | Forwarding willing, gateway offered, reserved bits zero |
| Work nonce | 8 | yes | Chosen by the origin so that the hash of the signed fields has the leading zero bits it wants (section 8.1) |
| Signature | 64 | | Ed25519 over `IndieMesh/IM-0034/v1/announce:` and the signed fields |
| Hop count | 1 | no | Incremented by each relay |
| Metric | 2 | no | Sum of link costs, saturating |
| Path MTU | 2 | no | Minimum record size along the path |

With the 4 octet routing frame header the frame is 129 octets, plus link record overhead. It fits ESP-NOW and LoRa at moderate spreading factors. It does not fit very slow LoRa settings (maximum payload near 51 octets); those links need a compact profile or fragmentation and are out of scope for this version.

The announcement signature protects reachability information only. A forged announcement can misdirect traffic but cannot make a node accept a false endpoint, because the end-to-end handshake authenticates the destination with the stronger profile. Large post-quantum signatures would not be acceptable on radio links.

**Freshness.** The sequence number MUST be monotonic across reboots. A node without persistent storage MUST derive it from a trusted real-time clock or stay silent for one maximum lifetime after boot before announcing. Receivers MUST accept an announcement only when its sequence number is newer than the stored one or, for equal sequence numbers, offers a strictly better metric under the feasibility rule below. Replays of old announcements can at worst restore a stale route until its lifetime ends; the end-to-end handshake then fails, so a replay cannot cause impersonation.

**Propagation.** A router that accepts an announcement forwards it on its other links with hop count plus one and metric plus the outgoing link cost, after a random delay. It suppresses its own forwarding if it overhears enough neighbours forwarding the same sequence number (Trickle-style suppression). Announcement intervals scale by link class, and the total airtime spent on announcements MUST stay under a configured share of each link's budget (default 5 percent on duty-cycled radios).

**Verification cost.** A router MUST check sequence number, lifetime, per-destination rate and quota before verifying the signature, so that stale or excess announcements cost no public-key operation.

### 5. Route selection

Each router keeps, per destination, up to two or three candidate next hops (bounded), each with sequence number, advertised metric, hop count, expiry and the neighbour it came from. A node also keeps its feasibility distance per destination: the best metric it ever advertised for the current sequence number.

A route update is accepted only if its sequence number is newer than the feasibility record, or equal with an advertised metric strictly below the feasibility distance. This is the loop-freedom condition of Babel. It guarantees that a chain of nodes following feasible routes cannot loop even while topology changes. A hop limit in every data header is a second safeguard.

Link cost comes from the adapter: a bounded integer reflecting expected transmissions and airtime class, refined by local quality observations (IM-0031). Cost is advisory and local. The selected next hop is the lowest total metric among feasible candidates; a second candidate serves as immediate failover and as a second path for multipath groups (IM-0029, IM-0030).

#### 5.1 Multipath

A source can only choose its own first hop. Later routers choose theirs, so a path is identified by the first next hop and diversity beyond it is whatever the network offers. This keeps the data header unchanged and needs no source routing.

Stage 1 (implemented): `Router::path_count` and `send_data_path` send a frame on the next hop of a given rank (best first, wrapping). A routed session starts on the best hop. After two consecutive retransmission timeouts without progress the session moves to the next candidate and stays there until that one stalls too; a handshake moves on every second transmission. The stream above is ordered and reliable, so no packet is lost or duplicated by the switch; the transport tolerates the reordering that a change of path causes ([Reliable stream over UDP](IM-Links.md#6-reliable-stream-over-udp)). A black hole or a silent relay on the best path is therefore bypassed within a few round trips, without waiting for the announcement lifetime to expire.

Stage 2 (not implemented): using several paths at once for throughput. It needs per path round trip and loss estimates, a scheduler that sends on a path in proportion to its capacity, and a congestion controller per path so that one session does not take more than its share on a shared hop. Without that, spreading packets over paths of different delay only increases reordering. It is not planned before there is a deployment that is limited by one path.

Limits: a second candidate exists only if its advertised metric is feasible (section 5), so equal cost alternatives are often absent; sessions between nodes with a single route have one path.

### 6. Forwarding header

Every routed data frame, inside the link record, starts with:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 1 | Kind: 0 data, 1 announcement, 2 path request, 3 route error, 4 services record ([Programs on the Mesh (an offline internet)](IM-Applications.md#programs-on-the-mesh-an-offline-internet) section 5), 5 topic message ([Programs on the Mesh (an offline internet)](IM-Applications.md#programs-on-the-mesh-an-offline-internet) section 6) |
| 1 | 1 | Hop limit |
| 2 | 1 | Flags (reserved, zero) |
| 3 | 1 | Reserved, zero |
| 4 | 16 | Destination identifier (data and error frames) |
| 20 | 16 | Source identifier (data frames) |

Data frames carry an end-to-end record ([Records](IM-Links.md#3-records) style sequence number and ciphertext) after the 36 octet header. The source identifier is needed because the destination must know the expected initiator before it can answer a handshake (the Noise prologue binds both identities); it is not authenticated by the relays. A relay sees the source and destination pair of the traffic it forwards; this metadata exposure is accepted in this design and an anonymity layer is out of scope.

Relay rules:

1. Decrement the hop limit; drop the frame at zero.
2. Look up the destination. If a feasible next hop exists, queue the frame for it. If not, drop it and send a rate limited route error to the previous hop.
3. Never modify the end-to-end record. Never retransmit on behalf of the endpoints; end-to-end reliability stays with [Records](IM-Links.md#3-records).
4. Account every frame to the previous-hop neighbour, not to the claimed source, since the source field is unauthenticated.

Endpoint rules: handshake attempts from any source are subject to per-neighbour and global admission limits ([Admission and limits](IM-Links.md#7-admission-and-limits)) and to the stateless first flight of [Principles](IM-Architecture.md#2-principles), so that an unauthenticated source cannot cause key generation or signing. Under a closed policy a frame whose source is not authorized for sessions ([Trust](IM-Identity.md#3-trust)) is dropped silently without state or reply.

### 7. Participation and local policy

The public network is open ([Principles](IM-Architecture.md#2-principles)), so routing does not depend on granted trust:

- Any node with a link session may be a next hop, announce destinations and send traffic, within the resource limits of section 8. Capabilities in the local trust store express preference (a trusted forwarder is chosen first and gets quota priority), never permission. A closed deployment MAY restrict neighbours to store-authorized identities.
- A neighbour can lie about metrics and can drop traffic (black hole); no signature scheme prevents that, because it acts on its own announcements. Mitigations: a second feasible next hop, per next hop delivery feedback from end-to-end acknowledgements ([Records](IM-Links.md#3-records)), and multipath over diverse neighbours. Penalties attach to the link or address and expire with it, because an identity can be replaced at no cost. A receiver floors the metric of an announcement at the cost of the link it arrived on, so a neighbour cannot claim to be closer than itself; within that floor a lying neighbour still wins routes it claims, and the remedy is local: block the neighbour or prefer another ([Principles](IM-Architecture.md#2-principles)). Wormholes between colluding neighbours are not detected.
- Announcements for any identity are forwarded and stored; quotas and cost (section 8) bound the effect.
- Gateways are ordinary destinations whose announcement sets the gateway flag. Anyone may offer one. A client chooses among gateways by metric and local experience, and keeps a local preference or block list that cannot exclude a gateway for anyone else. Gateway operators set their own policy; the protocol provides no anonymity.

### 8. Bounds and abuse resistance

All state is bounded and declared at construction.

| Resource | Router (host) | Router (Lite) | Leaf |
| --- | --- | --- | --- |
| Destination entries | 4096 | 256 | none |
| Next hops per destination | 3 | 2 | 2 upstream |
| Forwarding queue (frames) | 256 | 16 | 4 |
| Announcements verified per second | 200 | 5 | not applicable |

Values are initial proposals and MUST be measured per platform.

- Quotas per neighbour limit table share, announcement rate and bytes forwarded. Excess is dropped, never queued without bound.
- Per-destination announcement rate limit: at most one new sequence number per minimum interval per neighbour.
- Fair queuing across previous-hop neighbours and, within one neighbour, across (source, destination) pairs, with drop-tail on overflow.
- Sybil announcements (many cheap identities) are limited by the per-neighbour table quota and by cost: under table pressure a router requires a proof of work, stateless to verify, in announcements of identities it does not already hold. The difficulty rises with pressure and applies equally to every identity. Entries already held never pay again. The difficulty schedule is an open point (section 11).
- Eviction under pressure removes entries for transit-only destinations first (least recently used). Entries for destinations the local trust store prefers are evicted last.

#### 8.1 Proof of work for announcements

The sentence on proof of work above leaves a problem open: an announcement is made once by its origin and forwarded to every router, but the pressure differs from router to router, so the origin cannot know what difficulty a given router demands. Three consequences shape the design.

1. **Work travels with the announcement.** The origin mines a nonce for each sequence number and the nonce is signed with the other fields (version 2 of the announcement, 8 more octets, 129 with the frame header). The work is the number of leading zero bits of SHA-256 over `IndieMesh/IM-0034/v1/work:` and the signed fields. Relays cannot raise it, so the cost falls on the origin only, once per sequence number and per announcement lifetime, not per hop.
2. **Routers rank by work, they do not threshold.** A router under pressure evicts the entry with the least work first (after transit-only and least recently used among equals), and a new announcement displaces a stored one only if its work is higher. Nobody is excluded: with free capacity every announcement is accepted at zero work, and an identity that mines more is simply kept longer when the table is full. This keeps the network open ([Principles](IM-Architecture.md#2-principles)) while making a flood of identities costly: to push out a table of N entries an attacker must out-mine the entries already held.
3. **Verification stays cheap.** The check is one hash and runs before the signature, in the order of section 4 (sequence, lifetime, rate, quota, work, signature).

Difficulty guidance for origins: 0 bits is valid and sufficient on a quiet network; a node that wants to stay reachable on a crowded one mines 16 to 20 bits (milliseconds on a phone, under a second on a microcontroller). Mining cost is paid again for each new sequence number, so the announcement interval and the difficulty trade against each other; an origin SHOULD reuse one sequence number until the lifetime requires a new one.

Implemented: announcement version 2 carries the nonce in the signed fields (`Announcement::sign_with_work`, `work`); `RouterConfig::work_bits` sets what a node mines for its own announcements (default 0, at most 24); the table keeps the work of each entry and, when a slot is needed, evicts the entry with the least work (least recently used among equals) and refuses a newcomer whose work is below that entry's. Tests: `entries_with_work_outlast_a_flood_without_it`, `eviction_under_table_pressure_takes_the_least_work_first`, pinned vectors. Version 1 announcements are not accepted any more (the wire format is not frozen).

Not decided: how to treat already held entries whose work is lower than that of a newcomer during a partition merge; and the effect on very small devices. The simulator test `identities_with_work_survive_a_flood_of_free_identities` fills a small table with thirty identities that mined 16 bits and then injects four thousand free identities from the same neighbour: all thirty stay. Identities without work are the ones that give way, including honest nodes that did not mine; on a network whose tables are full they must mine too, which is the cost this design asks.

### 9. Leaf nodes

A Leaf attaches to one or two upstream routers it trusts with the relay capability. It sends every frame not addressed to itself to an upstream router and keeps no routing table. Its own announcement is forwarded by the upstream router with the router's link cost added. A Leaf never forwards for others and never needs to verify third-party announcements. This keeps IndieMesh Lite within a few kilobytes of routing state.

### 10. Validation plan

A deterministic discrete-event simulator (planned in IM-0001) is a prerequisite for routing code. It MUST support:

- Topologies: line, grid, random geometric graphs of 20 to 500 nodes, mixed link classes with different MTU, loss and cost.
- Dynamics: node churn, link loss, partitions and merges, reboots with and without persistent sequence numbers.
- Adversaries: announcement replay, forged destinations, black hole and metric-lying neighbours, announcement flooding with many identities, frame flooding through a relay.
- Assertions: no forwarding loop is ever observed; all tables stay within bounds; announcement airtime stays within its share; delivery ratio and convergence time are recorded per scenario.

Unit and property tests cover the feasibility rule (including sequence wrap), the wire encodings with test vectors and fuzz targets for every decoder. Exit criteria are those of Phase 3 and 4 in IM-0032.

### 11. Open questions

Extension rule ([Wire Format Freeze Plan](IM-Releases.md#wire-format-freeze-plan) section 6): decoders are strict. An unknown version, kind or flag and a non-zero reserved octet are rejected; senders write zero into reserved fields. New features need a new version or kind.

1. Whether the base needs on-demand path requests, or whether proactive announcements suffice for the target network size.
2. The proof of work difficulty schedule for announcements and handshakes, and its effect on small devices.
3. Compact profile for very small records (short hop-local labels instead of 16 octet identifiers, announcement fragmentation). Out of scope for protocol version 1.0 ([Wire Format Freeze Plan](IM-Releases.md#wire-format-freeze-plan) section 6); it would be a later announcement version.
4. Route privacy: an onion or label-switched layer that hides source and destination from relays. Out of scope for protocol version 1.0 ([Wire Format Freeze Plan](IM-Releases.md#wire-format-freeze-plan) section 6); see [Cell layer](IM-Anonymity.md#4-cell-layer).
5. How external transports (Meshtastic, Reticulum) attach: as authenticated links carrying only end-to-end frames, or not at all.
6. Scaling beyond a few thousand destinations (aggregation or hierarchy).

### 12. Implementation plan

1. New `no_std` crate `im-route`: announcement and header codecs, destination identifier. Done, without fuzz targets and published vectors.
2. Bounded route table with the feasibility rule, sequence arithmetic and quotas. Done, with unit tests but without property tests.
3. Deterministic simulator (`sim` feature) and the scenarios of section 10 for line, grid, random, ring, lossy, churn, forged, flooding and hop limit cases. Done, including partition and merge, black holes (avoided by local preference or when they fall silent), metric lying neighbours (floor, then local block) and flooding from several neighbours at once.
4. Forwarding with fair queuing and route errors (`Router`), driven by the simulator. Done, loopback links are not.
5. Integration: link adapters report cost and MTU, trust store supplies the relay and gateway capabilities, discovery supplies neighbours. Partly done: `im_app::Node::enable_routing` makes every authenticated link a routing neighbour (cost 100 for ordered links, 150 for datagram links, MTU from the link), carries routing frames as frame kind 9 and reports `Event::Routed`. `send_routed` is best effort and the source is not authenticated. `Node::apply_trust` turns relay capabilities of the local trust store into forwarder preference and pins trusted destinations; `Node::best_gateway` picks the nearest trusted gateway; `Node::dial_hints` dials discovery hints (identity pinned, back-off after failures) so that discovered peers become routing neighbours. Not connected: the mDNS and TCP route bridges of `im-link` (closed policy), and the preference of platform adapters beyond TCP. The gateway flag is announced (`RouterConfig::gateway`, `Node::announced_gateways`); see [Application gateway](IM-Applications.md#application-gateway).
6. End-to-end handshake over relays with retransmission (IM-0032 Phase 4). Done for one relay path in `im-app` (`connect_routed`, `accept_routed`): the open handshake of [Open handshake](IM-Links.md#2-open-handshake) runs as routed packets with retransmission, the reliable transport of [Reliable stream over UDP](IM-Links.md#6-reliable-stream-over-udp) carries the session (`RecordStream` in `im-link`), and the identity learned must hash to the dialled destination. Without the stateless Retry, because a source destination is not an address that can be validated: pending handshakes are bounded instead (16 per node, 20 s). Tested: two relays in a row, and a relay that drops, repeats, reorders, replays or alters packets (`routed/tests.rs`): the handshake is repaired or fails, data arrives exactly once and unchanged, and a relay that answers in the destination's place is refused. A responder restarts when a different first message arrives, so one altered first message does not poison the handshake. Multipath stage 1 (failover to the next candidate) is done, see section 5.1. Not done: using several paths at once, a path MTU below 1237 octets, handshake responders under flood beyond the bound, and an end-to-end authenticated `Routed` datagram.

No step may weaken an earlier guarantee. Steps 5 and 6 are not implemented. Announcements are verified once per signature and at most `verify_per_second` per node, path requests are not supported, and the design has not been reviewed independently.

### 13. References

- Babel routing protocol: https://www.rfc-editor.org/rfc/rfc8966.html
- Trickle algorithm: https://www.rfc-editor.org/rfc/rfc6206.html
- Reticulum manual: https://reticulum.network/manual/
- Noise Protocol Framework: https://noiseprotocol.org/noise.html

## Address book and peer exchange

Nodes that can reach each other connect without asking, then exchange the endpoints that are reachable from outside, so every node can reach every other node, directly or through relays. No server holds the list; every node holds a part of it. Reference implementation: `im-app::book` (book and payload), `im-desktop::net` (use). Decided with the owner on 2026-12-23.

**What is exchanged.** A transport endpoint (`tcp` or `udp`, address and port), never an identity claim. One frame (application frame kind 10, channel 0, only on reliable links) carries the sender's own listening ports, which the receiver pairs with the address it sees the sender at, and at most 16 endpoints with the age in minutes of their last success: 5 octets of header, then per endpoint a tag (TCP or UDP, IPv4 or IPv6), the address, the port and the age (9 or 21 octets). Decoding is strict.

**What a node passes on.** Only endpoints it verified itself: it completed an open handshake with them (a dial from the book, from a beacon or by hand) in the last three days. Private ranges (RFC 1918, link-local, unique-local, CGNAT) go only to neighbours that are on a private network themselves, so an exchange never leaks a home network.

**What the receiver does.** Every entry is a hint. Hints are bounded: 256 entries, 32 per source, 8 per network prefix (the first two octets), so one peer cannot fill the book. A source on the internet cannot name private or local addresses, so it cannot make a node probe its own network. A source accepts at most one payload per gap (5 seconds); the sender shares every 3 minutes and sooner when it verified a new endpoint. A hint is used only by dialing it with the open handshake, which learns the identity; a failed dial counts against the entry and three failures remove it.

**Keeping the mesh connected.** A node wants four neighbours. With fewer it dials one book entry every 10 to 20 seconds (random, because two nodes that dial each other at the same moment block each other's handshake), one second at most, preferring endpoints in a network prefix where it has no neighbour yet and endpoints that answered before. Endpoints of current neighbours are skipped. Two links between the same pair, made by simultaneous dials, are resolved without talking: both ends keep the link the smaller identifier dialed.

**Reaching everybody.** Routing announcements carry identities across relays; the book only makes the graph connected. A node behind a NAT that cannot be dialed joins by dialing out and is reached through the relays it connected to.

**Abuse bounds.** Rate limit per source, no amplification (a payload is never answered), no identity needed, no list is authoritative. A hint costs one failed dial, bounded by the node's dial rate.

**Tested.** Five nodes, each told about only the one before it, end up with extra links without further help (`the_address_book_connects_a_chain_of_nodes`); bounds, private filtering, expiry and dial order have unit tests.

Open: keeping verified endpoints across restarts, learning the own public endpoint behind NAT (neighbours could report the address they see), the payload size on radio links, and how the book meets the beacon (a heard beacon is a verified endpoint once dialed).
