# Routing

How a packet finds its way: announcements, route selection, forwarding, services, topics and how nodes find each other's endpoints.

Reference implementation: `crates/im-route` (codecs, table, router, simulator), `crates/im-app` (`Node` integration, `book`).

Contents: [1 Decision and model](#1-decision-and-model); [2 Destination identifiers](#2-destination-identifiers); [3 Announcements](#3-announcements); [4 Route selection](#4-route-selection); [5 Forwarding](#5-forwarding); [6 Policy and abuse bounds](#6-policy-and-abuse-bounds); [7 Validation and status](#7-validation-and-status); [8 Open questions](#8-open-questions); [9 Address book and peer exchange](#9-address-book-and-peer-exchange).

## 1. Decision and model

One mechanism for all node classes: signed destination announcements with distance-vector selection and a loop-free feasibility rule (the Babel approach, RFC 8966), end-to-end sessions between endpoints, and link-layer authentication between neighbours. Bounded flooding carries only announcements. No routing decision depends on a granted trust or an identity class ([IM-Architecture](IM-Architecture.md#2-principles)).

| Alternative | Why not |
| --- | --- |
| Flooding of data | Airtime grows with nodes and traffic; unusable on LoRa beyond small groups |
| Link state (OLSR) | Every node holds the full topology; too much state for constrained nodes |
| On-demand discovery (AODV) | Per-destination floods, unauthenticated in the classic form, slow on slow links |
| Source routing | Leaks the full path to every relay; poor fit for dynamic radio links |

Layers: (1) **link**, an authenticated encrypted session between neighbours ([IM-Links](IM-Links.md#3-records)); a relay decrypts a record and re-encrypts it for the next hop, so an observer of one link sees neither routing headers nor payloads; (2) **routing**, announcements and forwarding headers, carried inside link records; (3) **end to end**, an authenticated session between the two endpoint identities, carried as routed datagrams, whose keys relays never hold.

| Role | Forwards | Holds table | Typical device |
| --- | --- | --- | --- |
| Router | yes, default on, owner can switch it off | yes | host, Android, gateway |
| Leaf | no | no, one or two upstream neighbours | IndieMesh Lite, sensors |
| Endpoint | no | only its own sessions | any node with forwarding off |

A node never forwards unless its owner enabled it; one that does not forward still announces its own destination and originates and terminates traffic. A leaf sends everything not for itself to an upstream router and never verifies third-party announcements.

## 2. Destination identifiers

A destination is a 16 octet routing handle: the first 16 octets of SHA-256 over `IndieMesh/IM-0034/v1/destination:` and the 38 octet peer identifier (an attacker needs about 2^128 work for a second identity with the same value). It is not an identity proof; the full identity appears only in announcements, where the signature is checked. The trust store indexes entries by it.

## 3. Announcements

An announcement states that a destination exists and how far away it is. The destination's own key signs it, so no relay can invent or alter one.

| Field | Octets | Signed | Meaning |
| --- | --- | --- | --- |
| Version and kind | 2 | yes | `2`, announcement |
| Destination peer identifier | 38 | yes | the identity |
| Sequence number | 4 | yes | grows with every new announcement |
| Lifetime | 2 | yes | seconds valid, counted from receipt on each node |
| Flags | 2 | yes | forwarding willing, gateway offered, reserved zero |
| Work nonce | 8 | yes | mined so the hash of the signed fields has the leading zero bits the origin wants |
| Signature | 64 | | Ed25519 over `IndieMesh/IM-0034/v1/announce:` and the signed fields |
| Hop count | 1 | no | +1 per relay |
| Metric | 2 | no | sum of link costs, saturating |
| Path MTU | 2 | no | minimum record size along the path |

With the 4 octet frame header it is 129 octets plus record overhead: it fits ESP-NOW and LoRa at moderate spreading factors, not the slowest LoRa settings (compact form: later). The signature protects reachability only. A forged announcement can misdirect traffic but cannot make a node accept a false endpoint, because the end to end handshake authenticates the destination.

**Freshness.** The sequence number is monotonic across reboots (a node without storage derives it from a trusted clock or stays silent for one maximum lifetime). A receiver accepts an announcement only if its sequence is newer than the stored one or, for equal sequence, its metric is strictly better under the feasibility rule. A replay can at worst restore a stale route until its lifetime ends; the handshake then fails, so it cannot impersonate.

**Propagation.** An accepting router forwards on its other links with hop +1 and metric plus link cost after a random delay, and suppresses its own forwarding if it overhears enough neighbours forwarding the same sequence (Trickle). Intervals scale by link class; announcement airtime stays under a share of each link's budget (default 5 % on duty-cycled radios).

**Verification order.** Sequence, lifetime, per-destination rate, quota, work, then signature, so stale or excess announcements cost no public-key operation.

**Proof of work.** An announcement is made once and forwarded to every router, but table pressure differs per router, so the work travels with the announcement: the origin mines the nonce per sequence number (leading zero bits of SHA-256 over `IndieMesh/IM-0034/v1/work:` and the signed fields). Relays cannot raise it, so the cost falls once on the origin. Routers rank by work, they never threshold: with free capacity every announcement is accepted at zero work, and under pressure the entry with the least work is evicted first and a newcomer displaces a stored entry only with more work. Nobody is excluded; flooding a table of N entries means out-mining it. `RouterConfig::work_bits` sets what a node mines for itself (default 0, at most 24); 16 to 20 bits (milliseconds on a phone) keeps a node on a crowded network. An origin reuses one sequence number until the lifetime requires a new one. Tests: `entries_with_work_outlast_a_flood_without_it`, `eviction_under_table_pressure_takes_the_least_work_first`, the simulator flood test (thirty 16-bit identities survive four thousand free ones), pinned vectors. Open: partition merges with held entries of lower work, and the effect on very small devices.

## 4. Route selection

A router keeps per destination up to three candidate next hops (two on Lite) with sequence, advertised metric, hop count, expiry and source neighbour, and the feasibility distance: the best metric it ever advertised for the current sequence. An update is accepted only if its sequence is newer, or equal with a metric strictly below the feasibility distance (the Babel loop-freedom condition); the hop limit in every data header is a second safeguard. Link cost is a bounded local integer from expected transmissions, airtime class and observed quality. The lowest feasible total metric wins; the second candidate is the immediate failover.

**Path failover (done).** A source chooses only its first hop (`Router::path_count`, `send_data_path`). A routed session starts on the best hop and moves to the next after two consecutive retransmission timeouts without progress (a handshake moves every second transmission). The ordered stream above loses and duplicates nothing and tolerates the reordering, so a black hole on the best path is bypassed within a few round trips. Using several paths at once for throughput is not planned: it needs per-path estimates, a scheduler and congestion control per path.

## 5. Forwarding

Every routed frame inside a link record starts with:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 1 | Kind: 0 data, 1 announcement, 2 path request (unsupported), 3 route error, 4 services record, 5 topic message |
| 1 | 1 | Hop limit |
| 2 | 2 | Flags and reserved, zero |
| 4 | 16 | Destination identifier (data and error frames) |
| 20 | 16 | Source identifier (data frames) |

Data frames carry an end to end record after the 36 octet header. The source is needed so the destination knows the expected initiator before answering a handshake; relays do not authenticate it, and they see the source and destination pair of what they forward (accepted; an anonymity layer is [IM-Anonymity](IM-Anonymity.md)). Decoders are strict: an unknown version, kind or flag or a non-zero reserved octet is rejected.

Relay rules: decrement the hop limit and drop at zero; look up the destination, queue for a feasible next hop, else drop and send a rate limited route error to the previous hop; never modify the end to end record or retransmit for the endpoints; account every frame to the previous-hop neighbour, not the claimed source.

Endpoints apply per-neighbour and global admission limits ([IM-Links](IM-Links.md#7-admission-and-limits)) and the stateless first flight, so an unauthenticated source cannot cause key generation or signing.

## 6. Policy and abuse bounds

Any node with a link may be a next hop, announce destinations and send traffic within the limits below. Trust capabilities express preference (a trusted forwarder is chosen first and gets quota priority), never permission; a closed deployment may restrict neighbours to authorized identities.

- A neighbour can lie about metrics or drop traffic; no signature prevents that. Mitigations: a second feasible next hop, delivery feedback from end to end acknowledgements, penalties on the link or address (an identity is free to replace), and a floor: a receiver never takes a metric below the cost of the link it arrived on. A lying neighbour still wins routes it claims; the remedy is local (block it or prefer another). Wormholes between colluding neighbours are not detected.
- **Gateways** are ordinary destinations whose announcement sets the gateway flag. Anyone may offer one; a client chooses by metric and local experience; the protocol gives no anonymity.
- All state is bounded and declared at construction (initial values, to be measured per platform):

| Resource | Router (host) | Router (Lite) | Leaf |
| --- | --- | --- | --- |
| Destination entries | 4096 | 256 | none |
| Next hops per destination | 3 | 2 | 2 upstream |
| Forwarding queue (frames) | 256 | 16 | 4 |
| Announcements verified per second | 200 | 5 | n/a |

Quotas per neighbour limit table share, announcement rate and bytes; excess is dropped, never queued without bound. At most one new sequence per destination per minimum interval per neighbour. Fair queuing across previous-hop neighbours and, within one, across (source, destination) pairs, drop-tail on overflow. Eviction under pressure takes least work first, transit-only destinations before others, least recently used among equals; destinations the trust store prefers go last.

## 7. Validation and status

A deterministic discrete-event simulator (`im-route::sim`) drives the router: line, grid, random, ring, lossy, churn, partition and merge, forged and replayed announcements, black holes (avoided by local preference or when they fall silent), metric-lying neighbours (floor, then local block), flooding from several neighbours, hop limits. Assertions: no loop, tables within bounds, announcement airtime within its share. Unit tests cover the feasibility rule including sequence wrap; vectors are in [IM-Vectors](IM-Vectors.md).

Integration in `im-app`: `Node::enable_routing` makes every authenticated link a routing neighbour (cost 100 for ordered, 150 for datagram links, MTU from the link), carries routing frames as application frame kind 9 and reports `Event::Routed` (`send_routed` is best effort, the source unauthenticated). `Node::apply_trust` turns relay capabilities into forwarder preference and pins trusted destinations, `Node::best_gateway` picks the nearest trusted gateway, `Node::dial_hints` dials discovery hints (identity pinned, backoff). The gateway flag is announced (`RouterConfig::gateway`).

End to end over relays (`connect_routed`, `accept_routed`): the open handshake runs as routed packets with retransmission and the reliable transport carries the session; the identity learned must hash to the dialled destination. There is no stateless Retry (a routed source is no address to validate), so pending handshakes are bounded (16 per node, 20 s). Tested with two relays in a row and with a relay that drops, repeats, reorders, replays or alters packets: the handshake is repaired or fails, data arrives once and unchanged, and a relay that answers in the destination's place is refused. Not done: handshake responders under flood beyond the bound, a path MTU below 1237 octets for sessions, an end to end authenticated `Routed` datagram. Not independently reviewed.

**Contacts over the mesh.** The desktop node answers a session over the mesh from anybody (`accept_routed`), as the open network wants; what a session may do is decided by the contact rules and the shared secrets, as for any session. A contact that is not connected but has a route is asked for a session by itself (`Net::contact_route_step`): the side with the lower identifier asks 10 seconds after the route was seen, the other side after 30 seconds if there is still none, then every 60 seconds, at most 2 asks per turn and 64 contacts followed. The contact then shows as online and chats reach it.

**Populations.** A node that is linked to another group, for example over an internet bridge, belongs to the same network. Every node tells each direct neighbour, once a minute and at once for a new neighbour, whom it has a direct link to, with the name each suggested (`who`, service `indiemesh/who/1`, at most 8 people per datagram, 64 kept per neighbour, dropped after 5 minutes of silence). It is one hop only: a list is never passed on, only a direct neighbour is believed, and blocked people are left out. The people behind a neighbour appear in the Add screen and on the contact page of that neighbour ("People behind this contact"). Datagram body: version octet `1`, count octet (at most 8), then per person the 38 octet peer identity, a length octet (at most 32) and that many octets of UTF-8 nick, empty for none; a nick with control characters is dropped. The list is a hint and proves nothing; each person is a stranger until the owner adds them. People further away (behind a second bridge) are not listed; they are reachable like everybody else once the address is known, or once somebody of that group is a contact, because the routes of the whole mesh carry the session.

## 8. Open questions

1. On-demand path requests, or are proactive announcements enough at the target size.
2. The difficulty schedule for announcements and handshakes and its effect on small devices.
3. A compact profile for very small records (short hop-local labels, fragmentation); later announcement version, not in 1.0.
4. Route privacy: later, see [IM-Anonymity](IM-Anonymity.md#4-cell-layer).
5. How external transports (Meshtastic, Reticulum) attach: as authenticated links carrying only end to end frames, or not at all.
6. Scaling beyond a few thousand destinations (aggregation or hierarchy).

References: Babel (RFC 8966), Trickle (RFC 6206), Reticulum manual, Noise Protocol Framework.

## 9. Address book and peer exchange

Nodes that can reach each other connect without asking, then exchange the endpoints that are reachable from outside, so every node can reach every other node, directly or through relays. No server holds the list; every node holds a part of it. Reference implementation: `im-app::book` (book and payload), `im-desktop::net` (use). Decided with the owner on 2026-12-23.

**What is exchanged.** A transport endpoint (`tcp` or `udp`, address and port), never an identity claim. One frame (application frame kind 10, channel 0, only on reliable links) carries the sender's own listening ports, which the receiver pairs with the address it sees the sender at, and at most 16 endpoints with the age in minutes of their last success: 5 octets of header, then per endpoint a tag (TCP or UDP, IPv4 or IPv6), the address, the port and the age (9 or 21 octets). Decoding is strict.

**What a node passes on.** A random sample (up to 16, so what is known spreads evenly and not only the newest) of the endpoints it verified itself: it completed an open handshake with them (a dial from the book, from a beacon or by hand) in the last three days. Verified endpoints are kept in `book.txt` with the identity each one answered as and survive a restart (they count as verified but a day old, and are dialled for that identity again). Private ranges (RFC 1918, link-local, unique-local, CGNAT) go only to neighbours that are on a private network themselves, so an exchange never leaks a home network.

**What the receiver does.** Every entry is a hint. Hints are bounded: 256 entries, 32 per source, 8 per network prefix (the first two octets), so one peer cannot fill the book. A source on the internet cannot name private or local addresses, so it cannot make a node probe its own network. A source accepts at most one payload per gap (5 seconds); the sender shares every 3 minutes and sooner when it verified a new endpoint. A hint is used only by dialing it with the open handshake, which learns the identity; a failed dial counts against the entry and three failures remove it.

**Wi-Fi takes over from mobile data.** A node keeps one session per identity. When a link comes in or goes out to an address of the local network (a beacon was heard, or the peer dialed in) and the session with that identity runs over a public address (mobile data or the internet), the local link replaces it: back on the same Wi-Fi, the fast link takes over without anyone doing anything, within the usual beacon dial times (a few seconds to two minutes). A local session is never replaced by a public one.

**Keeping the mesh connected.** A node wants four neighbours. With fewer it dials one book entry every 10 to 20 seconds (random, because two nodes that dial each other at the same moment block each other's handshake), one second at most, preferring endpoints in a network prefix where it has no neighbour yet and endpoints that answered before. Endpoints of current neighbours are skipped. With four or more neighbours it keeps up to two **far links**: every ten minutes it dials an endpoint in a network prefix where it has no neighbour and replaces the oldest far link once there are more than two, so clusters merge and a partition heals without growing the neighbour count (at most eight). Two links between the same pair, made by simultaneous dials, are resolved without talking: both ends keep the link the smaller identifier dialed.

**Reaching everybody.** Routing announcements carry identities across relays; the book only makes the graph connected. A node behind a NAT that cannot be dialed joins by dialing out and is reached through the relays it connected to.

**Abuse bounds.** Rate limit per source, no amplification (a payload is never answered), no identity needed, no list is authoritative. A hint costs one failed dial, bounded by the node's dial rate.

**Tested.** Five nodes, each told about only the one before it, end up with extra links without further help (`the_address_book_connects_a_chain_of_nodes`); bounds, private filtering, expiry and dial order have unit tests.

**Endpoints on the air (long range discovery).** A node that has an address others can dial lists it as one entry of its signed service record. Radio links carry that record like any other (the routing floods it), so nodes far away over LoRa or ESP-NOW learn where to dial as soon as one of them has internet, and the mesh gets internet links between radio islands. The entry is 16 octets: the magic `IMEP`, a kind (1 TCP, 2 UDP, both IPv4), the address, the port and zeros (`im-app::lrip`); it takes one of the four entries of the record, so with it three services are published. A node with several addresses (a fixed one and a name) lists up to two of them, each as its own entry (then two services are published at most). Only a public IPv4 address is carried (IPv6 and host names do not fit one entry yet). The receiver puts the heard addresses into its address book as hints of the signer, under the usual limits (only public addresses, per source and per prefix), and dials each one for the identity that listed it (a protected contact under its secret); the entry counts as verified, and is passed on, only if that identity answers, any other answer is a failed dial of the hint. The signature proves who listed the address, not that it works; the handshake proves that the identity answers there. Off by default: an address on the air tells everybody in range where the owner is, so the owner sets it in the expert page ([IM-Clients](IM-Clients.md)): an IP address with a port, or a name of a dynamic DNS service that the node looks up every five minutes or `auto` (`Net::set_public_endpoint`, file `public`). With `auto` the node learns its address from its neighbours: the exchange frame of the address book carries an optional last field, the address the sender sees the receiver at (tag 0x10 IPv4 or 0x11 IPv6, then the octets; sent only when that address is public), and the node takes an address that at least two different neighbours on public addresses named in the last ten minutes. One neighbour cannot name an address for it; a report says what a neighbour sees, not that the port is forwarded. For that the exchange frame has a second optional last field after the address seen, the **port answer** (tag 0x12 reached, 0x13 not reached): a node that gets a payload from a neighbour on a public address tries a plain connection (2 seconds) to the listening port the payload names at the address the link comes from, at most once per neighbour in ten minutes and four at a time, and tells the result in its next payload to that neighbour. The receiver counts one answer "reached" as open and two "not reached" without any "reached" as closed, and then leaves its address out of the service record.

Open: the payload size on radio links, and the own public endpoint behind a NAT with a port forward or UPnP (today a receiver pairs the sender's listening ports with the address it sees it at, which already covers a node with a public address; a node behind a NAT that cannot be dialed joins by dialing out).
