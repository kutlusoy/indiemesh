# Identity, addresses, trust and backup

Who a node is, how it is named, whom it trusts and how a lost key is recovered. The address is the key: nobody assigns it, nobody can take it away.

Reference implementation: `crates/im-core` (`identity`, `address`, `trust`), `crates/im-backup`. Test vectors: [IM-Vectors](IM-Vectors.md).

Contents: [1 Identity](#1-identity); [2 Address](#2-address); [3 Trust](#3-trust); [4 Backup and recovery](#4-backup-and-recovery).

## 1. Identity

An identity is an Ed25519 key (RFC 8032) derived from a 32 octet seed. It does not depend on hardware addresses, interfaces, relays or sessions; the same seed gives the same identity after every restart. The identifier is public; knowing its bytes proves nothing.

**Binary peer identifier (38 octets)**, the canonical libp2p encoding of an Ed25519 key, used in sessions and routing:

| Element | Value |
| --- | --- |
| Multihash identity codec, digest length | `00 24` |
| Protobuf key type, key data tag and length | `08 01 12 20` |
| Ed25519 public key | 32 octets |

The parser accepts only this fixed form. The key must have a canonical point encoding, be non-weak and lie in the prime-order subgroup. Malformed identifiers are rejected without allocating state, and discovery input is rate limited before any curve operation.

**Key custody.** The platform draws the seed from a cryptographically secure source (never from a MAC address, serial number or clock) and stores it protected. The core imports a seed; it has no entropy source and no keystore. The library wipes seeds on drop but cannot erase compiler or platform copies. Private keys never appear in discovery messages or relay state.

**Authentication.** Signatures are 64 octets, verified with the strict API. A signature over a message is not a session: protocols bind a fresh transcript to both identities, the roles and the profile ([IM-Links](IM-Links.md#2-open-handshake)). An old signature is never evidence of reachability. An identity learned from an untrusted source never becomes trusted by itself. The identifier is a persistent, linkable pseudonym; the profile gives no anonymity ([IM-Anonymity](IM-Anonymity.md)).

The primitives are classical. A post-quantum identity would need a new address version and its own review; there is no silent downgrade.

Validation: RFC 8032 and libp2p vectors, strict length and prefix checks, weak and non-canonical key rejection, repeatable derivation, negative signature tests; the module builds `no_std` for bare-metal RISC-V.

## 2. Address

The text form of an identity and of a service on it, as used in links, QR codes, proxies and programs.

**Goals.** No authority (an address is a function of a public key; no registry, server or name system); self-certifying (the address names the key to expect); fits one 63 character DNS label so existing software can carry it; a version octet for other key types; a checksum and an alphabet without ambiguous digits.

**Binary form (35 octets):** 32 octets payload (version 1: the Ed25519 public key), 2 octets checksum (first two octets of SHA-256 over `IndieMesh/IM-0038/v1/address:`, the version octet and the payload), 1 octet version. A parser rejects unknown versions after the checksum and rejects a version 1 payload that is not a valid identity.

**Text form.** Unpadded RFC 4648 base32 of the 35 octets, lowercase: exactly 56 characters, alphabet `a-z2-7`. Parsers accept uppercase and produce lowercase; anything else, including `0 1 8 9 =` and spaces, is rejected. For display the text may be grouped in blocks of four; grouping is never stored. Example (seed `01` x 32):

```
rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib
```

**Host form.** For software that expects host names: `<address>.indie` or `<service>.<address>.indie`. The service label is 1 to 63 lowercase letters, digits and hyphens, not starting or ending with a hyphen; at most one label; the suffix is case-insensitive and a trailing dot is accepted. The service on the wire is a hash of the label ([IM-Applications](IM-Applications.md#1-interface-and-addresses)). The portable contact link is `indiemesh:<address>` (no service, no suffix). A pairing link adds `?k=<64 hex digits>`, a shared secret for quantum-safe sessions ([IM-PostQuantum](IM-PostQuantum.md)); it is shown in person only, since whoever sees it holds the secret. Applications convert between forms and never guess a missing part.

**Short display form.** A host may choose a nick (the signed name claim of [IM-Applications](IM-Applications.md#34-names), 1 to 32 octets). Screens show a neighbour as `nick@<first 3 and last 5 characters>.indie`, for example `ali@kuevvqb1.indie`, and as `abc..xyz12` without a nick. The eight characters are 40 bits of the address, wherever they sit: a person can grind a key with the same eight characters (a few days on one GPU), so the short form is a reading and typing aid and never an identity. It is resolved only among the people this node has met since it started (never against the network); no match or several matches ask for the full address, and adding a contact always stores and checks the full address. A nick is never unique and never decides who somebody is.

**Resolution without DNS.** The address contains the key; only finding a path remains, and that is routing ([IM-Routing](IM-Routing.md#1-decision-and-model)). `.indie` is not a DNS domain: names under it are never sent to the DNS. A local proxy or resolver answers them itself and fails them if it cannot. A resolver may map each name to a unique-local IPv6 address derived from the destination identifier so that unmodified programs can open sockets (not built yet). Ordinary internet names are a separate service through a gateway ([Gateway](IM-Applications.md#4-gateway)).

**What the suffix does not promise.** It marks self-authenticating addresses, not anonymity. Relays see source, destination and volume, and the handshake shows identities to the peer. Interfaces call an address pseudonymous or self-authenticating, never anonymous, unless the connection runs over an anonymity layer. An address that must not be linkable needs its own key (an application identity). `.anon` stays reserved for a later anonymity layer; the 56 characters do not change.

**Security.**

- Look-alikes: vanity search makes a matching short prefix cheap, the full text is not. Show the full address where a user decides to trust, compare against an address already known, and keep petnames local.
- The two octet checksum catches random typos (about 1 in 65 000 missed), not deliberate substitution.
- Losing a key is cheap by design: make a new one and continue without registration. The old address stops working and trust does not carry over; contacts re-establish it out of band. A signed successor statement is not defined yet. Applications keep values and long-lived state under their own keys, not the network identity.
- An address is persistent; reusing it links contexts.
- Inputs from links and QR codes are untrusted; the parser is bounded, allocates nothing and rejects early.

Open: the IPv6 mapping and its collision handling, a signed key migration statement, whether `.indie` is delegated in the public DNS root (matters only for leaks, which are forbidden anyway).

## 3. Trust

Trust is a local preference about one identity, never a gate: in the public network nobody is excluded ([Principles](IM-Architecture.md#2-principles)). It raises priority and quotas and selects preferred forwarders and gateways; only closed private deployments use it to restrict admission.

**Rules.** Discovery, network position, signal strength, relays and successful connections never create trust. Trust and authorization are separate: each capability is granted per identity. First contact with an unknown identity is normal; pinning after first contact shows only that the same key returns, and is not verification. Trust never widens by inference. The table has a fixed capacity, rejects new entries when full and never evicts a user decision silently.

| Level | Meaning | Capabilities |
| --- | --- | --- |
| Verified | the user confirmed the identity out of band | any subset the user grants |
| Introduced | a verified peer with the introduce capability vouched for it | message only, expires, never transitive |
| Blocked | refused | none; the entry stays so rediscovery cannot re-add it |

Capabilities: message (open and accept sessions), relay (use as forwarder), gateway (use as internet gateway), introduce (accept introductions signed by the peer). Unknown capability bits are rejected on decoding.

**Statements** (all signed by the identity, with a domain string and a fixed layout):

| Statement | Layout | Size |
| --- | --- | --- |
| Invitation | `IMI1`, peer identifier (38), offered capabilities (1), expiry (8, 0 = none), signature over `IndieMesh/IM-0033/v1/invitation:` and the fields | 115 |
| Introduction | `IMN1`, introducer, introduced, capabilities, expiry, signature over `.../introduction:` | 153 |
| Revocation | `IMR1`, identifier, signature over `.../revocation:` | 106 |

An invitation proves who made the card, not that it arrived unmodified: obtain it through a channel you control (a QR code in person, NFC, a fingerprint compared over a trusted channel) and show its content before the decision. Trust is directional; both devices exchange cards. An expiry needs a trusted clock; without one, cards with an expiry are rejected.

An introduction is accepted only if it is unexpired, the introducer is Verified with the introduce capability, the introduced identity is neither local nor Blocked, and it offers the message capability. The entry is Introduced, message only, bound to the introducer; removing or blocking the introducer removes everything it introduced. A Verified entry is never replaced. Introductions are bearer statements: replaying one re-adds a removed entry, so use block to keep an identity out.

A revocation can only be made by the key holder. A receiver blocks a known identity on a valid revocation and ignores revocations for unknown identities so they cannot fill the table. There is no automatic succession: an old key cannot vouch for a new one, because an attacker holding it could do the same.

**Use by other layers.** Discovery treats any well-formed identity as a bounded hint and replaces the hint that expires first, except those the caller protects (typically identities in the store). Routing uses the relay capability as a preference: a preferred neighbour wins routes within a metric credit of 50, gets twice the table quota and two turns in the fair queue, and the destinations of trusted identities are pinned against eviction; it never changes the feasibility rule and is not permission (`Node::apply_trust`). Gateway choice uses the gateway capability (`Node::best_gateway`); a gateway identity is distributed by invitation or provisioning, never learned from announcements alone.

**Limits.** The table is in memory; persistence, protected storage, fingerprint display and distributing your own card are platform work. No short authentication string pairing is defined. Transitive introductions, organization-wide authorities and key succession are not defined; authorities that could exclude identities from the public network are ruled out. An invitation discloses a stable identity to whoever sees it. Tests cover encodings with authentication of every byte, capability limits, expiry, domain separation, self-introduction, forged revocations, non-transitivity, cascading removal, bounded capacity and a real TCP route retired after its peer was blocked. No independent review has been done.

## 4. Backup and recovery

Losing the seed loses the address. A new key works at once, but people want to keep their address, so backup is part of the design.

**Principles.** Optional and local (no server, account or upload). One format on every platform, defined by the core library; platforms provide the interface and secure storage. Several independent methods. Seed only: contacts, messages and application data are not part of it. No secret in clear on the wire or in logs.

**Recovery code.** The seed as text. Binary record of 40 octets: type `0x81`, format `0x01`, the seed (32), a 6 octet checksum (SHA-256 over `IndieMesh/IM-0039/v1/recovery:` and the first 34 octets). Text: unpadded lowercase base32, exactly 64 characters; the display form has hyphens every four characters (79). Parsers ignore hyphens and spaces and accept either case. It is distinct from an address (other length and label), so pasting one for the other fails. An address is public and a code is secret; interfaces label them clearly. A QR code of a code is as secret as the code. Example (seed `0x42` x 32):

```
qeaueqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqsqficwuz4n
```

**Protected file (91 octets).** `IMBK`, format `1`, key derivation `1` (Argon2id 0x13), memory in KiB (4), passes (4), lanes (1), salt (16), nonce (12), ChaCha20-Poly1305 ciphertext of the seed with tag (48). Everything before the ciphertext is associated data, so no parameter can change unnoticed. The file names no identity. New files use 64 MiB and three passes; an importer refuses below 19 MiB or two passes and above 256 MiB, six passes or four lanes, before deriving anything. A wrong password and a damaged file give the same error; an empty password is refused. A weak password can always be attacked offline, so interfaces ask for a long passphrase.

**Shares (threshold split).** For recovery without a single holder: Shamir secret sharing over GF(256), byte by byte, `2 <= k <= n <= 255`. A share is 40 octets: type `0x82`, `k`, index, 32 octets of data, a 5 octet checksum over `.../share:` and the first 35 octets; text as for the code. Combining needs `k` distinct indices with equal `k`; extra shares are checked for consistency. The restored identity is not verified by the library; the caller shows the address for comparison. The simple mode of the apps does not offer shares (one way back is enough); the library keeps them.

**Restore.** The holder enters a code, a file with its password or `k` shares. The library separates typing errors (checksum) from authentication failures and unsupported formats. The app shows the restored address for comparison before replacing anything, stores the seed in the platform's protected store and wipes memory. Other state does not come back; contacts that pinned the address keep trusting it.

**Platforms.** The formats are the same everywhere (the library is `no_std`, builds for RISC-V). Android wraps the seed with a Keystore key (planned), iOS uses the Keychain, desktops use the OS credential store or the protected-file format, microcontrollers use flash and a console. Interfaces show a code only on explicit request after a warning, ask the holder to re-enter part of it, offer restore at first start and always allow a new identity without any backup.

**Security.** Whoever sees the code or `k` shares owns the identity. A backed-up identity can run on two devices at once and the protocol cannot prevent it, so restore means retiring the old device. A leaked seed cannot be revoked; make a new identity and tell contacts. Randomness for salt, nonce and share coefficients comes from the platform, and the library fails if it reports an error. Share arithmetic is constant time; the rest is unaudited.

Open: a word list encoding for dictation (BIP-39 style, needs a list and language decision), the Android and iOS key wrappers, share distribution helpers, fuzz targets and published vectors for the parsers, a review of the Argon2 and AEAD dependencies on all targets. Tests cover round trips, every single character error, display and case forms, foreign record types, every subset of a 3 of 5 split, insufficient, mixed, duplicate and foreign shares, the file with right and wrong passwords, a change of every single octet, hostile parameters, and a vector for the code.
