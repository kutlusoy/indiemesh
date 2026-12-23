# Identity, addresses, trust and backup

Who a node is, how it is named, whom it trusts and how a lost key is recovered.

Contents: [Peer Identity Profile](#peer-identity-profile); [Address Format](#address-format); [Peer Trust Model](#peer-trust-model); [Identity Backup and Recovery](#identity-backup-and-recovery)


## Peer Identity Profile


- **Reference implementation:** `crates/im-core/src/identity.rs`

### 1. Scope

The initial experimental identity profile uses Ed25519 as specified in RFC 8032 and the canonical binary Ed25519 peer identifier defined by libp2p. It does not implement libp2p transports or its complete peer identifier parser.

Identity is independent of hardware addresses, network interfaces, relay paths and transport sessions. Reusing the same key preserves the peer identifier across restarts. A different key produces a different identifier. The identifier is public; possession of its bytes is not proof of identity.

This profile is not post-quantum secure. Additional identity algorithms and authenticated key migration require separate reviewed profiles. No silent downgrade to this profile is permitted.

### 2. Binary peer identifier

The canonical encoding is 38 octets.

| Element | Value |
| --- | --- |
| Multihash identity codec | `00` |
| Digest length | `24` |
| Protobuf key type field | `08 01` |
| Protobuf key data tag and length | `12 20` |
| Ed25519 public key | 32 octets |

The digest is the serialized public key, not a cryptographic hash. The parser accepts exactly this canonical fixed-size binary subset. Other libp2p key types, alternate protobuf encodings and textual Peer IDs are outside this implementation.

The public key MUST have a canonical point encoding, be non-weak and belong to the prime-order subgroup. Malformed or unsupported identifiers MUST be rejected without allocating session state. The adapter MUST bound the rate and volume of discovery input before expensive curve operations.

### 3. Key custody

The platform MUST obtain the 32-octet seed from a trusted cryptographically secure random source. It MUST NOT derive the key from a MAC address, IMEI, serial number, clock or user-selected identifier. The platform is responsible for protected storage, entropy availability, seed lifetime and clearing temporary copies. The reference core imports an existing seed; it does not supply an entropy source or a persistent keystore.

The reference implementation uses `ed25519-dalek` with default features disabled and its zeroization feature enabled. This does not guarantee that all platform memory, compiler-generated copies or external seed storage are erased. Private keys MUST NOT be included in discovery messages or relay state.

### 4. Authentication boundary

Ed25519 signatures are 64 octets. Verification uses the intended peer's identifier and the library's strict verification API. Identity mismatch, malformed signatures and modified messages MUST fail. The reference signing and verification primitives are not a complete authentication protocol.

The distinct experimental a removed design hybrid identity is not interchangeable with this classical identifier. The initial ordered session profile is specified in [Authenticated Ordered Sessions](links.md#authenticated-ordered-sessions). Session protocols MUST bind a fresh session transcript to both endpoint identities, the roles, the selected protocol version and the negotiated security profile. Authenticating an arbitrary message does not establish a fresh session. The implementation MUST NOT reuse an old signature as a reachability proof or as evidence of a current session.

An identity learned from an untrusted source MUST NOT automatically become a trusted identity. Identity continuity requires an authenticated trust mechanism.

A libp2p-style identifier includes the public key and is linkable if broadcast. The future discovery and session protocols MUST distinguish public discovery from identity disclosure inside an authenticated encrypted session. No anonymity or traffic-analysis resistance is provided by this profile.

### 5. Reference implementation and validation

- No custom elliptic curve arithmetic or signature construction.
- The core remains `no_std`; the identity profile uses a locked dependency graph.
- RFC 8032 signing and verification vector and libp2p public key encoding vector.
- Strict length and prefix validation; weak and noncanonical key rejection.
- Repeatable identity derivation from the same seed and negative signature tests.

The full dependency graph requires recurring advisory review. The initial evaluation checked the published fixes for RUSTSEC-2022-0093 and RUSTSEC-2024-0344 against the selected versions. This is not a full dependency audit or a security certification.

### 6. References

- RFC 8032: https://www.rfc-editor.org/rfc/rfc8032.html
- libp2p Peer IDs: https://github.com/libp2p/specs/blob/master/peer-ids/peer-ids.md
- ed25519-dalek 2.2.0: https://docs.rs/ed25519-dalek/2.2.0/
- RUSTSEC-2022-0093: https://rustsec.org/advisories/RUSTSEC-2022-0093.html
- RUSTSEC-2024-0344: https://rustsec.org/advisories/RUSTSEC-2024-0344.html


## Address Format


- **Reference implementation:** `crates/im-core/src/address.rs`


### 1. Scope and goals

This document defines the textual address of an identity and of a service on it, as it appears in links, QR codes, configuration, proxies and application code. It replaces the contact format sketched in [Application Interface](applications.md#application-interface) section 2.

Goals, in order of priority:

1. **No authority.** An address is a function of a public key. Creating, owning and using one needs no registration, server, registry or name system, so nobody can withhold, seize or revoke it ([Open Network Principles](architecture.md#open-network-principles)).
2. **Self-certifying.** Whoever holds the private key is the owner, and the address proves which key to expect. A forged address for a given key does not exist.
3. **One DNS label.** The text fits a single 63 character label, so existing software that expects host names (URLs, proxies, TLS server names, configuration files) can carry it.
4. **Algorithm agility.** A version octet allows other key types, including post-quantum identities, without breaking the format.
5. **Typing safety.** A checksum catches transcription errors; the text is case-insensitive and uses an alphabet without ambiguous digits.

### 2. Binary form

An address is 35 octets:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 32 | Payload |
| 32 | 2 | Checksum: the first two octets of SHA-256 over the ASCII label `IndieMesh/IM-0038/v1/address:`, the version octet and the payload |
| 34 | 1 | Version |

Versions:

| Version | Payload | Status |
| --- | --- | --- |
| 1 | The 32 octet Ed25519 public key of [Peer Identity Profile](#peer-identity-profile) | Defined and implemented |

A parser MUST reject unknown versions after checking the checksum, and MUST reject a version 1 payload that is not a valid Ed25519 identity ([Peer Identity Profile](#peer-identity-profile) section 2: canonical, not weak, prime-order subgroup). An address maps one to one to the 38 octet peer identifier of [Peer Identity Profile](#peer-identity-profile) for version 1; the peer identifier is the binary form used in sessions, the address is the text form for people and files.

### 3. Text form

The address text is the unpadded RFC 4648 base32 encoding of the 35 octets, lowercase. 35 octets are 280 bits, so the text is exactly 56 characters with no padding or unused bits, and decoding is unambiguous. The alphabet is `a` to `z` and `2` to `7`.

- Parsers MUST accept uppercase and MUST produce lowercase.
- Parsers MUST reject any other character, including `0`, `1`, `8`, `9`, `=`, spaces and separators, and MUST reject any length other than 56.
- A display form MAY group the text in blocks of four characters for reading. Grouping characters are removed before parsing and never stored.

Example (Ed25519 identity with seed `01` repeated 32 times):

```
rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib
```

### 4. Host form

For software that expects a host name, the address is written with the suffix `.indie`:

```
<address>.indie
<service>.<address>.indie
```

- `<service>` is an optional label that names the application service ([Application Interface](applications.md#application-interface) section 2), for example `chat-1.<address>.indie`. It consists of 1 to 63 lowercase letters, digits and hyphens, and does not begin or end with a hyphen. The service identifier on the wire is the hash defined in [Application Interface](applications.md#application-interface); the label is only the readable name that is hashed.
- The suffix is matched without regard to case. A trailing dot is accepted.
- At most one service label is allowed. Parsers MUST reject other extra labels.
- A host in this form never denotes a DNS name. See section 6.

The URI form `indiemesh:<address>` is the portable link for contacts (QR codes, messages). It carries an address with no service and no suffix. Applications convert between the forms; they MUST NOT guess a missing part.

### 5. Meaning of the suffix and what it does not promise

The suffix `.indie` marks the namespace of self-authenticating mesh addresses. It makes no claim of anonymity. In the current design relays see source and destination identifiers and traffic volume ([Routing Design](routing.md#routing-design) section 6), and an open handshake reveals the identities to the peer ([Open Link Handshake Profile](links.md#open-link-handshake-profile)). An address is a stable pseudonym that anyone who knows it can contact and observe.

Consequences:

- User interfaces and documentation MUST NOT describe a `.indie` address as anonymous unless the connection runs over an anonymity layer, which is a separate, later design. Describing it as pseudonymous or self-authenticating is accurate.
- An address that should not be linkable to other activity needs its own key: use an application identity ([Application Interface](applications.md#application-interface) section 2) that shares nothing with the node identity or other identities.
- The suffix is a constant of this format. If the project later adds a second suffix (for example one reserved for addresses of an anonymity layer, such as `.anon`), the format of the 56 characters does not change.

### 6. Resolution without DNS

Resolution of an address is local and needs no query to any server:

- The address itself contains the key. The only resolution that remains is finding a path to the destination, which is the job of routing ([Routing Design](routing.md#routing-design)).
- `.indie` is not a registered top-level domain. Names under it MUST NOT be sent to the DNS. A node that offers a proxy or a local resolver MUST answer `.indie` names itself and MUST fail them if it cannot, never forward them. Applications that resolve names themselves, outside the proxy, would leak the query; the SOCKS5 and virtual interface bindings of [Application Interface](applications.md#application-interface) exist to avoid that.
- Virtual interface mapping (IM-0032 phase 5): a local resolver MAY return a unique-local IPv6 address derived from the destination identifier of [Routing Design](routing.md#routing-design) for each `.indie` name, with a local table to resolve collisions, so that unmodified programs can open sockets.
- Reaching ordinary internet names is a separate service through a chosen gateway and never involves this format.

This design has no registry, no certificate authority and no domain registrar, so a centralized party has nothing to block, seize or redirect. Others can still block traffic on the physical layer or pressure individual operators; see [Open Network Principles](architecture.md#open-network-principles) section 3.

### 7. Security considerations

- **Impersonation by look-alikes.** An attacker can search for keys whose address begins or ends like a target (vanity generation). A short prefix is cheap to match, the full text is not. Software MUST show the full address where a user decides to trust it, SHOULD show it grouped, and SHOULD compare against an address the user already has instead of asking users to compare a few characters. Local petnames (names a user assigns to an address) are an application matter and are never sent over the network.
- **Typing and transcription errors.** The two octet checksum detects random errors with probability about 1 in 65 000 of being missed. It is no protection against deliberate substitution, which needs the point above.
- **Key loss is cheap by design.** Losing or abandoning a key is not a disaster: generate a new key and continue, without registration or approval. The old address stops working and the trust others placed in it does not carry over. Nobody can prove that a new key belongs to the same person; contacts re-establish trust out of band. A holder who still has the old key MAY announce a successor in advance with a statement signed by the old key (not defined yet). Applications keep values, ownership and long-lived state under their own keys so that the network identity never carries them, and use separate identities per application to limit what a loss or compromise affects. Backup of the seed is the user's choice and MUST be possible on every platform with one portable format (a recovery phrase and a password-protected export file), specified in [Identity Backup and Recovery](#identity-backup-and-recovery); it needs no server or account. The format has no revocation or rotation of its own ([Peer Trust Model](#peer-trust-model) self-revocation covers only the revocation of trust).
- **Quantum-capable adversaries.** Version 1 relies on Ed25519. A post-quantum identity would need a new address version and its own review.
- **Privacy.** An address is a persistent identifier. Reusing one across contexts links them; use separate identities where this matters.
- **Parser robustness.** Inputs from links and QR codes are untrusted; the parser is bounded, allocates nothing and rejects early.

### 8. Test vectors and tests

The implementation carries the vector of section 3, round trips for several identities, a check that every single character substitution fails, and rejection tests for length, alphabet, version, checksum, weak keys, host suffix and service labels. The vector was checked independently by decoding the text, recomputing the checksum with a separate implementation and comparing the version octet.

Still to be added: a fuzz target for `Address::decode` and `parse_host`, and a published vector file for other implementations.

### 9. Open decisions

1. The suffix. `.indie` follows the project name and promises nothing it does not provide. `.anon` was considered and rejected for the base format because it suggests anonymity (section 5); it stays available for addresses of a later anonymity layer. Whether `.indie` is delegated in the public DNS root has not been checked; this matters only for accidental leaks, which section 6 forbids regardless of the suffix.
2. Whether the text form should carry a human-friendly separator for display only (section 3) in the base format or only in user interfaces.
3. The derivation of the unique-local IPv6 mapping and its collision handling.
4. Whether to define a signed key migration statement now.


## Peer Trust Model


- **Reference implementation:** `crates/im-core/src/trust.rs`


### 1. Scope

This document defines how an identity becomes known and optionally trusted. It covers the local trust decision, out-of-band exchange, limited introductions and revocation. The public network is open ([Open Network Principles](architecture.md#open-network-principles)): trust described here never gates participation. It raises priority, selects preferred peers and, in closed private deployments, defines who is admitted.

### 2. Principles

- Trust is a local, explicit decision about one identity. Discovery announcements, network position, signal strength, relays and successful transport connections MUST NOT create trust.
- Identity trust and authorization are separate. Being trusted for sessions does not permit relaying for the peer, using it as a gateway or accepting its introductions. Each capability is granted per identity.
- First contact with an unknown identity is normal in an open network. A platform MAY pin an identity after first contact; this shows only that the same key reappears, not who holds it, and MUST NOT be presented as verification.
- Trust is a preference, not a gate. In the public network it raises priority and quotas and selects preferred forwarders and gateways. Only closed deployments use it to restrict admission.
- Trust never widens by inference. Introduced peers receive session rights only and cannot introduce others.
- Trust data is bounded. The table has a fixed capacity and rejects new entries when full; it never evicts a user decision silently.

### 3. Trust levels

| Level | Meaning | Capabilities |
| --- | --- | --- |
| Verified | The user confirmed the identity through an out-of-band exchange or provisioning | Any subset granted by the user |
| Introduced | A verified peer holding the introduce capability vouched for it | Message only, expires, never transitive |
| Blocked | Refused | None. The entry is retained so that rediscovery cannot silently re-add the identity |

Capabilities: message (open and accept sessions), relay (use the peer as forwarder), gateway (use the peer as internet gateway) and introduce (accept introductions signed by the peer). Unknown capability bits MUST be rejected when decoding.

### 4. Out-of-band exchange

An invitation is a 115 octet card: ASCII `IMI1`, the canonical 38 octet peer identifier ([Peer Identity Profile](#peer-identity-profile)), one octet of offered capabilities, an 8 octet big-endian expiry (zero means none) and an Ed25519 signature by the identity over the domain string `IndieMesh/IM-0033/v1/invitation:` followed by the preceding fields. The offered capabilities describe what the owner intends to provide and are informational for the receiver.

The signature proves that the card was made by the holder of the key. It does not prove that the card reached the user unmodified; an attacker who replaces the card with their own valid card cannot be detected cryptographically. The user MUST therefore obtain the card through a channel they control (a QR code shown in person, NFC contact, a typed fingerprint compared over a trusted channel) and the platform SHOULD display the identity fingerprint for comparison. The expiry uses a caller-supplied clock; an endpoint without a trusted clock MUST reject cards that carry an expiry.

Trust is directional. Each endpoint pins the other: both devices exchange cards before either accepts sessions from the other. A device MUST NOT add a trusted identity without a user action, and the card contents MUST be shown before the decision.

### 5. Introductions

An introduction is a 153 octet statement signed by the introducer: ASCII `IMN1`, the introducer identifier, the introduced identifier, offered capabilities, an expiry and the signature over `IndieMesh/IM-0033/v1/introduction:` followed by the preceding fields.

A receiver accepts an introduction only if it is unexpired, the introducer is currently Verified and holds the introduce capability, the introduced identity is neither the local identity nor Blocked, and the statement offers the message capability. The resulting entry is Introduced with the message capability only, bound to the introducer. A Verified entry is never replaced by an introduction. Removing or blocking the introducer removes every entry it introduced. Introductions are bearer statements; replaying one after the user removed an introduced entry re-adds it, so the user MUST use block to keep an identity out.

### 6. Revocation

A revocation is a 106 octet self-signed statement: ASCII `IMR1`, the identifier and a signature over `IndieMesh/IM-0033/v1/revocation:` followed by the preceding fields. Only the key holder can create it, so a valid revocation can at most deny service to an identity whose owner asked for exactly that. A receiver blocks a known identity on a valid revocation and ignores revocations for unknown identities so that they cannot fill the table.

Replacement of a compromised or rotated key requires a new identity and a new out-of-band exchange. This version defines no automatic succession. An old key cannot vouch for a new one, because an attacker holding a compromised key could do the same.

### 7. Use by other layers

- Discovery provides the open policy of [Open Network Principles](architecture.md#open-network-principles): any well-formed identity is a hint within per-identity and total bounds, and a full book replaces the hint that expires first except those the caller protects (typically identities in the store). Advertised bytes are matched against the table before any key decoding. After a trust change the platform prunes discovery hints; routes built from pruned hints are retired at their next reconciliation, which closes their links. The store clock is advanced by the platform; introduced entries are judged at that clock.
- Routing and forwarding use the relay capability as a preference when selecting next hops (`Node::apply_trust`): a preferred neighbour wins routes within a metric credit of 50, gets twice the table quota and two turns in the fair queue, and the destinations of trusted identities are pinned against eviction. Preference never changes the feasibility rule. It is not permission: any neighbour may forward within resource limits ([Routing Design](routing.md#routing-design)). Relaying for third parties remains the node owner's choice.
- Gateway selection (`Node::best_gateway`, route choice only; no gateway protocol yet) uses the gateway capability. An operator's gateway identity is distributed by invitation or provisioning, never learned from announcements alone.

### 8. Limits and open work

- The core holds the table in memory. Persistence, protected storage, user interface and fingerprint presentation belong to the platform.
- No short authentication string pairing over an unauthenticated channel is defined. A future profile MAY derive a human-comparable code from a handshake transcript.
- Transitive introductions, organization-wide authorities and key succession are not defined; each needs a separate threat analysis. Authorities that could exclude identities from the public network are excluded by [Open Network Principles](architecture.md#open-network-principles).
- Metadata exposure: an invitation discloses a stable identity to whoever sees it.
- Requirements for distributing the user's own card, presenting a fingerprint and surviving device loss are platform work and remain unvalidated.

### 9. Validation

Unit tests cover the store clock, raw-byte lookup, discovery admission, pruning after a block or an expired introduction, mDNS admission through the store, and a real TCP route that is retired after its peer is blocked. They also cover canonical encodings with authentication of every byte, unknown capability bits, expiry, domain separation between statement types, self-introduction, forged revocations, capability limits, non-transitivity, cascading removal and blocking, expiry, bounded capacity and the rule that a block persists until explicitly lifted. The module builds for the bare-metal RISC-V target without allocation. No independent review has been performed.


## Identity Backup and Recovery


- **Reference implementation:** `crates/im-backup`


### 1. Scope and principles

A node identity is an Ed25519 key derived from a 32 octet seed ([Peer Identity Profile](#peer-identity-profile)). Losing the seed loses the address. [Open Network Principles](architecture.md#open-network-principles) makes that cheap (a new key works at once), but people also want to keep their address, so backup and recovery are part of the design.

Principles:

1. **Optional and local.** Backup is the holder's choice. It needs no server, account, cloud service or network. Nothing is uploaded by the protocol.
2. **One format on every platform.** An identity saved on Android restores on Linux, iOS, Windows, macOS or a microcontroller. The formats are defined by the core library, not by a platform. Platforms provide the interface and secure storage.
3. **Several independent methods.** A holder can combine them: a paper code, a protected file, and a split among trusted people.
4. **Seed only.** A backup contains the seed and nothing else. Contacts, messages and application data are application matters ([Application Interface](applications.md#application-interface)) and are never part of the seed backup.
5. **No secret in clear on the wire or in logs.** The library wipes seeds on drop. Callers MUST NOT log, transmit or persist a seed outside these formats.

### 2. Recovery code

The seed as text for paper, engraving or a password manager.

Binary record (40 octets): type `0x81`, format `0x01`, the 32 octet seed and a 6 octet checksum, the first octets of SHA-256 over the label `IndieMesh/IM-0039/v1/recovery:` and the first 34 octets of the record.

Text: the unpadded RFC 4648 base32 of the record, lowercase, exactly 64 characters. The display form groups four characters with hyphens (79 characters). Parsers MUST ignore hyphens and spaces and accept either case; they MUST reject every other character and any other length.

Properties:

- 48 bits of checksum catch every single character error and random damage with overwhelming probability.
- The code is distinct from addresses ([Address Format](#address-format)), whose binary form has another length and checksum label, so pasting a code where an address is expected fails. An address is public and a recovery code is secret; interfaces MUST label them clearly and never show a recovery code next to an address that is shared.
- 64 characters fit in a QR code for printing. A QR code of a recovery code MUST be treated as the secret it is.

Example for the seed `0x42` repeated 32 times:

```
qeaueqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqsqficwuz4n
```

A word list (such as BIP-39) would be easier to dictate, but it needs a fixed 2048 word list that this version does not carry. It is an open point (section 8).

### 3. Protected file

A fixed size file of 91 octets:

| Offset | Size | Field |
| --- | --- | --- |
| 0 | 4 | Magic `IMBK` |
| 4 | 1 | Format `1` |
| 5 | 1 | Key derivation `1`: Argon2id, version 0x13 |
| 6 | 4 | Memory in KiB, big endian |
| 10 | 4 | Passes, big endian |
| 14 | 1 | Lanes |
| 15 | 16 | Salt (random) |
| 31 | 12 | Nonce (random) |
| 43 | 48 | ChaCha20-Poly1305 ciphertext of the seed plus 16 octet tag |

The key is Argon2id over the password and salt with the stored parameters, 32 octets. Everything before the ciphertext is authenticated as associated data, so no parameter can be changed without detection. The file contains no address or identity: without the password it reveals nothing about whose key it is.

Parameters: new files use 64 MiB and three passes by default. An importer MUST refuse parameters below 19 MiB or two passes (too weak to protect a password) and above 1 GiB, ten passes or eight lanes (to stop a hostile file from exhausting a device), and MUST do so before starting the derivation. A wrong password and a damaged file give the same error.

The password strength is the weakest link. Interfaces SHOULD ask for a long passphrase, warn about short ones and MUST NOT accept an empty password. The file is safe to store on any medium because it is encrypted, but an offline attack on a weak password is always possible for whoever obtains it.

Constrained devices cannot always spend 64 MiB for the derivation. They import files with a smaller allowed cost only if the file says so, and otherwise use the recovery code. Producing a file on a small device is not required.

### 4. Shares (threshold split)

For people who want recovery without any single holder of the secret: the seed is split into `n` shares, any `k` of which restore it, while fewer than `k` reveal nothing (Shamir secret sharing over GF(256), byte by byte, with random polynomial coefficients from the platform's entropy source). Constraints: `2 <= k <= n <= 255`.

Share record (40 octets): type `0x82`, `k`, the index (1 to 255), 32 octets of share data and a 5 octet checksum over the label `IndieMesh/IM-0039/v1/share:` and the first 35 octets. The text is 64 base32 characters in the same display form as the recovery code.

Rules for combining: at least `k` shares of one split are required; indices MUST be distinct; all shares MUST state the same `k`. Shares beyond `k` are checked for consistency, so a wrong or foreign share is reported instead of producing a wrong seed silently. Combining never verifies the restored identity; the caller shows the restored address so the holder can compare it with a known one.

Notes: shares are not SLIP-39 compatible. Holders of `k` shares can collude; the choice of `k`, `n` and the holders is the owner's decision. A share is a secret and is treated like one.

### 5. Restore procedure

1. The holder chooses a method and enters the code, the file with its password or `k` shares.
2. The library returns the seed or an error that distinguishes typing errors (checksum) from authentication failures and unsupported formats.
3. The application derives the identity, shows the restored address ([Address Format](#address-format)) and asks the holder to compare it with the expected address before replacing anything.
4. The seed is stored in the platform's protected storage and wiped from memory.

Restoring an identity does not restore other state. Contacts that pinned the address keep trusting the same key and need no action. Application data comes from the application's own backup.

### 6. Platform notes

The formats and the library are the same everywhere; platforms differ in interface and storage:

| Platform | Protected storage | Backup interface |
| --- | --- | --- |
| Android | Seed wrapped by a Keystore key | Show the code once with confirmation; export a file through the system share sheet; import by file picker or scanner |
| iOS | Keychain | The same; share sheet and document picker |
| Linux, Windows, macOS | OS credential store or a file protected with the protected-file format | Command line and graphical tools |
| Microcontrollers | Flash with the vendor's protection if any | Console or serial: print or enter the recovery code; files and shares optional |
| Servers and relays | Same as desktop | Command line |

Interface requirements for all platforms:

- Show the recovery code only on explicit request, after a clear warning, and never in logs, notifications or clipboard history if the platform lets applications avoid that.
- After showing a code, ask the holder to enter some of it again to confirm it was written down correctly.
- Offer the restore flow at first start so that a new device can take over an old identity.
- Allow generating a new identity without any backup ([Open Network Principles](architecture.md#open-network-principles) principle: key loss is cheap).

### 7. Security considerations

- **The code and shares are the key.** Whoever sees a recovery code, or `k` shares, owns the identity. Paper is safe against remote attacks and unsafe against theft or fire; a safe and a second copy are the holder's choice.
- **Password guessing.** The protected file allows unlimited offline guessing. Argon2id raises the cost per guess but a weak password still falls. Applications SHOULD measure and warn.
- **Randomness.** Salt, nonce and share coefficients come from the platform entropy source. A weak source breaks the method. The library fails if the source reports an error.
- **Cloning.** A backed-up identity can run on two devices at once. The protocol does not prevent it: both appear as the same identity ([Open Network Principles](architecture.md#open-network-principles)). Holders who restore on a new device SHOULD retire the old one.
- **Compromise.** A leaked seed cannot be revoked in the protocol. The holder generates a new identity and informs contacts out of band ([Address Format](#address-format) section 7).
- **Quantum attackers.** The seed backs the Ed25519 identity of [Peer Identity Profile](#peer-identity-profile). A post-quantum identity would need its own seed handling; the same container formats can carry it with a new type value.
- **Side channels.** Field arithmetic for the shares is constant time with respect to the secret data. The rest of the library has not been audited and the project has no independent audit.

### 8. Open points

1. A word list encoding of the recovery code (BIP-39 words) for dictation and easier reading, together with a decision on which list and language to ship.
2. Platform user interfaces and the key storage wrappers, including the Android and iOS integration.
3. A signed successor statement for planned key changes ([Address Format](#address-format)).
4. Share distribution helpers (encrypted share envelopes for specific recipients).
5. Fuzz targets for the parsers and published test vectors for other implementations.
6. A review of the Argon2 and AEAD dependency versions and their `no_std` behaviour on all supported targets.

### 9. Tests

The library carries tests for round trips, every single character error, the display and case forms, rejection of foreign record types, every threshold subset of a 3 of 5 split, insufficient, mixed, duplicate and foreign shares, the protected file with right and wrong passwords, a modification of every single octet, refusal of hostile parameters before any work, and a published vector for the recovery code (cross-checked with an independent computation of the checksum and encoding). It builds for `riscv32imac-unknown-none-elf`.
