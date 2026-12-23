# Links and sessions

How two nodes connect: handshake, encrypted records, TCP and UDP links, fragmentation and reliable delivery.

Contents: [Open Link Handshake Profile](#open-link-handshake-profile); [Authenticated Ordered Sessions](#authenticated-ordered-sessions); [Ordered IP Links](#ordered-ip-links); [Authenticated Datagram Sessions](#authenticated-datagram-sessions); [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation); [Bounded Reliable Message Delivery](#bounded-reliable-message-delivery); [Reliable transport over datagram links](#reliable-transport-over-datagram-links); [Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits); [Host Handshake Input and Idle Link Handling](#host-handshake-input-and-idle-link-handling)


## Open Link Handshake Profile


- **Reference implementation:** `crates/im-session` module `open`, `crates/im-session` module `open::{cookie, datagram}`, `crates/im-link` `tcp` and `udp` (open constructors)


### 1. Scope

This profile lets two nodes establish an authenticated, encrypted link session when neither knows the other's identity in advance, as required for the open network of [Open Network Principles](architecture.md#open-network-principles). It is a separate profile. The closed profiles ([Authenticated Ordered Sessions](#authenticated-ordered-sessions), [Authenticated Datagram Sessions](#authenticated-datagram-sessions)) are unchanged and keep their pinned identities.

It defines the Noise pattern use, the identity proof, a stateless address validation for datagram transports, resource ordering and limits. It does not define trust decisions, routing or discovery.

### 2. Goals and non-goals

Goals:

- Accept an initiator whose identity is not known beforehand, and let the application decide afterwards whether the learned identity is acceptable.
- Prevent identity misbinding: a proof made for one handshake cannot be replayed into another, and an attacker cannot make a peer believe it talks to a different identity.
- Keep unauthenticated work small: no signing and no state before the source is validated on spoofable transports, and no response larger than the request that caused it before validation.

Non-goals:

- Hiding the initiator's identity from active attackers. XX hides the initiator's static key from passive observers only; identities are public in an open network.
- Anonymity, deniability or protection against a peer that is itself malicious.

### 3. Profile identifiers

| Item | Value |
| --- | --- |
| Noise pattern | `Noise_XX_25519_ChaChaPoly_SHA256`, as in [Authenticated Ordered Sessions](#authenticated-ordered-sessions) |
| Prologue | ASCII `IndieMesh/IM-0036/v1` and nothing else |
| Proof label | ASCII `IndieMesh/IM-0036/v1/channel-binding:` |

The prologue contains no peer identity, which is what makes the profile open. A closed and an open handshake never interoperate because their prologues differ, so a downgrade by an active attacker fails the handshake instead of weakening it. Which profile a node attempts or accepts on an endpoint is local configuration; a transport MAY use a distinct port, ALPN value or datagram profile byte to avoid wasted attempts. There is no in-band negotiation.

### 4. Identity proof bound to the handshake hash

[Authenticated Ordered Sessions](#authenticated-ordered-sessions) signs the static key in the handshake payload. That is sufficient with pinned identities but not in the open case, where a proof could be lifted from another handshake that uses the same static key. This profile signs the final Noise handshake hash instead.

Let `h` be the 32-octet handshake hash after message 3 (`get_handshake_hash` of snow 0.10, available once the handshake is complete; both sides obtain the same value). Let `role` be one octet: `0x01` initiator, `0x02` responder. The signed input is the concatenation:

```
label || role || h
```

where `label` is the proof label of section 3. The hash `h` covers both ephemeral keys, both static keys and the prologue, so the signature binds the proof to this exact session and to both endpoints. The role octet prevents reflection of a proof to the other side.

The proof record carries the sender's canonical peer identifier and the signature: 38 plus 64 octets for the Ed25519 identity of [Peer Identity Profile](identity.md#peer-identity-profile).

Because `h` is final only after the last handshake message, the proofs are sent as the first encrypted transport records. Each side MUST NOT deliver or accept application data before it has verified the peer proof.

The static key is not signed separately. Authentication of the static key follows from the signature over `h`, which commits to it.

### 5. Message flow

| Step | Direction | Content |
| --- | --- | --- |
| 1 | Initiator to responder | XX message 1, `e`, empty payload (32 octets) |
| 2 | Responder to initiator | XX message 2, `e, ee, s, es`, empty payload (96 octets) |
| 3 | Initiator to responder | XX message 3, `s, se`, empty payload (64 octets) |
| 4 | Initiator to responder | First transport record: initiator proof (118 octets) |
| 5 | Responder to initiator | First transport record: responder proof (118 octets) |

Step 4 is sent together with step 3. Both proof records count as the first record of their direction, so application records start at sequence 1.

Rules:

- The responder verifies the initiator proof (step 4) before sending its own (step 5). This ensures that the responder spends a signature only for an initiator that has completed the handshake and proved possession of its identity key.
- The initiator verifies the responder proof before it exposes the session.
- A proof that fails verification, has an invalid identity encoding, a wrong length or arrives out of order terminates the handshake without a response.
- After successful verification the node learns the peer identity and MUST hand it, together with the profile, to the admission policy (section 7) before the session is usable.
- The initiator MAY pin an expected responder identity (for example from a contact exchange or a configured neighbour). It then compares the learned identity and aborts on mismatch. The responder MUST NOT require this.

### 6. Datagram transports and stateless address validation

On a transport where the source address can be spoofed (UDP, radio broadcast domains), an open responder would otherwise perform a Diffie-Hellman operation and hold state for any sender. The following applies before step 2.

1. The responder receives step 1. It MUST NOT create handshake state, generate a key pair or perform a Diffie-Hellman operation yet, unless the load is low and address validation is switched off by local policy.
2. It replies with a Retry containing a cookie: `HMAC-SHA256(secret, source address || time bucket)` truncated to 16 octets, plus the 4-octet time bucket. The Retry is at most as long as the step 1 datagram. This is always true for 32 octets of `e` with a profile byte and header against a Retry of 1 + 4 + 16 octets.
3. The initiator retransmits step 1 with the cookie prepended. The responder verifies the cookie against the current and previous bucket with a rotating secret, in constant time. Only then does it create handshake state and send step 2.
4. The responder secret rotates at least every 120 seconds. It needs no per-initiator state.

This is the pattern of WireGuard and DTLS (HelloVerifyRequest) adapted to a profile with no pre-shared responder key. The cookie proves only that the initiator can receive at its source address. It does not stop an attacker that controls many addresses; per-neighbour and global limits ([Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits), [Open Network Principles](architecture.md#open-network-principles)) remain in force.

Transports with a connection already established at the link layer (TCP, TLS, connected BLE or Wi-Fi Direct sockets) do not need a cookie. They rely on the admission limits, deadlines and the ordering of section 7.

An initiator that gets no response retries with a fresh handshake object under a bounded schedule (a small fixed number of attempts and capped exponential delay). The bounds of [Host Handshake Input and Idle Link Handling](#host-handshake-input-and-idle-link-handling) apply, and a failed handshake object is never reused. Loss recovery of steps 2 to 5 follows these rules, implemented for the open datagram profile in `im-link`:

- The initiator drives. It repeats its current flight (the first message, then the first message with cookie, then message 3 together with its proof) after 250 ms, doubling up to 2 s, for at most 8 transmissions per flight and never beyond the caller's timeout.
- A responder keeps no timers. A repeated first message with a valid cookie is answered with the stored message 2. The responder never runs the handshake again for it, so the keys of an attempt do not change.
- The responder proof is kept until the first authenticated record of the initiator arrives. A repeated message 3 or proof from the initiator is answered with the stored proof, at most 4 times, so an answer of at most 118 octets to a datagram of at most 118 octets bounds amplification at one.
- A late copy of an earlier flight does not restart a handshake that just completed.
- A failed attempt is never reused: after the final transmission the caller starts a new handshake object.

### 7. Ordering of expensive work and admission

A responder MUST apply these stages in order and stop at the first failure:

1. Transport admission: connection, per-address and global limits ([Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits)), deadlines ([Host Handshake Input and Idle Link Handling](#host-handshake-input-and-idle-link-handling)).
2. On datagram transports: cookie validation (section 6).
3. Noise messages 1 and 3 processing: bounded, fixed length, one Diffie-Hellman operation each side.
4. Proof verification (one signature verification) before any signing.
5. Policy decision on the learned identity.

Under overload, a responder MAY require an adaptive proof of work before stage 3 ([Open Network Principles](architecture.md#open-network-principles) section 5.2). The puzzle is carried in the Retry of section 6 or, on stream transports, in a fixed-size challenge frame before step 1. Its format is not part of this version.

Stage 5 uses the learned identity only for local decisions: closed deployments consult the trust store and drop unauthorized identities; open ones apply per-identity bounds that cost nothing to evade, so quotas MUST NOT depend on the identity alone but on link, address and aggregate load. A node MAY keep a local preference for known identities.

All limits of [Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits) on record counts and sizes, and the replay protections of the transport profiles, apply unchanged after the handshake.

### 8. Security considerations

- **Identity misbinding.** The signature covers `h`, role and label. An attacker who relays messages between two honest nodes still obtains no session in which either believes it talks to the other, because the nodes see different `h` values.
- **Key compromise impersonation and replay.** A proof is valid for one `h` only and `h` contains fresh ephemeral keys of both sides. Replaying a proof from a captured handshake fails.
- **Unknown key share.** The static key is not directly signed, but any identity that signs `h` has been given the static keys through the hash. A peer cannot claim another peer's static key without breaking the signature over `h`.
- **Interaction with the closed profile.** The same Noise static key and Ed25519 identity may be used in both profiles because the prologue and signed inputs are distinct. Implementations SHOULD still derive a separate Noise static key per profile to limit cross-protocol exposure.
- **Cost for strangers.** Before cookie validation (datagram) the responder does constant, small work. After it, it does two Diffie-Hellman operations and at most one signature verification per handshake and one signature per successful verification. This is still not free; it is bounded by admission and the optional puzzle.
- **Identity privacy.** The responder identity is revealed to any initiator that completes step 3, the initiator identity only after step 3. Both are public in the open network by design.
- **Denial of service by a legitimate-looking flood.** Cannot be removed; limits per link, per address and in aggregate keep it bounded and equal for all identities.

### 9. Open points

1. In snow 0.10.3 `get_handshake_hash` exists only on `HandshakeState`, so `h` is read after the last message and before the conversion to transport mode. The tests confirm that both sides obtain the same value.
2. Puzzle format, difficulty schedule and cost on small devices ([Open Network Principles](architecture.md#open-network-principles) section 6).
4. Retransmission and loss recovery of handshake steps on datagram links.
5. Whether identity signature agility (more than Ed25519) needs a length field in the proof record. The version of the prologue covers incompatible changes; a proof length field could allow hybrid identities without a new version.
6. Done in part: randomized corruption tests discard every corrupted message 3 and proof record without ending the handshake, and a test shows that the Retry (21 octets) is shorter than the first message for any address length and does not verify for another address, a distant time or a flipped octet. Open: published handshake vectors (they need fixed ephemeral keys in test builds) and a coverage guided fuzz target (B5 of the work list).

## Authenticated Ordered Sessions


- **Reference implementation:** `crates/im-session`

### 2. Entropy and key lifetime

Each endpoint creates a new Noise static key per handshake using its trusted platform CSPRNG. Noise generates fresh ephemeral keys from the same source. The platform supplies an entropy callback that MUST fill the entire requested buffer or return an error. It MUST NOT use predictable, fallback or reused random state. No static Noise private key is persisted.

The core clears the temporary private key vector it receives from the library. It does not guarantee erasure of the library's internal key state or compiler-generated copies. Platform entropy, key custody, internal key zeroization and resource bounds require review before deployment.

The reference uses Snow 0.10.3, the default cryptographic resolver for the selected primitives, and a wrapper that rejects all-zero X25519 results using a constant-time comparison. The platform supplies randomness. No locally implemented curve arithmetic, cipher, nonce derivation or key schedule is used.

### 4. Ordered transport records

After confirmation, application records use Snow's stateful transport mode with separate directional keys and implicit ordered nonces. Record ciphertext length equals plaintext length plus the 16-octet authentication tag. Plaintext length is at most 4080 octets, permitting ciphertext within the IM-0001 logical payload limit of 4096 octets. Empty records after the confirmation are normal application records.

The caller MUST preserve record boundaries, prevent reordering and ensure reliable delivery. Every record error, including incorrect local buffer size, closes both directions in the reference implementation. The caller MUST disregard output on error and establish a new session after failure; it MUST NOT retry a failed seal or open using the same state.

The ordered Noise transport manages its nonces. Replay, corruption or out-of-order delivery fails authentication and closes the session. The separate experimental [Authenticated Datagram Sessions](#authenticated-datagram-sessions) profile defines datagram nonce management and independent replay domains. Multipath scheduling and congestion behavior remain unspecified. Transport state MUST NOT be cloned, persisted or restored. As specified in [Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits), each direction is limited to 2^20 successful application records after confirmation. An attempt beyond that budget closes both directions and requires a fresh authenticated association. The optional managed host lifetime and poll-driven replacement policy are defined by a removed design. Rekey synchronization and application-level cutover remain unspecified; no production deployment is supported.

### 5. Portability and limits

The session crate uses `no_std` with `alloc`. The framing, identity and path core remains separate. Final embedded firmware requires platform allocator and entropy integration; compilation for a bare-metal Rust target does not validate ESP32 operation or its memory consumption.

The stable identities are bound through the prologue rather than broadcast in plaintext messages. This does not provide anonymity or protect against an active observer who already knows candidate identities. Relay paths carry opaque records but can still observe traffic metadata or interrupt delivery.

The dependency version includes the published fixes for RUSTSEC-2024-0011 and RUSTSEC-2026-0626. The implementation and full dependency graph have not received an independent security audit.


## Ordered IP Links


- **Reference implementation:** `crates/im-link`, optional feature `tcp`

### 1. Transport boundary

The first host adapter carries [Authenticated Ordered Sessions](#authenticated-ordered-sessions) over a connected TCP stream. It uses standard OS sockets and OS-provided entropy. The adapter does not replace the IndieMesh identity with an IP address or rely on TCP for authentication.

The platform is responsible for connecting or accepting sockets, route and interface policy, connection admission, and OS permissions. The reference does not automatically dial discovery advertisements or select an OS route. Both endpoints must know the other endpoint's pinned identity before starting the handshake.

The discovery entry point checks that the current hint belongs to the intended peer, has not expired, was admitted by the same local identity, and matches the actual connected remote IP/port and local IP. The caller MUST enforce the interface and route identified by the hint before connecting; matching the socket addresses alone does not establish interface confinement. Discovery hints are not authenticated until [Authenticated Ordered Sessions](#authenticated-ordered-sessions) succeeds.

A socket MUST be exclusively owned by its link and MUST NOT be cloned or shared with unrelated readers or writers. The handshake uses the fixed message lengths in [Authenticated Ordered Sessions](#authenticated-ordered-sessions) without an additional length header. Both sides exchange application records only after confirmation.

### 2. Record framing

Each encrypted record is preceded by its unsigned two-octet big-endian ciphertext length. The permitted ciphertext length is 16 through 4096 octets, inclusive. The length is outside Noise encryption; the complete ciphertext and its length must pass Noise authentication. A false length can cause a bounded delay or terminate the connection, but does not permit authenticated plaintext modification.

Reads and writes are bounded by the caller's total per-operation deadline. A receive timeout before any record byte has been consumed leaves the association open. A timeout after partial record consumption, malformed record, other I/O failure, buffer error or authentication error closes the association. See [Host Handshake Input and Idle Link Handling](#host-handshake-input-and-idle-link-handling). Partial writes MUST NOT reuse the session or be silently repeated. An application MUST disregard output on error. Successful transport writes do not establish application delivery.

## Authenticated Datagram Sessions


- **Reference implementation:** `crates/im-session/src/datagram.rs`, `crates/im-link/src/udp.rs`

### 1. Scope

This experimental profile carries bounded, encrypted application datagrams over transports that may lose, duplicate or reorder packets. It uses the Noise suite of the open handshake, fresh key generation, entropy requirements, identity verification and X25519 checks. It is not wire-compatible with [Authenticated Ordered Sessions](#authenticated-ordered-sessions), DTLS or other Noise-based protocols.

The peer identity is learned in the handshake and checked against the local admission policy (see [Peer Trust Model](identity.md#peer-trust-model)); a caller may pin an expected identity. Transport addresses and relay identities do not replace endpoint authentication. Intermediate IP routers or compatible authorized relays need not hold endpoint keys.

### 2. Handshake

The session is created by the [open handshake](#open-link-handshake-profile) over datagrams (stateless Retry, three flights, two identity proofs). The mode (plain datagram, fragmented or reliable) is part of the prologue, so sessions of different modes never interoperate. After the proofs the endpoints use Noise stateless transport mode; nonce zero is used by the proofs and data starts at sequence one.

### 3. Record format

| Field | Size |
| --- | --- |
| Sequence | 8 octets, unsigned big-endian |
| Ciphertext | Variable, equal to plaintext length |
| Authentication tag | 16 octets |

Each direction has an independent Noise transport key and sequence counter. The sequence is passed as the numeric Noise nonce; the exact encoded sequence field is additional authenticated data. The Noise implementation performs nonce encoding and AEAD operations.

The data sequence starts at one, increases monotonically and MUST NOT be reused with the same key. The reference permits sequence values from 1 through 1048576 inclusive in each direction as a conservative initial operational limit, not a cryptographic maximum. Sending beyond this limit requires a fresh authenticated association. Rekey negotiation is not implemented. A sequence consumed for encryption MUST NOT be reclaimed after local transport failure. State MUST NOT be cloned, persisted or restored.

Record length is 24 through 4096 octets, including the sequence and tag. Empty authenticated datagrams are permitted. For a record MTU of at least 24 octets, the maximum plaintext is the smaller of the MTU and 4096, minus 24. A 200-octet record budget therefore carries at most 176 plaintext octets. Link-specific headers and any outer framing are excluded from this calculation.

### 4. Replay and packet loss

The receiver authenticates the complete record before committing a sequence to the 64-sequence replay window. Forged future sequences MUST NOT advance the window. An authenticated sequence is accepted at most once in this association and direction; sequences outside the window are rejected. Packet loss and reordering within the window do not invalidate healthy sessions.

The reference clears decrypted output on authentication or replay failure. Callers MUST disregard all output on error. Syntax errors, invalid sequences, authentication failures and replay rejections do not close a healthy receive state. An unexpected local encryption failure closes the association.

Records do not carry a session identifier. Adapters MUST demultiplex packets to the correct independently authenticated association. The raw datagram profile does not support address migration, shared session state across paths, application-level deduplication between sessions, acknowledgments, retransmission, congestion control or deferred delivery. The separately authenticated [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation) profile provides bounded application-message fragmentation.

### 5. UDP adapter

The optional `im-link/udp` host feature accepts exclusively owned, connected UDP sockets and a caller-selected record MTU. The current adapter requires an MTU from 160 through 4096 octets to accommodate the largest handshake message. Lower data record budgets are supported by the session core but require a different handshake adapter.

The adapter uses platform entropy, bounded buffers and operation deadlines. Datagram boundaries are preserved; oversized packets are rejected rather than accepted as truncated messages. UDP send success is not a delivery acknowledgment. Network selection, path MTU, socket setup, peer trust and application retry policy remain caller responsibilities.

Multiple authorized IP relays can forward opaque UDP packets without participating in the IndieMesh security association. This is not a native radio relay implementation. Packet sizes, timing and network addresses remain observable. Relays can delay or discard traffic.

### 6. Limits

This profile is classical, not post-quantum secure. The [Authenticated Ordered Sessions](#authenticated-ordered-sessions) limitations on key custody and zeroization apply. No independent audit, radio interoperability, airtime compliance, range or RF throughput has been established. The portable core uses `no_std` with `alloc`; host UDP support requires `std`.

### 7. References

- Noise Protocol Framework, out-of-order transport messages: https://noiseprotocol.org/noise.html#out-of-order-transport-messages
- DTLS 1.3, anti-replay: https://www.rfc-editor.org/rfc/rfc9147.html#section-4.5.1

Host responder admission is additionally specified in [Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits). This does not constitute a public listener or address validation protocol.


## Bounded Authenticated Fragmentation


- **Reference implementation:** `crates/im-session/src/fragment.rs`, `crates/im-link/src/udp.rs`

### 1. Scope

This experimental profile transports bounded, nonempty application messages as independently authenticated fragments. It is application-neutral and can carry logical IM-0001 frames, transaction data, sensor data or application-defined file chunks. It does not define application semantics, reliability, delivery acknowledgments, streaming or radio-layer fragmentation.

The profile uses [Authenticated Datagram Sessions](#authenticated-datagram-sessions)'s record format and cryptographic suite. It has a separate Noise prologue prefix `IndieMesh/IM-0010/v1` and identity proof prefix `IndieMesh/IM-0010/v1/static-key:`. The canonical peer identifiers, static public key and remaining handshake rules are unchanged. Both endpoints MUST select this profile before the handshake; automatic negotiation or fallback is not supported. An [Authenticated Datagram Sessions](#authenticated-datagram-sessions) raw datagram association MUST NOT be used for fragmented records.

The reference consumes a freshly established [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation) association into a single message session. Raw datagram methods reject the fragmented profile. The profile inherits [Authenticated Datagram Sessions](#authenticated-datagram-sessions)'s key lifetime, authentication and replay rules.

### 2. Fragment format

One fragment occupies one authenticated record plaintext. All multibyte integers are unsigned big-endian.

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 2 | Profile marker (hexadecimal 49 01) |
| 2 | 8 | Message identifier |
| 10 | 2 | Total message length |
| 12 | 2 | Chunk size |
| 14 | 2 | Zero-based fragment index |
| 16 | Variable | Fragment data |

The message identifier is nonzero and increases monotonically in each direction of one association. It MUST NOT be reused or wrapped. Identifiers are independent of record sequences and are not globally unique.

Total length is 1 through 65535 octets. Chunk size is 1 through the smaller of total length and 4056 octets. The fragment count is the ceiling of total length divided by chunk size and MUST NOT exceed 256. The index MUST be less than this count. Fragment data length MUST equal the smaller of chunk size and the remaining message length at offset index times chunk size. All fragments of a message MUST share its identifier, total length and chunk size. These constraints rule out overlapping and ambiguously sized fragments.

For an [Authenticated Datagram Sessions](#authenticated-datagram-sessions) record MTU, the available chunk budget is the smaller of MTU and 4096, minus 40 octets (16 fragment header, 8 record sequence, 16 authentication tag). At least one data octet must fit. Maximum message size for this budget is the smaller of 65535 and 256 times the chunk budget, also subject to receiver capacity. Outer framing and transport headers are excluded. The initial handshake still requires intact messages up to 160 octets or a separately specified lower-layer adapter.

| Record MTU | Maximum chunk payload | Maximum message under the fragment count cap |
| --- | --- | --- |
| 64 | 24 | 6144 |
| 200 | 160 | 40960 |
| 4096 | 4056 | 65535 |

These are protocol budgets, not measured radio payload capacities.

### 3. Sender

The reference selects the smaller of message length and available chunk budget, then assigns one new message identifier. Invalid local parameters do not consume an identifier. An outbound message object holds the immutable source data and layout; indexed fragments may be sealed in any order. If a fragment is regenerated, it MUST use a new [Authenticated Datagram Sessions](#authenticated-datagram-sessions) record sequence. Record sequence exhaustion requires a fresh association.

The initial sender permits only one outbound object at a time. Dropping it abandons the ability to regenerate that message identifier. The receiver is not assumed to have accepted a new message merely because the sender finished emitting packets.

### 4. Receiver

The receiver MUST authenticate a complete fragment record and apply the [Authenticated Datagram Sessions](#authenticated-datagram-sessions) record replay window before interpreting its plaintext. Invalid records MUST NOT alter the reassembly identifier or bitmap. A syntactically invalid but authenticated fragment may consume an [Authenticated Datagram Sessions](#authenticated-datagram-sessions) record sequence.

The reference uses one caller-owned message buffer of at most 65535 octets and a fixed 256-bit fragment bitmap per association. No fragment-triggered allocation occurs. A receiver may provide a smaller buffer, including on IndieMesh Lite. An oversized message is rejected before adopting its identifier.

Any valid fragment can start reassembly, including one with a nonzero index. A higher identifier is rejected while a different message is active; a lower or retired identifier is rejected as stale. An identical duplicate fragment is ignored without extending the deadline. An authenticated fragment with inconsistent layout or conflicting bytes at an already received index aborts and retires the active message.

A local absolute deadline starts on the first accepted fragment. Neither duplicates nor progress extend it. The caller provides monotonic milliseconds and a nonzero timeout; the reference rejects reversed time and arithmetic overflow. The caller MUST drive expiration even when no packets arrive. Expired and conflicted identifiers remain retired. A complete message becomes visible only after all indexed fragments have been authenticated and assembled; its identifier is immediately retired. The buffer remains borrowed until the next receive/expiration operation or drop, which clears retained plaintext. The reference clears occupied storage on abandonment and temporary fragment plaintext after use. This does not guarantee erasure of application copies or library-internal key state.

The 64-record [Authenticated Datagram Sessions](#authenticated-datagram-sessions) replay window still applies: an extensively delayed fragment may be rejected before reassembly and require fresh record encryption by the sender. The 256-fragment bitmap does not enlarge the cryptographic replay window.

The bounded single-message design avoids concurrent incomplete allocations but permits an authenticated peer to occupy its slot until expiry. Admission limits and per-peer buffer and timeout selection remain local policy. No cross-association deduplication or multiplexed reassembly is implemented.

### 5. UDP adapter

The optional `im-link/udp` host feature provides `UdpMessageLink` over an exclusively owned connected socket. It uses the same fixed-length handshake delivery and MTU bounds as [Authenticated Datagram Sessions](#authenticated-datagram-sessions) but binds the configured [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation) profile into the authenticated transcript. The host clock supplies monotonic elapsed milliseconds.

The adapter sends all fragments sequentially within a caller-specified operation deadline. Its receive operation consumes one UDP record and reports pending, duplicate or complete state. A send result identifies the local message, not remote delivery. Packet loss may leave the receiver incomplete until its deadline; starting another message before the previous one completes or expires may cause a busy rejection. No automatic retry or acknowledgment is provided. The low-level outbound object permits explicit fragment resealing, not a complete reliable transport.

The host implementation has bounded temporary packet and plaintext buffers. Its stack requirements differ from a bare-metal adapter, which can use application-owned smaller scratch buffers and platform-specific I/O.

### 6. Validation and limitations

Tests cover exact encoding, malformed and oversized records, fragment count and index boundaries, reversed arrival order across all bitmap words, duplicates, conflicting data, absolute deadlines, retired identifiers, capacity checks, authenticated profile separation, forged records and retransmission with fresh encryption. A loopback integration test transfers a 1000-octet message in seven fragments through two controlled UDP relays using a 200-octet record MTU.

No RF hardware, range, throughput, radio interoperability or congestion behavior has been validated. The separate [Bounded Reliable Message Delivery](#bounded-reliable-message-delivery) profile provides bounded reliable message delivery. Reliable handshake delivery, concurrent multipath reassembly and store-and-forward remain separate work. The cryptography remains classical and has not been independently audited.


## Bounded Reliable Message Delivery


- **Reference implementation:** `crates/im-session/src/fragment/reliable.rs`, `crates/im-link/src/udp.rs`

### 1. Scope

This experimental profile adds selective repeat, authenticated cumulative and selective acknowledgments, pacing and bounded retry deadlines to [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation) fragmented messages. It supports one concurrent outbound and one inbound message per association. It does not specify streams, application persistence, congestion adaptation, multi-association delivery or automatic reconnection.

The Noise suite, identity proof construction, handshake messages, record format and record replay window remain those of [Authenticated Datagram Sessions](#authenticated-datagram-sessions). The profile uses a distinct prologue prefix `IndieMesh/IM-0011/v1` and proof prefix `IndieMesh/IM-0011/v1/static-key:`. Both peers MUST select this profile before the handshake. [Authenticated Datagram Sessions](#authenticated-datagram-sessions) and [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation) sessions MUST NOT be used for reliable messages. No automatic fallback is implemented.

### 2. Record types

Data records carry the exact [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation) fragment plaintext, including the marker `49 01`. Acknowledgment records have marker `49 02` and the following fixed layout. All multibyte integers are unsigned big-endian.

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 2 | Acknowledgment marker (49 02) |
| 2 | 8 | Message identifier |
| 10 | 2 | Total message length |
| 12 | 2 | Chunk size |
| 14 | 2 | Cumulative base |
| 16 | 2 | Selective bitmap |

The identifier and layout refer to a message sent by the peer in the opposite direction. They MUST satisfy [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation)'s layout constraints. The base is the first missing fragment index, or the fragment count if the complete message has been received. All indices below it are acknowledged. Bit position j of the unsigned bitmap acknowledges fragment index base + j. Bit zero MUST be zero. Bits beyond the fragment count MUST be zero. A complete acknowledgment has base equal to fragment count and bitmap zero.

The acknowledgment plaintext is 18 octets, or 42 octets with the [Authenticated Datagram Sessions](#authenticated-datagram-sessions) sequence and AEAD tag. Data overhead remains 40 octets per fragment. The record MTU MUST be 42 through 4096 octets. Outer transport headers are not included. The initial handshake still requires delivery of intact messages up to 160 octets.

### 3. Sender

An outbound message is copied into a caller-provided bounded buffer. [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation) message identifiers are increasing and nonzero. The source remains immutable during transmission. Local policy selects an outstanding window from 1 through 16 fragments, a positive minimum emission interval, a retry interval at least as long as that interval, a send timeout greater than the retry interval, and 1 through 16 attempts per fragment including its initial emission.

Initial emissions use increasing fragment indices. Each emitted fragment occupies a bounded ring slot until cumulatively or selectively acknowledged. The sender MUST NOT emit a new index beyond its first unacknowledged index plus the configured window minus one. Unacknowledged fragments may be re-encrypted and emitted after their retry deadline. Every emission uses a fresh [Authenticated Datagram Sessions](#authenticated-datagram-sessions) record sequence. Failed local I/O after emission does not reclaim a record sequence or retry attempt.

Acknowledgments MUST first pass record authentication, replay protection, exact format checks and layout validation. Acknowledgments for an unsent index or future identifier MUST be rejected without changing outbound progress. A valid acknowledgment can only add to acknowledged progress; reordered acknowledgments cannot revoke it. An acknowledgment for an older identifier is ignored. Receipt of a valid complete acknowledgment after every fragment has been emitted marks the local transfer delivered.

The sender MUST stop when the absolute send deadline is reached or an unacknowledged fragment reaches its retry limit and is due again. The reference reports a failed transfer, clears the source buffer and prevents another outbound message on that association. A fresh authenticated association is required before starting another message after failure. Fatal session errors, including exhausted record sequences, require a new association. A failed transfer does not prove that the remote message was not delivered.

### 4. Receiver

The receiver authenticates the data record before using any fragment metadata. It follows [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation)'s bounded single-message reassembly including capacity, absolute expiration, conflict and retirement rules.

After accepting a fragment, the receiver derives a cumulative base and selective bitmap from its received-fragment state. It retains one pending acknowledgment; newer progress for the active message replaces older progress. Expiry or conflict discards pending partial acknowledgments. Acknowledgments are encrypted as separate records and do not themselves elicit acknowledgments.

When all fragments arrive, the receiver exposes the completed message once and caches its completed identifier and layout for the life of the association or until a newer message completes. A later authenticated fragment with the same completed layout causes another complete acknowledgment, without returning the application message again. A conflicting layout for that identifier is rejected. The receiver does not retain completed message bytes for comparison after the application releases the borrowed result. This rule allows recovery from lost final acknowledgments without repeat delivery within the association.

A complete acknowledgment confirms protocol reassembly, not application processing, durable storage, transaction acceptance or application-level success. Exactly-once delivery across independently established sessions, crashes or restarts is not provided. Applications requiring that property need their own stable message identifiers and durable deduplication.

### 5. Timing and resource bounds

The portable reference uses caller-provided monotonic milliseconds and separate send and receive buffers of 1 through 65535 octets each. It uses a fixed 16-slot send window, a fixed 256-bit reassembly bitmap and one pending acknowledgment. Message traffic does not allocate memory dynamically in this layer. Buffers can be smaller on IndieMesh Lite. Occupied send storage is cleared on delivery, failure or drop; receive storage follows [Bounded Authenticated Fragmentation](#bounded-authenticated-fragmentation).

The caller MUST drive `poll` and `tick` even during periods without incoming traffic. One poll emits at most one record and observes the configured minimum interval. Pending acknowledgments take priority over data. Timers do not extend on fragment progress or duplicate receipt. Local timeouts and retry limits must be chosen for actual path latency, capacity and reassembly budgets. A fixed interval and bounded window are not a complete congestion-control algorithm. Adapters MUST additionally enforce applicable airtime budgets and network rate limits.

The optional UDP host adapter exposes a poll-driven association on a connected socket using a platform monotonic clock. A receive operation consumes one UDP record. Socket I/O timeout and message deadline are distinct. Applications must interleave nonblocking or short bounded receive waits with polls. The existing UDP handshake requires an MTU of at least 160 octets and still has no handshake retransmission.

### 6. Validation and limits

Tests cover selective retransmission, loss of a final acknowledgment, no repeat delivery after completion, invalid or forged acknowledgments, receiver expiration, retry exhaustion, pacing, profile separation and simultaneous bidirectional transfers across the full fragment bitmap and repeated send-slot reuse. A real UDP loopback test deliberately drops one data record and one complete acknowledgment and verifies eventual single delivery.

The reference provides bounded transport recovery for an already established session. It does not implement keepalive, automatic connection recovery, reliable handshake delivery, path migration, RTT estimation, adaptive congestion control or concurrent multipath scheduling. Radio operation, range, throughput, interoperability, and independent security audit remain outstanding. The profile is not post-quantum secure.

Host responder admission is additionally specified in [Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits). This does not constitute a public listener or address validation protocol.


## Reliable transport over datagram links


Status: first implementation in `im-link` (`udp::transport`, `udp::stream`), used by `im-app`.

### 1. Purpose

IndieMesh is a general data network for programs and applications, not a chat system. Applications open channels ([Application Interface](applications.md#application-interface)) and expect ordered, reliable delivery with bounded memory, also over UDP, radio and any other datagram path where no operating system transport exists. TCP is not available there, and tunnelling TCP over such a path would bring its own handshake, its own addressing and no integration with the open handshake of [Open Link Handshake Profile](#open-link-handshake-profile).

This document specifies a small reliable transport that runs inside an authenticated datagram session ([Authenticated Datagram Sessions](#authenticated-datagram-sessions)). It provides what the channel layer needs from a link: ordered, exactly once delivery of whole records, backpressure, loss recovery, congestion control, liveness and an orderly end.

### 2. Layering

```
channel frames ([Application Interface](applications.md#application-interface))         one frame = one link record
record fragmentation             records larger than one datagram
reliable transport (this)        sequence numbers, acknowledgements, windows
authenticated datagram session   one encrypted record per datagram, replay window
UDP or another datagram path
```

The session below is unchanged. Every packet of this transport is the plaintext of one session record, so it is encrypted and authenticated, and a packet the session rejects never reaches the transport. A retransmission is sealed again and carries a new session sequence number.

### 3. Packets

All integers are big endian. The first octet is the type.

| Type | Value | Body | Meaning |
|------|-------|------|---------|
| DATA | 1 | sequence (4), payload | One record of the transport |
| ACK | 2 | next expected (4), window (2), selective bitmap (32) | Cumulative and selective acknowledgement |
| PING | 3 | none | Liveness probe, answered with an ACK |
| CLOSE | 4 | none | The sender has nothing more to send |

A DATA payload is at most `mtu - session overhead - 5` octets. The bitmap marks received records `next + 1 + i` for bit `i`, so at most 256 records ahead of the cumulative point are acknowledged selectively. Any other length or type is malformed and dropped without a reply.

### 4. Reliability

The sender numbers records with 32 bit sequence numbers starting at 0 and keeps each until acknowledged. The link ends before the numbers wrap.

- **Acknowledgement.** The receiver sends one ACK after each batch of arrived packets, also for duplicates and records ahead of a gap.
- **Retransmission timer.** The retransmission timeout follows RFC 6298: smoothed round trip time and variance from records that were sent once, initial 500 ms, minimum 100 ms, maximum 5 s, doubled on each expiry. On expiry every unacknowledged record that was not selectively acknowledged is marked lost.
- **Fast retransmission.** A record is marked lost when three records after it were selectively acknowledged. This counts once per record and halves the congestion window once per window of data.
- **Delivery.** The receiver delivers records in order. Records ahead of a gap wait in a buffer of at most 256 records (the configured window, 64 by default). Duplicates are discarded and acknowledged again.

### 5. Congestion and flow control

The sender limits records in flight to the smallest of the congestion window, the window the peer advertised and the configured window (at most 256, default 64).

- **Congestion window.** It starts at 4 records. It grows by one per acknowledged record below the threshold and by one per window above it. A retransmission timeout sets the threshold to half the records in flight (at least 2) and the window to 1. A fast retransmission halves the window.
- **Receiver window.** The advertised window is the smaller of the configured window (default 64) and the free space of the delivery queue (128 records). A receiver that stops reading closes the window. The sender then queues at most 128 records and `send` reports `WouldBlock`. With a window of zero the sender probes with PING at the retransmission interval.
- **Channel credit** ([Application Interface](applications.md#application-interface)) is independent and limits what one channel may hold. A transport window protects the link, channel credit protects the application.

### 6. Liveness and the end

- A node that sent nothing for 5 s sends PING. A node that received nothing for 30 s declares the link dead. After more than 8 consecutive retransmission timeouts without progress the link is dead as well.
- A dead link reports `Closed` and its owner removes the peer.
- An orderly end: after everything queued was acknowledged the node sends CLOSE, three times because CLOSE is not acknowledged. The peer delivers the remaining records and then reports `Closed`. A lost CLOSE is covered by the idle timeout.

### 7. Records larger than a datagram

Link records may reach the session maximum (about 4 KiB) and are split by the link. Each transport record starts with one octet: 1 means more fragments follow, 0 means this is the last. The transport delivers in order and exactly once, so reassembly needs no further state than the partial record. A record is queued whole or not at all, so a failed `send` never leaves half a record in the stream. A partial record above the maximum, an empty fragment or an unknown flag ends the link.

### 8. Bounds

| What | Bound |
|------|-------|
| Records queued or in flight | 128 |
| Records buffered ahead of a gap | window, at most 256 (default 64) |
| Delivered records not yet read | 128 plus 16 reassembled records |
| Retransmissions per timeout | congestion window |
| ACKs | one per batch of arrived packets |
| Packets sent without new data | one ACK per batch of arrived packets, one PING per idle interval or probe interval |

The datagram session rejects packets that do not authenticate before they reach the transport, and unauthenticated senders never get an ACK. An authenticated peer gets at most one ACK per batch of packets it sent, so it cannot make this node produce more packets than it receives.

### 9. Open handshake

`UdpStreamLink::initiate_open` and `accept_open` run the open handshake ([Open Link Handshake Profile](#open-link-handshake-profile), raw datagram mode) with Retry address validation, retransmission and proof repetition, and then start the transport. The minimum datagram size is 576 octets. `Node::connect_udp` and `accept_udp` use this link, so every channel mode works over UDP. `connect_udp_datagrams` keeps a link without this transport for applications that prefer loss over delay.

### 10. Implementation status

Done: the state machine without I/O (`udp::transport`), tested against a simulated path with loss, duplication and reordering (loss up to 30 percent, delay jitter, several seeds), both directions at once, a slow reader, a silent peer, keepalives, orderly end and malformed packets; the link over sockets (`udp::stream`) with the open handshake, tested over a relay that drops datagrams at random; integration in `im-app` with streams of several megabytes, messages and datagrams.

Not done:

- Pacing and a rate estimate are done (`Config::pacing`, on by default): data packets are spaced by the smoothed round trip time divided by the window, twice as fast while the window still grows, and the first window before a round trip time is known goes out at once. The clock has millisecond resolution, so pacing has no effect when the round trip time in milliseconds is below the window size. `Transport::delivery_rate` reports the smoothed rate of acknowledged data in octets per second and `rtt` the smoothed round trip time; neither steers the window. The selective acknowledgement field is 256 bits wide, so the window can be raised to 256 records (`Config::window`; the default stays 64): on a 200 ms path without loss that finishes a 3000 record transfer in about half the time. Loss detection tolerates reordering: a packet is called lost only after three later packets were acknowledged and it has been out for the smoothed round trip time plus a quarter of it, and the retransmission timeout is at least a quarter of the round trip time above it, so jitter of up to a quarter of the round trip time does not collapse the window (a 3000 record transfer over a 200 ms path with 20 ms jitter finishes in the time of a path without it). The transport is a baseline, not a tuned protocol.
- Delayed acknowledgement and acknowledgement of ranges beyond 256 records.
- Path MTU discovery. The caller sets the datagram size.
- Stream multiplexing below channels with independent loss recovery. All channels of a link share one ordered stream, so a lost packet delays every channel of that link (head of line blocking). Applications that cannot accept this use datagram links or several links.
- Done: `UdpListener` serves many initiators on one socket with this transport when `Config::reliable` is set. Each session is a `RecordStream`; `Event::Record` delivers whole records, `send_record` and `has_room` send with the peer's window, retransmission runs inside `poll` (call it at least every 100 ms), and a dead or closed stream ends with `Event::Expired`. A listener is either datagram or reliable, not both. The listener does not own the identity: `poll` takes it as a parameter, so a node can share its key. `Node::serve_udp` in `im-app` runs a reliable listener and turns each session into a peer; unread records stay in the transport (at most `max_records_per_poll` are taken per session and poll), so a slow application closes the window of the sender. Records are limited as in section 6. The routed and the connected socket variants are unchanged.
- Multi-hop delivery. The transport runs between two neighbours; end-to-end sessions across relays are part of [Routing Design](routing.md#routing-design).
- Measurements on real networks and on embedded targets. The transport allocates, so a `no_std` build without an allocator needs a fixed-size variant.


## Host Handshake Admission and Ordered Record Limits


- **Reference implementation:** `crates/im-link/src/admission.rs`, `crates/im-session`

### 2. Host admission policy

Every host responder entry point now requires a shared `Admission` reference. This includes classical TCP, raw UDP, fragmented UDP, reliable UDP and hybrid TLS. The caller must reuse one admission instance across inbound associations of the same node, not create one per accepted connection. The Android reference shares a process-wide instance across its receive calls. This is a local policy, not a wire-format change.

The admission gate is acquired before the responder starts its cryptographic handshake. It identifies sources by the connected socket's remote IP address, not by an unauthenticated peer identity or source port. IPv4-mapped IPv6 addresses are normalized to IPv4. Both failed and successful admitted attempts consume the rate budget. An RAII permit retains the concurrent-handshake slot across the entire responder call and releases it on return, including errors. No mutex is held during network I/O or cryptographic work.

| Default local policy | Limit |
| --- | --- |
| Concurrent inbound handshakes | 8 |
| Global admitted attempts per window | 32 |
| Admitted attempts per source IP per window | 8 |
| Fixed monotonic window | 10 seconds |
| Maximum responder handshake I/O budget | 10 seconds |
| Tracked source addresses per window | 64 |

All limits except fixed table capacity are configurable through `Config`. Invalid zero limits are rejected. Exhausted budget or source capacity rejects new admissions until capacity becomes available or the next window begins. Active permits survive a window reset. The caller's handshake timeout is capped by the policy. There are no background threads, dynamic per-source allocations, or token issuance.

These defaults are engineering choices, not measured optimum values. A fixed window can permit bursts around its boundary. Distinct nodes behind a relay or NAT may share one source quota. IP addresses are not stable identities or proof of authorization. An adversary can still exhaust shared budgets, and admission limits do not bound already authenticated links or OS-level listeners. They bound admitted attempts, not all packets, and are not a hard CPU execution deadline. Services must additionally restrict listener exposure, validate configuration, bound established associations, and avoid unbounded task creation.

### 3. UDP amplification and future transport profiles

This policy reduces total admitted responder work but does not remove the 5:1 initial Noise payload amplification. The classical UDP adapter is restricted to explicitly configured, connected sockets, not an unrestricted public UDP responder. Before public UDP ingress or native-radio pre-authentication is enabled, a separate reviewed profile must enforce address or link reachability validation and a pre-validation transmit budget. QUIC (RFC 9000 section 8) and DTLS 1.3 (RFC 9147) provide established design references. Do not copy their wire fields into Noise without a protocol review.

### 4. Ordered Noise record budget

After confirmation each direction permits at most 2^20 successful application records, including empty records. The confirmation itself is outside the application budget. Counters do not change the wire format or replace the implicit Noise nonces. Attempting to seal or open another record in an exhausted direction returns `SequenceExhausted` and destroys the ordered transport state for both directions. The TCP adapter closes the underlying socket on the error. A new fully authenticated association is required before further delivery; no nonce reset or unilateral rekey is permitted.

The opt-in ordered host lifecycle in a removed design adds poll-driven make-before-break replacement and wall-clock session age policy. Application deduplication across associations, coordinated rekeying and a common lifecycle across all transports remain unimplemented. The new record limit does not fix those issues. The TLS profile delegates TLS record protection to OpenSSL and is not modified by the ordered Noise budget.

## Host Handshake Input and Idle Link Handling



### 1. Datagram handshake inputs

The connected UDP socket filters by the configured source address and port. The adapter discards incorrectly sized handshake packets and continues waiting under the original absolute deadline. Oversized packets must not be interpreted as valid truncated flights.

For subsequent Noise handshake flights, the reference can retry a rejected input only when the underlying Snow 0.10.3 read operation has restored its handshake state (decryption, DH or input error), or when a stateless confirmation fails authentication. The existing consuming API remains available. A decrypted but invalid identity proof is fatal, as are unexpected local failures or errors after the state has advanced. The implementation must not reset or clone a live cryptographic state or reuse an encryption nonce.

The local adapter permits up to four initial correctly sized candidates before a response, retrying only an invalid initial DH input with fresh state. Each later flight permits up to 32 correctly sized candidates. Exhaustion returns HandshakeBudget. These bounds constrain cryptographic work per admitted attempt; wrong-sized datagrams remain subject to the deadline. The [Host Handshake Admission and Ordered Record Limits](#host-handshake-admission-and-ordered-record-limits) shared admission policy still applies. These are local limits, not new wire fields. Local MTU, reassembly timeout, reliability parameters and buffer capacities are validated before initiating a handshake or charging responder admission. Invalid local settings must not generate network traffic.

A structurally valid but unauthenticated first flight cannot be distinguished from an intended initiator. The initial 32-to-160-octet response amplification remains, and source-address filtering is not return-routability validation. Lost legitimate flights are not retransmitted automatically. A new attempt uses fresh handshake state; a future retry design needs explicit duplicate handling and amplification limits.

### 2. Ordered TCP receive

A receive timeout with zero record bytes consumed preserves the authenticated association, the pool entry and the managed association if its hard lifetime has not expired. A timeout after partial header or ciphertext consumption, invalid framing, failed authentication or other I/O error closes both directions. The application must disregard the output on error. No automatic replay is introduced.

TCP_NODELAY is set on the reference TCP and host TLS sockets. TLS receive timeouts remain fatal because zero application plaintext does not establish that no TLS ciphertext was consumed.
