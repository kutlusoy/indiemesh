# Links and sessions

How two nodes connect and exchange encrypted data. A link is the connection between two neighbours; everything above it (routing, applications) sees only authenticated, encrypted records.

Reference implementation: `crates/im-session` (handshake, records, fragmentation, reliable messages), `crates/im-link` (TCP and UDP links, admission, reliable stream). Test vectors: [vectors](IM-Vectors.md).

Contents: [1 Overview](#1-overview); [2 Open handshake](#2-open-handshake); [3 Records](#3-records); [4 TCP links](#4-tcp-links); [5 UDP links](#5-udp-links); [6 Reliable stream over UDP](#6-reliable-stream-over-udp); [7 Admission and limits](#7-admission-and-limits).

## 1. Overview

Two nodes need no prior knowledge of each other. One of them dials (a TCP or UDP endpoint from a beacon, a contact, the address book or by hand), the open handshake runs, and both learn the other's identity. The application then decides whether that identity is acceptable (usually: yes; trust only changes priorities, see [Trust](IM-Identity.md#3-trust)).

| Layer | What it gives | Where |
| --- | --- | --- |
| Open handshake | mutual authentication, fresh keys, no identity known beforehand | `im_session::open` |
| Ordered records | encrypted records over a reliable stream (TCP) | `im_session::Session`, `im_link::tcp` |
| Datagram records | encrypted records over lossy datagrams, replay window | `im_session::datagram` |
| Fragments | messages up to 64 KiB over small datagrams | `im_session::fragment` |
| Reliable messages | selective repeat for one message at a time | `im_session::fragment::reliable` |
| Reliable stream | ordered, exactly-once records with congestion control over UDP | `im_link::udp::{transport, stream}` |

All profiles use `Noise_XX_25519_ChaChaPoly_SHA256` (Snow 0.10) and the Ed25519 identity of [Identity](IM-Identity.md#1-identity). The primitives are not post-quantum secure ([IM-PostQuantum](IM-PostQuantum.md)); a post-quantum identity would be a new address version.

The session crate is `no_std` with `alloc`. Entropy comes from a platform callback that must fill the whole buffer or fail; no static Noise key is stored, every handshake creates a fresh one.

## 2. Open handshake

A link session between strangers. The profile is the only handshake of the network; the earlier closed profiles that pinned both identities in the prologue are removed.

**Identifiers.** Prologue `IndieMesh/IM-0036/v1`; for datagram links the mode is appended (`/datagram`, `/fragmented`, `/reliable`), so sessions of different modes never interoperate. Proof label `IndieMesh/IM-0036/v1/channel-binding:` (with the mode in between for datagram modes). The prologue holds no identity, which is what makes the profile open. There is no negotiation: what a node accepts on an endpoint is local configuration.

**Identity proof.** After message 3 each side signs `label || role || h`, where `h` is the 32 octet Noise handshake hash (it covers both ephemeral keys, both static keys and the prologue) and `role` is `0x01` for the initiator and `0x02` for the responder. The proof is the sender's 38 octet peer identifier and the 64 octet signature, sent as the first encrypted record of its direction (118 octets with the tag). A proof is valid for one handshake only, so it cannot be replayed or reflected.

**Flow.**

| Step | Direction | Content | Octets |
| --- | --- | --- | --- |
| 1 | initiator to responder | Noise message 1 (`e`) | 32 |
| 2 | responder to initiator | Noise message 2 (`e, ee, s, es`) | 96 |
| 3 | initiator to responder | Noise message 3 (`s, se`) and the initiator proof | 64 + 118 |
| 4 | responder to initiator | responder proof | 118 |

The responder checks the initiator proof before it signs anything. Neither side delivers or accepts application data before it has verified the other proof. A failed proof ends the handshake without a reply. The initiator may pin an expected responder identity and aborts on mismatch; the responder never requires a pin. Both proofs count as the first record of their direction, so application records start at sequence 1.

**Stateless address validation (datagram links).** A responder that gets message 1 over UDP keeps no state and does no Diffie-Hellman yet. It answers with a Retry: a cookie `HMAC-SHA256(secret, source address || time bucket)` truncated to 16 octets plus the 4 octet bucket, 21 octets in total, always shorter than message 1. The initiator repeats message 1 with the cookie prepended; only a valid cookie (current or previous bucket, constant time check, secret rotated at least every 120 s) creates handshake state. TCP needs no cookie; it relies on admission and deadlines (section 7).

**Loss recovery.** The initiator drives: it repeats its current flight after 250 ms, doubling up to 2 s, at most 8 times per flight and never beyond the caller's timeout. The responder keeps no timers: a repeated message 1 with a valid cookie is answered with the stored message 2, a repeated message 3 with the stored proof (at most 4 times). A reply is never longer than the datagram that caused it, so there is no amplification. A late copy of an earlier flight does not restart a completed handshake. A failed attempt is never reused.

**Order of expensive work** (stop at the first failure): admission, cookie, message 1 and 3 (one Diffie-Hellman each side), proof verification (one signature) before any signing, then the policy decision on the learned identity. Under overload a responder may require a proof of work before the Diffie-Hellman operation; its format is not defined yet.

**Security notes.**

- Misbinding and replay are excluded by the signature over `h`, the role octet and the label.
- XX hides the initiator's static key from passive observers only. Identities are public in an open network; the handshake gives no anonymity (see [anonymity](IM-Anonymity.md)).
- Strangers cost the responder two Diffie-Hellman operations and one signature verification per completed attempt. This is bounded by admission, not free.
- A flood of legitimate-looking handshakes cannot be removed; per link, per address and aggregate limits keep it bounded and equal for all identities.

**Open points.** Puzzle format and difficulty schedule; coverage-guided fuzzing of the handshake inputs; whether the proof needs a length field for larger identities.

## 3. Records

**Ordered records (TCP).** After the handshake the Noise transport mode carries records with implicit nonces and separate directional keys. A record is a two octet big-endian ciphertext length followed by the ciphertext (16 to 4096 octets; at most 4080 octets of plaintext plus the 16 octet tag; empty records are normal). Any record error, including a wrong length, a failed authentication or a partial record after a timeout, closes the link. Each direction allows at most 2^20 records; then the link ends and a new handshake follows (no rekeying yet). A receive timeout before any octet was read leaves the link open.

**Datagram records (UDP).** One record per datagram:

| Field | Size |
| --- | --- |
| Sequence | 8 octets, big endian, used as the Noise nonce and as additional data |
| Ciphertext | equal to the plaintext |
| Tag | 16 octets |

Sequence 0 is used by the handshake proofs; data starts at 1 and never repeats; each direction allows 2^20 records. A record is 24 to 4096 octets, so a record budget of 200 octets carries 176 octets of plaintext. The receiver authenticates a record before touching its replay window (64 sequences); forged future sequences cannot advance it. Loss and reordering inside the window do not harm the session; authentication and replay failures are dropped and do not close it. Records carry no session identifier, so the adapter must route a packet to the right association by its socket. No migration between addresses, no acknowledgment, no retransmission at this layer.

**Fragments.** A message of 1 to 65535 octets is cut into at most 256 fragments, each one record. Fragment plaintext:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 2 | marker `49 01` |
| 2 | 8 | message identifier, nonzero, increasing per direction |
| 10 | 2 | total length |
| 12 | 2 | chunk size |
| 14 | 2 | fragment index |
| 16 | n | data |

The chunk budget is the record MTU (at most 4096) minus 40 (16 header, 8 sequence, 16 tag); at an MTU of 200 a message can be 40960 octets, at 64 octets 6144. The receiver reassembles one message at a time into a caller-owned buffer with a 256 bit bitmap and an absolute deadline that neither duplicates nor progress extend. A conflicting or inconsistent authenticated fragment retires the message; lower or retired identifiers are stale. A complete message appears only once, after all fragments were authenticated.

**Reliable messages.** On top of fragments: acknowledgments (marker `49 02`, 18 octets plaintext: identifier, total, chunk, cumulative base, selective bitmap), selective repeat with a window of 1 to 16 fragments, pacing, 1 to 16 attempts per fragment and an absolute send deadline. One outbound and one inbound message per association. A complete acknowledgment confirms reassembly, not processing; exactly-once across sessions needs the application's own identifiers. Reliable messages have no congestion control and no keepalive; section 6 is the general transport.

Every sealed record of a session uses a fresh sequence, also a retransmission. Session state is never cloned, persisted or restored.

## 4. TCP links

`im_link::tcp::TcpLink` carries ordered records over a connected TCP stream the caller owns (`initiate_open`, `accept_open`). A TCP stream starts with one suite octet: `0` is the open handshake of section 2 (the 32 octet first message follows), `1` is the same handshake under a shared secret (a 56 octet first message, see section 4.1) and anything else ends the connection. The handshake messages have fixed lengths. Reads and writes obey one total deadline per operation; `TCP_NODELAY` is set. `wait_readable` peeks without consuming, so a later receive reads a whole record. A partial write is never repeated. A responder applies the admission gate first, then the handshake, then the caller's policy on the learned identity; a refusal closes the connection without a reply.

### 4.1 Shared secret

Part of the [post-quantum draft](IM-PostQuantum.md). Two contacts that share a 32 octet secret run `Noise_XXpsk2_25519_ChaChaPoly_SHA256` instead of `XX` (prologue and label unchanged, so the suite name separates the two). The secret enters the key schedule at message 2, next to the Diffie-Hellman results: an attacker must know the secret or break X25519, and a recorded session stays closed to a quantum computer. The first message carries `e` and an 8 octet payload: 4 random octets and 4 octets of `SHA-256("IndieMesh/IM-0053/v1/psk-hint:" || secret || random)`, so the responder finds which contact's secret to use without the secret or the contact being visible (sealed with the tag of the payload, 56 octets in all). The responder reads the first message once to learn the hint, picks the secret, and reads it again under that secret. Messages 2 and 3 and the proofs are unchanged.

**The secret is permanent.** The contact secret never changes by itself: not after a session, not after a failed one, not at a restart. It stays until it is replaced by hand (pair again). The session keys are fresh for every handshake. The handshake still derives `SHA-256("IndieMesh/IM-0053/v1/psk-next:" || secret || handshake hash)`; the node no longer stores it, it only tells that the session ran under the secret (the vectors keep its value as a check of the handshake hash). A node that comes with a pairing code binds the code itself as the secret. Earlier builds renewed the secret and kept older ones; a state from them keeps its current secret and drops the rest, and a contact whose two current secrets differ pairs again. **Admission is open; contacts are not.** A node meets any compatible node with the plain authenticated handshake (no secret): discovery, the neighbour link, the exchange of routes and the forwarding of traffic need no contact secret and grant no contact rights (chat, files, rooms and the gateway still ask for a trusted contact), within the usual limits on neighbours and handshakes. A contact secret is only an extra protection between two people who paired; it never decides whether a node may take part in the mesh, and an owner update authorization (the owner secret) is independent of both. A secret admits only the identity it belongs to (the secret of the contact that authenticated; the open pairing code admits only a peer that has no secret yet and binds it once; any other secret is refused on every link type, `im_link::PskRules`). A plain session with a contact that has a secret is **admitted as a neighbour only** (`Node::limited`, one place decides it for TCP, UDP, routed and radio): the link carries discovery, routes and forwarding, and the contact is shown as "pair again", but no protected service is served over it in either direction (`Error::Unprotected` when asking, `NoService` when asked, nothing waiting is sent); only the name query and the services the node publishes stay open. The protected status belongs to the session that was authenticated with the secret, not to a stored entry. There is no silent downgrade of protected communication: a failed dial under the secret is followed by a separate plain dial (which is a neighbour link, never a contact), and the next one under the secret again; pairing again, or a matching secret, makes the next session a protected one at once. Blocks and the limits on neighbours apply to a neighbour link as to every other link (`set_strict_psk(false)` switches the restriction on protected services off). A contact restored from a backup has no secret and pairs again. On UDP the first message is 56 octets instead of 32 and is recognised by its length: both lengths are answered by the stateless Retry, and the repeated first message carries the cookie in front of either (`20 + 32` or `20 + 56` octets). The responder reads it as on TCP and takes the secret it names. The reliable stream, the plain datagram link and a server socket with many initiators all do this (`accept_open_psk`, `UdpListener::set_rules`, `take_renewal`); the fragment link and the in-session reliable link do the same, with their own prologue (`UdpMessageLink::initiate_open_psk`, `UdpReliableLink::accept_open_psk`).

The routed handshake ([IM-Routing](IM-Routing.md)) carries it as well: the first routed packet is 1 + 56 octets (the path need of 97 octets is unchanged), the responder takes the secret the message names, the secret is not changed, and a contact with a secret is served only under it, and a secret of another contact is refused.

## 5. UDP links

`im_link::udp` provides `UdpLink` (raw datagrams), `UdpMessageLink` (fragments), `UdpReliableLink` (reliable messages) and `UdpListener` (many initiators on one socket, each with its own session and Retry). The caller passes an exclusively owned, connected socket and a record MTU of 160 to 4096 (the largest handshake flight must fit). The adapter uses bounded buffers and deadlines, rejects oversized datagrams instead of truncating them, and discards wrongly sized handshake packets while waiting under the original deadline. A success of `send` is not a delivery acknowledgment.

Handshake inputs are bounded: up to 4 initial candidates before a response, up to 32 candidates per later flight; a candidate that Snow rejects without advancing its state (decryption, Diffie-Hellman or input error) may be discarded, anything else is fatal. Plain UDP relays can forward the packets without holding keys; sizes and timing stay observable and relays can delay or drop.

## 6. Reliable stream over UDP

The channel layer of [applications](IM-Applications.md#1-interface-and-addresses) needs ordered, exactly-once delivery with backpressure. Over UDP and radio there is no operating system transport, so `im_link::udp::{transport, stream}` provides a small one inside an authenticated datagram session. Every packet is the plaintext of one session record; a retransmission is sealed again with a new sequence.

| Type | Value | Body |
| --- | --- | --- |
| DATA | 1 | sequence (4), payload (at most MTU - overhead - 5) |
| ACK | 2 | next expected (4), window (2), selective bitmap (32) |
| PING | 3 | none, answered with an ACK |
| CLOSE | 4 | none, sent three times |

- **Reliability.** 32 bit sequence numbers from 0; one ACK per batch of arrived packets (also for duplicates); retransmission timeout per RFC 6298 (initial 500 ms, 100 ms to 5 s, doubled on expiry); a record is lost after three later selective acknowledgments; the receiver delivers in order and buffers at most 256 records ahead of a gap.
- **Congestion and flow control.** The congestion window starts at 4 records, grows by one per acknowledged record below the threshold and by one per window above; a timeout sets the window to 1, a fast retransmission halves it. The advertised window is the smaller of the configured window (default 64) and the free delivery queue (128). Pacing spaces data by the smoothed round trip time divided by the window. A zero window is probed with PING. Channel credit (applications) is independent: the transport window protects the link, credit protects the application.
- **Liveness.** PING after 5 s of silence; the link is dead after 30 s without input or more than 8 timeouts without progress; an orderly end sends CLOSE after everything was acknowledged.
- **Large records.** A link record up to about 4 KiB is split into transport records; the first octet is 1 (more follow) or 0 (last). A record is queued whole or not at all.
- **Bounds.** 128 records queued or in flight, 256 ahead of a gap, 128 plus 16 delivered but unread. The sender never produces more packets than it receives, and an unauthenticated sender never gets an ACK.

`Node::connect_udp` and `accept_udp` use this stream with the open handshake (minimum datagram 576 octets), so every channel mode works over UDP; `connect_udp_datagrams` keeps a plain datagram link for programs that prefer loss over delay. A listener serves reliable or plain sessions, not both, and takes the identity as a parameter per poll.

Not done: delayed acknowledgments and ranges beyond 256 records, path MTU discovery, independent loss recovery per channel (one lost packet delays all channels of the link), a fixed-size variant without allocation for `no_std`, measurements on real networks and radios.

## 7. Admission and limits

Every responder entry point takes a shared `Admission` (one instance per node, not per connection). It identifies sources by the remote IP (IPv4-mapped IPv6 normalized), acquires a permit before any cryptographic work and releases it on return, with no lock held during I/O.

| Default | Limit |
| --- | --- |
| Concurrent inbound handshakes | 8 |
| Admitted attempts per window, global | 32 |
| Admitted attempts per source IP and window | 8 |
| Window | 10 s |
| Handshake I/O budget | 10 s |
| Tracked source addresses | 64 |

All limits except the table size are configurable; zero is rejected. Failed and successful attempts both use the budget. The defaults are engineering choices, not measured optima; a fixed window allows bursts at its edge, and nodes behind one NAT share a quota. The gate bounds admitted attempts, not all packets, and not established links. Listeners must additionally bound established associations and exposure.

Limits that hold for every link: 2^20 records per direction, 4096 octets per record, 8 s to 10 s per handshake, bounded buffers everywhere, errors close the link and output is discarded on error.

**Not yet reviewed.** Platform entropy, key custody and zeroization (Snow's internal state is not erased by us), the dependency graph, and any radio carrier. The reference has had no independent audit.
