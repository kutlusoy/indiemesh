# Applications, programs and the gateway

How programs use the mesh: the interface, the local bridge, offered programs and the gateway to the internet.

Contents: [Application Interface](#application-interface); [Programs on the Mesh (an offline internet)](#programs-on-the-mesh-an-offline-internet); [Application gateway](#application-gateway)


## Application Interface




### 1. Scope and decision

This document defines how programs use the mesh: chat clients, file transfer, blockchain nodes, distributed storage and similar peer-to-peer software. It defines addressing for applications, the communication services they can request, the channel layer inside an end-to-end session, local access control and the language bindings. It does not define routing ([Routing Design](routing.md#routing-design)), link handshakes ([Authenticated Ordered Sessions](links.md#authenticated-ordered-sessions), [Open Link Handshake Profile](links.md#open-link-handshake-profile)).

Decision: an application never touches links, routes or keys. It talks to a local node service through a small, bounded interface and names its peers by identity. The same interface is offered in process (Rust), through a local daemon (many applications, one node) and through a C ABI for other languages and mobile platforms. Nothing in this interface may require an authority, a server or a name registry ([Open Network Principles](architecture.md#open-network-principles)).

State today: only direct links exist. `im-mobile` exposes C and JNI functions to send bytes over TCP associations to a direct neighbour. Multi-hop routing, end-to-end sessions across relays and everything below are not implemented.

### 2. Addresses

An application endpoint is addressed by two values.

| Part | Size | Meaning |
| --- | --- | --- |
| Identity | 38 octets ([Peer Identity Profile](identity.md#peer-identity-profile) peer identifier) | Who. The routing handle is the 16 octet destination identifier derived from it ([Routing Design](routing.md#routing-design) section 3) |
| Service | 16 octets | What. The first 16 octets of SHA-256 over the ASCII string `IndieMesh/IM-0037/v1/service:` followed by the service name, for example `chat/1` or `chain/1` |

Properties:

- Identities are keys that anyone can create for free. They are self-certifying: whoever holds the key owns the address, with no registration (the model of Tor onion services and I2P destinations, without their anonymity).
- A node has one default identity. An application MAY use its own identity so that a chat account or a chain node has its own address and reputation. Applications do not receive the private key; the node service signs on their behalf (section 7).
- Service names are free text agreed between applications. Collisions between unrelated applications only cause a refused open request, never a security failure, because the peer authenticates itself and an application decides what it accepts.
- There are no human readable global names. A name registry would be an authority ([Open Network Principles](architecture.md#open-network-principles)). Applications MAY keep local address books and exchange identities out of band.
- Textual forms, checksum, the host form `[service.]<address>.indie` and the link form `indiemesh:<address>` are defined in [Address Format](identity.md#address-format).

### 3. Services

The node offers four communication services. An application chooses per channel; a node MAY omit services it cannot support (section 8).

| Service | Semantics | Basis |
| --- | --- | --- |
| Datagram | Unreliable, unordered, one message per call, limited to the path MTU of the session | [Authenticated Datagram Sessions](links.md#authenticated-datagram-sessions) |
| Message | Reliable, bounded messages with acknowledgement and duplicate suppression | [Bounded Authenticated Fragmentation](links.md#bounded-authenticated-fragmentation), [Bounded Reliable Message Delivery](links.md#bounded-reliable-message-delivery) |
| Stream | Reliable, ordered byte stream with credit based flow control | Built on Message, section 5 |
| Topic | Publish and subscribe with bounded gossip for many receivers | Section 6, separate specification |

Deferred delivery for receivers that are offline is a further service that depends on store-and-forward nodes. It is out of scope for the first version and listed in section 11.

All sizes, queue lengths, channel counts and timeouts are bounded and visible in the interface. Nothing blocks without a timeout. A full queue returns an error; the interface never grows memory silently.

### 4. End-to-end sessions

One end-to-end session exists per pair of identities, independent of the number of channels and paths. It is established with the open profile ([Open Link Handshake Profile](links.md#open-link-handshake-profile)) carried in routed frames ([Routing Design](routing.md#routing-design) section 6). [Open Link Handshake Profile](links.md#open-link-handshake-profile) removes the need for the responder to know the initiator in advance, which the closed profiles required; the source identifier in the forwarding header is then only a reply routing handle.

- The session is end-to-end authenticated and encrypted. Relays carry ciphertext only.
- The node learns the remote identity during the handshake. The application, not the protocol, decides whether to accept a given identity for its service (section 5, accept policy).
- Multiple paths and links under one session follow the routing design. The application does not see them.
- Sessions are created on demand by the first channel to a peer and closed after an idle timeout. Applications MAY request a keep-alive.

### 5. Channels inside a session

Applications talk to a service of a remote identity through channels multiplexed inside the session. A channel frame is the plaintext of an end-to-end record (the wire layout is provisional until the first interoperability test).

| Field | Size | Meaning |
| --- | --- | --- |
| Type | 1 | OPEN, ACCEPT, REJECT, DATA, CREDIT, FIN, RESET, DATAGRAM |
| Channel | 4 | Chosen by the opener; odd values for the endpoint with the smaller peer identifier (byte-wise comparison of the 38 octet identifiers), even for the other, so that both sides can open channels without collisions. Zero is reserved for datagrams |
| Body | variable | OPEN: service identifier (16) and mode; REJECT: reason; CREDIT: additional bytes the sender may transmit; DATA, DATAGRAM: payload |

Rules:

1. A receiver MUST bound the number of open channels per session and per service. Beyond the bound, OPEN is answered with REJECT.
2. A stream sender MUST NOT exceed the credit granted by the receiver. Credit is the only flow control, so a slow application stalls only its own channel.
3. DATA and FIN are ordered within a channel. Loss recovery for messages and streams follows [Bounded Reliable Message Delivery](links.md#bounded-reliable-message-delivery) below the channel layer.
4. DATAGRAM frames carry the service identifier and need no channel. They may be dropped or reordered and are never retransmitted.
5. RESET aborts a channel without affecting others. A malformed frame, an OPEN with a wrong channel number, or credit beyond the granted window closes the session. Data beyond the granted window resets only that channel. FIN ends one direction; the reading side sees the end after all data was read, and a channel is removed when both directions finished and the end was read.
6. Accept policy: the node delivers an OPEN to the application together with the authenticated remote identity. The application accepts or rejects it. Nothing is delivered before this decision.

Decoding is strict ([Wire Format Freeze Plan](releases.md#wire-format-freeze-plan) section 6): an unknown frame kind, mode or reason code ends the channel or session with a reset, and senders never use codes this section does not define. New frame kinds need a new suite version ([Wire Format Freeze Plan](releases.md#wire-format-freeze-plan) section 3).

### 6. Topics and gossip

Chains, shared logs and group chats need one-to-many delivery without a server. Topics are identified by 16 octet identifiers derived from a name in the same way as services, with the label `IndieMesh/IM-0037/v1/topic:`.

Outline, to be specified in a separate document before implementation:

- A node subscribes locally and tells its neighbours the topics it wants, bounded per neighbour. Subscriptions are not global state and are not stored in routing tables.
- Messages are forwarded to a bounded fanout of subscribed neighbours with duplicate suppression by message identifier, following the proven structure of eager push to a few peers and lazy gossip to the others.
- The publisher signs messages with its identity so that authenticity survives relaying. Validity of the content (for example a block or a transaction) is decided by the application through a validation callback before the node forwards a message further, which also stops spam from spreading.
- Per-neighbour rate limits and quotas apply equally to every identity ([Open Network Principles](architecture.md#open-network-principles)). Misbehaving links are penalized locally.
- Peers that offer a service can be found through optional service announcements: a signed record that lists hashed service identifiers, forwarded under the announcement quotas of [Routing Design](routing.md#routing-design). Only hashes are announced, so unknown names cannot be listed, but a name can be tested by hashing it. Applications that need stronger privacy exchange identities out of band.

### 7. Local interface and access control

Several programs share one node, so the node runs as a local service and applications connect to it.

| Access path | Use |
| --- | --- |
| Rust crate | In-process node for embedded software, tests and simple tools |
| Local daemon | Unix domain socket or named pipe, or loopback with a per-application token, for desktop and server programs |
| C ABI version 1 | Opaque handles, explicit buffer lengths, versioned structures, no callbacks that cross threads implicitly; basis for Swift, Kotlin or JNI, Python and others. Extends the existing `im-mobile` functions |
| SOCKS5 proxy | Optional, so that existing programs reach internet services through a chosen gateway without changes |
| Virtual interface | Optional, later, an IP tunnel |

Access rules:

- The node service owns all private keys. An application asks for signatures and decryption through the service and never sees key material.
- Each application has its own application identifier, quotas (channels, bytes per second, queue sizes) and, if it wants one, its own identity. The platform decides at install or first use which applications may use the node; mobile and desktop platforms show this as an explicit permission.
- Using a gateway to reach the internet, or relaying traffic for others, are separate permissions that default to off. An application cannot enable forwarding for the node.
- Local policy such as blocking an identity applies to the node and affects only that node ([Open Network Principles](architecture.md#open-network-principles)). Applications MAY add their own filtering.
- The service never exposes link level details or other applications' traffic.

### 8. Interface operations

The interface is described independently of any language. All calls are bounded in time; events are delivered by polling or a single wake-up handle, so that microcontrollers and mobile platforms with restricted threading can use it.

| Operation | Description |
| --- | --- |
| `node_open(config)` / `node_close` | Attach to or start the node service; reports interface version and capabilities |
| `identity_default`, `identity_create(app)` | Obtain the address of the default or an application identity |
| `listen(service, mode)` | Register to receive channels or datagrams for a service |
| `connect(identity, service, mode)` | Open a channel; completes with ACCEPT, REJECT or timeout |
| `send(channel, data)` / `receive(channel)` | Transfer bounded messages or stream bytes; returns a would-block status when credit or queue is exhausted |
| `datagram_send(identity, service, data)` | One unreliable message |
| `close(channel)` / `reset(channel)` | Orderly close or abort |
| `subscribe(topic)`, `publish(topic, data)`, `validate(message, verdict)` | Topic service |
| `poll(events, timeout)` | Incoming channels, data, credits, closures, topic messages, path and gateway changes |
| `status()` | Reachability of an identity, number of paths, gateway availability, quotas in use |

Capability discovery: `node_open` reports which services, maximum message size, channel counts and gateway use are available. Constrained devices may offer only datagram and message services; applications MUST check and adapt.

Errors are small integer codes with stable meaning (bounded queue, rejected, unreachable, permission denied, timeout, closed). No error text carries peer addresses or key material.

### 9. Examples

- **Chat:** implemented as `crates/im-app/examples/chat.rs` for two peers over a direct link (`chat listen <addr:port>`, `chat connect <addr:port> --peer <address>.indie`; the identity is kept as a recovery code, [Identity Backup and Recovery](identity.md#identity-backup-and-recovery)). The application listens on `chat/1` and keeps one message channel per contact. Contacts are exchanged as `indiemesh:` links ([Address Format](identity.md#address-format)). Offline recipients need deferred delivery; until then messages wait in the sender's queue and retry when a path appears.
- **File transfer:** one stream channel per transfer; the receiver grants credit as it writes to disk.
- **Blockchain or shared log node:** the node listens on `chain/1` for direct peer connections, subscribes to topics for blocks and transactions, validates before forwarding, and finds peers through service announcements or configured contacts. The chain protocol itself is the application's concern.
- **Existing internet program:** started with a SOCKS5 proxy pointing at the local node, which selects a gateway ([Routing Design](routing.md#routing-design) section 7). The gateway operator sees the exit destinations; the mesh provides no anonymity.

### 10. Security considerations

- The application interface is a trust boundary. Every call is validated, every size is bounded, and a misbehaving application can exhaust only its own quota.
- Metadata is visible to relays ([Routing Design](routing.md#routing-design) section 6): source and destination identifiers and traffic volume. Applications that need to hide who talks to whom need an anonymity layer, which is not part of this design.
- Hashed service and topic identifiers hide names only from casual inspection; they can be guessed.
- Any identity may connect to a listening service in the open network. Accept policy, per-identity and aggregate quotas and application level authentication are the application's defense, in addition to the node's resource limits. Applications MUST NOT treat a valid identity proof as authorization.
- An application that forwards content (topics, relays of its own) is responsible for what it validates and forwards, under the local law of its operator.

### 11. Open questions

1. Wire layout of the channel frame and the CREDIT semantics need a test against real loss and reordering over several paths.
2. The Topic service needs its own specification, including fanout, mesh maintenance, signature format, replay protection and validation timing.
3. Deferred delivery: answered in [Programs on the Mesh (an offline internet)](#programs-on-the-mesh-an-offline-internet) section 10 (voluntary mailboxes with quotas and sealed messages); the sealing needs a cryptographic review.
4. Service announcements: size limits, expiry and whether they should be optional per application.
5. Whether application identities are derived from the node identity or independent keys with a signed binding, for key backup and migration.
6. A stable naming layer for human use is deliberately left to applications; a registry-free pattern (local petnames, signed contact cards) may be specified later.
7. Interface version policy and the deprecation window.

### 12. Implementation plan

1. Rust crate `im-app` with the interface of section 8, an in-process node and a loopback implementation over the existing direct links (open profile). This allows applications and the test suite to start before routing exists. Started: `crates/im-app` provides `Node` with listeners, channels in message and stream mode with credit flow control, datagrams, bounded events and the frame codec, over open-profile TCP links. Open-profile UDP links (`connect_udp`, `accept_udp`) run the reliable transport of [Reliable transport over datagram links](links.md#reliable-transport-over-datagram-links), so all channel modes work over UDP. `connect_udp_datagrams` and `accept_udp_datagrams` give a link without ordering or retransmission, which carries datagrams only: `open` returns `Unreliable` and an incoming channel request is rejected. A single datagram that fails authentication or exceeds the link MTU is dropped without ending a datagram link. `Node::serve_udp` serves many UDP initiators on one socket (`UdpListener` in reliable mode): each accepted initiator becomes a peer and is announced with `Event::Connected`, the policy decides before the node signs, the number of sessions is bounded and a session that ends is reported with `Event::PeerClosed`. The C ABI version 1 is the crate `im-capi` with the header `crates/im-capi/include/indiemesh.h`: opaque node handle, node creation from a seed, links (TCP and UDP, client and server), listeners, channels in both modes with integer handles that are never reused, datagrams, bounded event polling, error codes, no callbacks, no panics across the boundary, every buffer with a length. A C program in CI runs an echo between two nodes over reliable UDP. Routing (`im_node_enable_routing`, routed sessions and datagrams), the gateway (`im_node_gateway_start`) and the SOCKS5 proxy (`im_node_socks_start`) are driven by `im_node_poll`; events that do not fit the caller's buffer stay queued. Local trust (`im_trust_verify`, `im_trust_block`, `im_trust_forget`, `im_trust_caps`) and identity backup (`im_backup_*`: recovery code, password file, shares; no node needed) are in the ABI. Not yet: system keystore access and the Kotlin and Swift wrappers. Not yet: independent loss recovery per channel (all channels of a link share one ordered stream), daemon, topics.
2. Channel layer (section 5) with tests for credit exhaustion, reordering, reset, limits and malformed frames; fuzz target for the frame parser.
3. Local daemon with per-application quotas and the permission model.
4. C ABI version 1 and bindings for Android and one desktop language; migrate `im-mobile` functions onto it.
5. Example applications: command line chat, file transfer, a small gossip demo over topics.
6. Switch the loopback implementation to routed end-to-end sessions when [Routing Design](routing.md#routing-design) is implemented; the interface does not change.
7. Topic specification and implementation; service announcements.
8. SOCKS5 proxy with gateway selection.

### 13. References

- [Peer Identity Profile](identity.md#peer-identity-profile), [Authenticated Ordered Sessions](links.md#authenticated-ordered-sessions), [Authenticated Datagram Sessions](links.md#authenticated-datagram-sessions) to [Bounded Reliable Message Delivery](links.md#bounded-reliable-message-delivery), [Routing Design](routing.md#routing-design), [Open Network Principles](architecture.md#open-network-principles), [Open Link Handshake Profile](links.md#open-link-handshake-profile) in this repository.
- Tor onion services and I2P destinations for self-authenticating addresses; libp2p gossipsub for topic dissemination; QUIC and HTTP/2 for credit based multiplexing.


## Programs on the Mesh (an offline internet)



IndieMesh is meant as an **offline internet**: a parallel network that carries any program, not one application. Chat, file sharing, web pages and sites, databases, mail, voice notes, shared logs, blockchain nodes and anything that talks TCP or messages should work on it, with the internet as an optional extra when some participant has it. The blockchain below is only the example that makes the requirements concrete; nothing in the design is specific to it.

The picture this document follows: a person installs IndieMesh and the device joins the mesh and becomes a router and relay by itself. If it also has internet it serves its directly connected peers as a gateway. If every participant is offline, the mesh is simply a closed network and keeps working.

### 1. The scenario (one example of many)

Ten participants, each running a blockchain node next to IndieMesh. One participant (G) has internet and is linked to only one other participant (H); H is linked to all the others.

1. Every device runs IndieMesh with relaying on ([Open Network Principles](architecture.md#open-network-principles)). H forwards for everyone, G announces the gateway capability ([Application gateway](#application-gateway)).
2. G's chain node talks to the internet as it always does and learns the newest block (the tip).
3. The other eight chain nodes find chain peers on the mesh, among them G, and get the tip and the blocks from the mesh, across H. They need no internet. G is just another chain peer that happens to be well informed.
4. If G goes offline the nine others keep exchanging what they have: a closed chain network. When some node regains internet, its new blocks flow back through the mesh the same way.

**The main case is the mesh only case.** A participant with a higher tip passes it on, and every other participant syncs from whoever has it, over the mesh, with no internet anywhere. That includes participants who are connected to the rest only by radio. The internet connected participant G is one example of a well informed peer, not a requirement: any participant who has the best chain is a source.

Two ways exist for a chain node to use the mesh, and both are wanted:

| Way | How the chain node is wired | Needs |
| --- | --- | --- |
| **Mesh peers** (preferred) | The chain node talks to other chain nodes by their `.indie` addresses; blocks and transactions travel mesh internally, one copy per hop, no internet needed | service discovery, a local bridge or the app interface, topics |
| **Through a gateway** | The chain node connects to ordinary internet peers through the local SOCKS5 proxy; the gateway (G) makes the connection | exists ([Application gateway](#application-gateway), `CONNECT` only) |

### 2. What exists and what is missing

| Part | State |
| --- | --- |
| Joining, routing, relaying by default, gateway capability and choice | done ([Routing Design](routing.md#routing-design), [Application gateway](#application-gateway), [Open Network Principles](architecture.md#open-network-principles)) |
| Sessions between any two identities across relays, channels and datagrams | done, also across a simulated radio hop ([Radio Mesh (LoRa, ESP-NOW, BLE)](radio.md#radio-mesh-lora-esp-now-ble) K1b) |
| Local node service, C interface for programs | done ([Application Interface](#application-interface), `im-capi`) |
| SOCKS5 through a gateway, `CONNECT` only | done |
| **Finding chain peers** (service announcements) | missing |
| **Local TCP bridge**: a local port becomes a mesh service and a mesh service appears as a local port, so an existing chain node needs no change | missing |
| **Topics** (subscribe, publish, bounded gossip with duplicate suppression, validation by the program) | built as signed flooding with bounded fanout (section 6); lazy gossip open |
| A test with ten nodes, one hub and one gateway that checks the tip reaches everyone | missing |

### 3. What the mesh must offer for this, and what radio changes

1. **Telling everyone the tip cheaply.** A tip is a few dozen octets (height and block hash). It goes out as a small signed message on a topic (L3) that every chain node subscribes to, one copy per link, so it also fits a LoRa frame. Nodes that see a higher tip than their own ask the announcing node, or any peer that announced it, for the missing blocks.
2. **Fetching the blocks reliably.** Blocks travel over a session channel (reliable, ordered, flow controlled) between the two chain nodes across any number of hops, also relays that run no chain software. Over a radio hop this works since K1b (the session record follows the path MTU).
3. **Honest numbers.** Radio is slow: LoRa carries roughly 0.3 to 12 kbit/s, ESP-NOW and BLE far more. A megabyte block takes minutes on a fast LoRa setting and hours on a slow one. So the mesh prefers fast links for bulk (routing cost already follows the link class, [Radio Mesh (LoRa, ESP-NOW, BLE)](radio.md#radio-mesh-lora-esp-now-ble)), and a radio only mesh is suited to tips, headers and transactions, and to blocks that are small. The chain application should fetch headers first and spread the blocks over several sources (the mesh gives it a list of providers, L1) so no single slow link is the bottleneck.
4. **Fairness on shared airtime.** A bulk transfer must not starve tip announcements and other nodes: priority for small control messages and a per link budget ([Radio Mesh (LoRa, ESP-NOW, BLE)](radio.md#radio-mesh-lora-esp-now-ble) section 5).
5. **A source is found, not configured.** The nodes that offer `chain/1` are found by service announcements (L1) and need no list of addresses.

### 4. Steps (todo section L)

- **K1b** (done): sessions across a radio hop.
- **L1 Service announcements** (done, section 5). A signed record that lists hashed service identifiers ([Application Interface](#application-interface) section 6), forwarded under the announcement quotas of [Routing Design](routing.md#routing-design); a node can list the identities that offer `chain/1`. Bounded table, expiry.
- **L2 Local bridge** (done, section 7). `indiemesh expose <service> <host:port>` forwards channels of a mesh service to a local TCP port; `indiemesh dial <address>.indie <service> <listen port>` makes a remote service appear on a local port. Programs that speak TCP (a chain node, a database, a web server) use the mesh unchanged. One identity can offer several services; access policy per service (anyone, or only listed identities).
- **L3 Topics** (done, section 6). Bounded eager push to a few neighbours (lazy gossip to the rest is open), duplicate suppression by message id, signed messages, validation callback before forwarding.
- **L4 Scenario test** (done: ten real nodes, hub, one gateway node, three nodes behind a lossy 200 octet radio medium; a tip reaches all nine others with and without the gateway; a provider behind the radio is found by name and a block is fetched over a routed session while tips keep flowing; not measured: airtime fairness between bulk and tips, because the simulated medium has no airtime model per frame class). Ten simulated nodes with hub and gateway: the tip reaches all nine within a bound; with the gateway off the others still exchange blocks; no node sees more than its fair share of traffic. A second run puts a radio hop (simulated medium of [Radio Mesh (LoRa, ESP-NOW, BLE)](radio.md#radio-mesh-lora-esp-now-ble)) between the hub and some of the nodes: the tip reaches them and a small block transfer completes, and a bulk transfer does not delay the tip announcements.
- **L5 Example applications** (done: `minichain` announces a 40 octet tip on a topic and fetches blocks over a routed session and a stream channel, validating every block; `webpage` serves a page through `Expose` and `Dial`; run with `cargo run -p im-app --example minichain` or `webpage`). A small chain like program and a small web page served over the bridge (`examples/`), to show the pattern for real programs.
- **L6 Names** (done, section 9). Petnames in the simple mode and signed name suggestions for services (section 9).
- **L7 Deferred delivery** (done, section 10) for receivers that are offline (store and forward with bounded storage and expiry).

### 5. Service records (L1, frame kind 4)

Frame: header (kind 4, hop limit, two zero octets), version 2, kind 4, identity (38), sequence (4), lifetime in seconds (2), count (1, at most 4), `count` service ids of 16 octets (`SHA-256("IndieMesh/IM-0037/v1/service:" || name)[..16]`), Ed25519 signature (64) over `"IndieMesh/IM-0051/v1/services:"` and the fields from version to the last service id, and the hops travelled (1, not signed). With two services the frame has 160 octets, so it fits links of 172 octets and refuses to travel over smaller ones; the routing announcement is separate and always fits. A vector is in doc/vectors.md.

Rules of a receiver, in order and before any signature work: the identity must not be the own one, the hop limit and lifetime must be valid, a route to the identity must exist (the directory cannot grow with identities that are not on the mesh), the sequence must be newer than the stored one and arrive no sooner than the minimum announcement interval after the stored one, and a new identity needs a free slot (512 records on a host, 32 on a lite node, none kept and none forwarded when zero). Then the signature is verified against the verification budget, the record is stored until its lifetime ends and, when forwarding is on, passed on to the other neighbours with a lower hop limit and one more hop.

The owner publishes the record every three announcement intervals and at once after a change; an empty list withdraws it (the next record replaces the old one). A hashed id lets a node test for a name it knows but does not list what an identity offers to someone who does not know the name. `Node::offer_services`, `Node::providers` and the C functions `im_node_offer_services` and `im_node_providers` expose it; providers are returned nearest first (route metric) with hops, and each can be dialled by its identity with a routed session.

### 6. Topics (L3, frame kind 5)

Frame: header (kind 5, hop limit, two zero octets), version 2, kind 5, publisher identity (38), topic id (16, `SHA-256("IndieMesh/IM-0051/v1/topic-id:" || name)[..16]`), sequence (4), payload length (1, at most 40), payload, Ed25519 signature (64) over `"IndieMesh/IM-0051/v1/topic:"` and everything from the version to the payload. The hop limit is the only unsigned field. A 40 octet payload (height and block hash) gives a 170 octet frame that still fits the 172 octet radio link; bulk data does not travel here but over channels.

Receiver, in order: drop own messages and hop limit zero; drop a message whose id (the first 16 octets of its signature) was seen; spend verification credit and verify the signature (a forged copy is dropped and never enters the cache); remember the id in a bounded cache (4096 host, 256 lite, oldest forgotten first); if the topic is subscribed, run the application's check and deliver; then, when forwarding is on and hops remain, pass it on to at most `topic_fanout` other neighbours (32 host, 8 lite; a random subset when there are more), through the per neighbour queues of the router, so one chatty neighbour cannot starve the others. Relays pass messages of topics they did not subscribe to, so a radio only chain in the middle needs no application software.

Limits stated plainly: a message is flooded with duplicate suppression, not routed along a tree, and there is no lazy gossip yet (a node that missed a message hears the next one; applications that need completeness fetch the gap over a channel, as in section 3). Old messages can be replayed after the cache forgot them; the sequence number lets the application discard what it has seen. The check callback is the application's validation (for a chain: header and proof of work) and runs only for subscribed topics. `Node::subscribe`, `Node::set_topic_check`, `Node::publish`, `Event::Topic`; in C `im_node_subscribe`, `im_node_publish` and `IM_EVENT_TOPIC`.

### 7. Local bridge (L2)

`im_app::bridge` has two ends. `Expose` listens on a mesh service name and, for every stream channel a remote opens, connects to a local TCP address and relays bytes both ways with the flow control of the channel (64 KiB buffers, half close is passed on, idle connections end after ten minutes, at most 64 connections, an admit callback per remote identity). `Dial` binds a loopback port and opens a stream channel to the service of one remote identity for every connection. The remote is authenticated by the session, so a program behind `dial` talks to the identity it named and to nobody else; the bridge adds no encryption of its own because the session already protects the channel.

In the daemon ([Local Control Channel](clients.md#local-control-channel) commands `expose` and `dial`, also `indiemesh expose NAME HOST:PORT` and `indiemesh dial ADDRESS NAME PORT`): `expose` accepts only a loopback target, so a node never becomes a proxy into its local network, keeps at most four services, lists them with `Node::offer_services` (section 5) and accepts routed sessions from anyone. `dial` takes a local port that is not zero, connects to the identity over the mesh (a routed session when it is not a direct peer, retried every five seconds) and relays whatever connects to the port. A chain node can therefore run unchanged on both sides: one node exposes its peer port, the others dial it; or every node exposes and dials its neighbours' services found with `providers`.

### 8. Beyond one application

The same pieces serve every program; what changes is only the service name and the program on top:

| Use | Built from |
| --- | --- |
| A website or web app hosted by a participant, opened by a browser on another | L2 bridge (`expose` the web server, `dial` it on a local port), plus names (section 9) |
| File sharing, backups, shared folders | sessions and channels (exists), L1 to find providers |
| Chat, group chat, shared logs | channels and L3 topics |
| Mail and messages for people who are offline | deferred delivery (store and forward, [Application Interface](#application-interface) section 11, not built) |
| Any existing TCP program | L2 bridge, no change to the program |
| The internet, when a gateway exists | SOCKS5 through a gateway (exists) |

### 9. Names

Addresses are self-authenticating (`<address>.indie`, [Address Format](identity.md#address-format)) and unreadable. People need readable names. There is no registry, no central authority ([Open Network Principles](architecture.md#open-network-principles)). The design is local first: each person keeps a **petname list** (a label they chose, as in the contacts of the simple mode), and sites or services may publish a human chosen name signed by their identity, which others accept as a suggestion, never as truth. 

**Built (`im_app::names`).** A **claim** is a signed statement of an identity: version, name (1 to 32 octets of UTF-8, no control characters, no blanks at the ends), identity (38), Ed25519 signature (64) over `"IndieMesh/IM-0051/v1/name:"`, the identity and the name. Decoding is strict (exact length, valid name, valid signature). A node that wants to be named runs a `NameServer`, which answers a stream channel on the service `indiemesh/name/1` with its claim and refuses everybody when it has none. `NameQuery` asks one connected peer and accepts only a claim that names the peer that was asked, so nobody can name somebody else. `Suggestions` keeps at most N claims, one per identity (a new claim of the same identity replaces the old), and `find(name)` returns every identity that suggested the name: more than one means the name is ambiguous and a screen must show the addresses. Suggestions are not contacts and grant nothing. In the daemon, `dial` accepts the petname of a contact instead of the address; claims are not shown in the simple mode yet.

A shared name system on top (for example names resolved by the participants who vouch for them) is a later, separate design and must not become a point of control.

### 10. Deferred delivery (L7)

[Application Interface](#application-interface) section 11 asked who stores messages for an offline receiver, for how long and under which quotas, without creating a trusted or privileged class. The answer here: **nobody has to, anybody may**.

**Sealing.** `im_session::sealed::seal(sender, recipient, payload)` is one message of the Noise pattern `Noise_X_25519_ChaChaPoly_SHA256` with the prologue `IndieMesh/IM-0051/v1/sealed`. The static keys are the X25519 forms of the Ed25519 identities (`PeerId::x25519_public`, `IdentityKey::x25519_secret`: the Montgomery form of the public key and the clamped SHA-512 scalar of the seed). The plaintext is the sender's 38 octet identity followed by the payload; `open` returns the sender only if the identity inside is the one whose static key authenticated the message. Overhead is 134 octets (`sealed::EXTRA`). Properties and limits: only the recipient can read it, the sender is authenticated, and two seals of the same text differ. There is no forward secrecy against a later loss of the recipient's key (the sender cannot wait for a handshake), no deniability, and a leaked sender key lets an attacker send to that sender's recipients as the sender. Using one key for signing and Diffie-Hellman is the choice the paper cited in the dependency's documentation warns about; it is made here so that the identity stays the only key a person has to keep ([Identity Backup and Recovery](identity.md#identity-backup-and-recovery)). The construction needs a cryptographic review before the wire freeze ([Wire Format Freeze Plan](releases.md#wire-format-freeze-plan)).

**Mailbox.** `im_app::mail::MailServer` is an ordinary node feature that an operator turns on. Protocol on a stream channel to `indiemesh/mail/1`: `PUT` (recipient routing id, lifetime, length, sealed message; one status octet back), `GET` (the mailbox lists the messages of the authenticated asker, never of anybody else) and `ACK` (count; only then are they deleted, so a lost connection means the messages arrive again and receivers must tolerate duplicates). Quotas of the defaults: 8 MiB in total, 64 messages per recipient, 64 per sender, 1100 octets per message, seven days at most, 32 sessions; the same sealed message stored twice counts once; every refusal names its reason (full, recipient full, sender full, too large, bad lifetime). A mailbox offers itself like any service (`Node::offer_services`, section 5), so senders find mailboxes with `providers` and may store the same message in several.

**What a mailbox learns:** the routing id of the recipient, the identity of the sender (the channel is authenticated), the size and the time. It does not learn the content. A mailbox can drop or delay messages; senders who care use several. Nothing makes a mailbox special: delivery to an online peer never needs one.

**Not built:** a daemon command and a screen, choosing mailboxes automatically, sender side retries, and padding to hide the size.

### 11. What stays true

- Applications do not need permission and do not see keys ([Application Interface](#application-interface)). A program that is not wanted is refused by the other side's accept policy, not by the network.
- The gateway cannot read mesh traffic between participants; end to end sessions stay encrypted across relays. A gateway sees only what a program sends through it to the internet ([Application gateway](#application-gateway)).
- Nothing here needs a central directory: announcements are signed by the offering identity and travel like routes.


## Application gateway


Status: first implementation in `im-app` (`gateway`, `socks`), tested over a direct link and across a relay. No IP tunnel.

### 1. Purpose

The mesh is a network of its own ([Open Network Principles](architecture.md#open-network-principles)). Some nodes have an internet uplink and can offer it. This document specifies the first kind of gateway: an application gateway that relays TCP connections to internet hosts for clients on the mesh. It covers browsing and most programs without carrying raw IP.

Anyone may run a gateway and anyone may choose one ([Open Network Principles](architecture.md#open-network-principles) principle 6). Nothing here makes a gateway necessary: the mesh and everything on it work without any.

### 2. Operator control

- A node is a gateway only if its operator creates a `Gateway` and feeds it events. It is off by default.
- The operator decides which client identities may use it (`admit`), which destinations are allowed (`Policy`) and how much each client may use (`Config`). A gateway never dictates policy to other nodes.
- The node may announce the capability (`RouterConfig::gateway`, flag 2 of [Routing Design](routing.md#routing-design)). The flag is signed by the announcing identity and is only a claim. A client picks a gateway by its own rules: `Node::best_gateway` chooses among identities its trust store authorizes for the gateway capability, `Node::announced_gateways` lists what the network claims, nearest first.
- Operators carry the legal responsibility of their jurisdiction. The protocol provides quotas, policy and revocation. It provides no anonymity: the gateway sees the client identity and the destination, and the client sees nothing of the gateway's network.

### 3. Protocol

The client opens a stream channel ([Application Interface](#application-interface)) to the service `indiemesh/gateway/1`, directly or through an end-to-end session over relays ([Routing Design](routing.md#routing-design) step 6). Then:

Request, sent by the client as the first bytes of the stream:

| Octets | Meaning |
| --- | --- |
| 1 | Version, 1 |
| 1 | Command, 1 = connect |
| 1 | Address type: 1 IPv4, 2 IPv6, 3 host name |
| 4, 16 or 1 + n | Address, or length n (1 to 253) and name in ASCII letters, digits, `-`, `_`, `.` |
| 2 | Port, big endian |

Reply, sent by the gateway before any data:

| Octets | Meaning |
| --- | --- |
| 1 | Version, 1 |
| 1 | Status: 0 ok, 1 denied by policy, 2 unreachable, 3 busy, 4 malformed, 5 timeout |

After status 0 the stream carries raw bytes in both directions; each side's end of stream is passed on as a half close. After any other status the gateway ends the stream. A request longer than 262 octets or with unknown fields is answered with status 4.

### 4. Destination policy

- Ports: the operator's list; the default allows 80 and 443.
- Names: allow and deny lists of suffixes (`example.org` matches itself and `www.example.org`), deny first. Names are folded to lower case.
- Private space: loopback, private, link local, shared (100.64.0.0/10), multicast, documentation, unspecified and broadcast addresses, IPv6 unique local and link local addresses, and IPv4 mapped addresses of those are refused unless the operator allows them. The check applies to literal addresses and to every address a name resolves to, so a name cannot lead into the operator's network. The check is made by the connecting thread right before connecting, on the addresses it resolved, which avoids a second lookup.
- DNS is resolved at the gateway, so the client's resolver learns nothing and a client needs no uplink of its own.

### 5. Quotas and exposure

- At most `max_sessions` sessions in total, `max_per_client` per identity and `max_connecting` unfinished connects. Beyond that the channel is rejected with Busy.
- A byte budget per client identity, `rate` bytes per second with a `burst`, shared by all of its tunnels and both directions. A client over budget is not read from, so back pressure reaches it through the channel window ([Application Interface](#application-interface)).
- Idle sessions end after `idle_timeout`. A client that does not finish after a final status is reset after five seconds.
- Buffers are bounded per session (64 KiB each way). Connecting happens on a bounded number of short threads, DNS and connect timeouts included.
- The gateway keeps counters (`Stats`) and nothing else: no destinations, no addresses, no content.
- `revoke(peer)` ends all sessions of a client at once. Limits apply per identity, and identities cost nothing, so a determined client can multiply its share; the global limits are the real bound ([Open Network Principles](architecture.md#open-network-principles) principle 4). A public gateway that needs more must charge in a resource that cannot be created for free.

### 6. SOCKS5 front end

`socks::Proxy` lets unmodified programs use a gateway. It listens on a loopback address of the node and speaks SOCKS5 (RFC 1928):

- Only the no-authentication method and only CONNECT are supported. BIND and UDP ASSOCIATE are answered with "command not supported", unknown address types with "address type not supported". Other protocol versions are dropped.
- The listener must be loopback. The proxy has no authentication, so a listener on another address needs `allow_remote` and exposes the gateway to everyone who can reach it.
- IPv4, IPv6 and host name requests become `Target`s. Names are not resolved locally, so the program's resolver is not used and nothing leaks to the local network.
- Gateway statuses map to reply codes: denied to "connection not allowed", unreachable to "host unreachable", timeout to "TTL expired", busy and malformed to "general failure"; no gateway set or connected gives "network unreachable".
- Bounds: connections (default 64), setup time (30 s), idle time (300 s), 64 KiB per direction per connection. A closed local socket is passed on as a half close.
- The proxy is polled with the node (`Proxy::poll` after `Node::poll`) and never blocks. `set_gateway` names the connected peer that serves the gateway service.

### 7. Choosing a gateway

`gateway::client::Client` keeps one gateway for the proxy. `Client::drive` is the usual wiring after `Node::poll`: it counts tunnels that ended without an answer, selects and sets the proxy's gateway.

- Order: gateways the local trust store authorizes (`Node::trusted_gateways`, nearest first), then the network's announcements (`announced_gateways`, nearest first). A trusted gateway counts once a route to it exists, so a client that starts with an announced one keeps it until it fails.
- A directly connected gateway is used as is. Otherwise the client opens an end-to-end session (`connect_routed`) and waits up to 20 s.
- Three tunnels in a row that end without an answer, loss of the peer, a refused or timed out session drop the gateway. It is not used again for 5 s, doubling per failure up to 300 s; a working tunnel clears the history. The memory is bounded at 64 entries. Dropped routed sessions are closed, links are left alone.
- Nothing is chosen for the user beyond this: a client that wants a fixed gateway sets it on the proxy itself.

### 8. Tests

Request encoding round trip and every truncation, garbage and invalid names; address classification; policy matrices; echo through the gateway of 400 KB intact; name resolution at the gateway; refusal of private destinations by literal and by name; port and name policy; unreachable destinations and the gateway working afterwards; malformed requests; per-client share; unadmitted clients; revocation; idle end; the rate limit measured over time; a client reaching a gateway across a relay through an end-to-end session, after finding it by its announced flag. SOCKS5: connect by address and by name, 300 KB intact with half close, status mapping, unsupported commands and address types, no authentication, foreign protocols, no gateway, loopback binding, connection limit and setup timeout, a vanishing program.

### 9. Open points

- A trusted gateway that appears after another was selected does not displace it; there is no probing of gateway quality (latency, throughput) beyond hop metric and failures.
- UDP and DNS-over-gateway as separate commands.
- The IP tunnel.
- Payment or proof of work for public gateways, and abuse handling beyond blocking identities.
- The gateway runs in the caller's thread and uses blocking sockets only inside short connect threads; a production gateway needs an event loop and load testing. No independent review.
