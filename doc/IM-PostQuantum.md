# Post-quantum draft

A draft, not a decision: how IndieMesh could survive a quantum computer using hashes and symmetric keys first, and where that is not enough. It answers the directive "resolve the post-quantum strategy before the wire format is frozen". Implemented so far: the shared secret in the handshake (section 4.1) on TCP and radio links; the secret of a contact is permanent (no renewal) and saved with the state; a pairing code (`qr pair`, link `indiemesh:<address>?k=<64 hex digits>`) hands the first secret over in person. UDP (reliable stream, datagrams, server socket) carries it too, and the secret is used whenever the node knows whom it dials: radio, TCP and UDP with `expected`, and for an endpoint from the address book, a beacon or `connect` once the node knows who answers there: the first session is plain, and if the peer is a contact with a secret it is closed and dialled again under the secret (a plain session with a contact that holds a secret is a neighbour session for the mesh only and serves no protected service). Known answer vectors for the stream, datagram and compact handshakes are in [IM-Vectors](IM-Vectors.md#open-handshake-under-a-shared-secret-open-link-handshake-profile-post-quantum-draft). The fragment link, the in-session reliable link and the routed handshake carry it too. A contact that meets this node in a plain session although a secret is shared (a restored backup, a lost state) is shown as "Not protected. Pair again in person." in the apps. Not yet: the KEM, address version 2 and the certificate slot.

Contents: [1 Goals](#1-goals); [2 What is exposed today](#2-what-is-exposed-today); [3 What hashes can and cannot do](#3-what-hashes-can-and-cannot-do); [4 Proposal](#4-proposal); [5 Measurements](#5-measurements); [6 Decisions for the owner](#6-decisions-for-the-owner); [7 Effect on the freeze](#7-effect-on-the-freeze).

## 1. Goals

- No trust in a single mathematical family: the lattice schemes (ML-KEM, ML-DSA) are young and the elliptic curves are known to fall to a large quantum computer. Prefer hash and symmetric constructions, whose security rests on the least assumptions.
- Cheap on weak hardware (ESP32 class: no heavy memory, no long stalls) and small on radio frames (96 to 250 octets).
- No new primitives and no experimental profiles: only reviewed, standardised building blocks (NIST SP 800-208, FIPS 205, Noise).
- No silent downgrade, no central party, no exclusion: addresses stay self-authenticating.
- Two threats are different. Recorded traffic can be broken later (confidentiality, urgent, because recording is cheap today). A forged signature needs the quantum computer at the time of the attack (authentication, less urgent, but an address that is a curve key is forgeable for good).

## 2. What is exposed today

| Use | Primitive | Quantum attacker can |
| --- | --- | --- |
| Link and end to end handshake (`Noise_XX`) | X25519 | read recorded sessions later |
| Sealed messages (offline mail) | X25519 | read recorded messages later |
| Compact radio handshake (`IK`) | X25519 | read recorded radio sessions later |
| Identity proof in the handshake | Ed25519 | impersonate any address in real time |
| Address (version 1) | the Ed25519 key itself | derive the secret key from the public one, for every address ever used |
| Invitations, introductions, revocations, name claims, service records | Ed25519 | forge statements |
| Routing announcements | Ed25519 | misdirect or poison sequence numbers; [IM-Routing](IM-Routing.md#3-announcements): this cannot impersonate, the end to end handshake still decides |
| Session records, hashes, keys at rest | ChaCha20-Poly1305, SHA-256, Argon2id, HMAC | nothing practical (Grover halves a 256 bit key to 128 bits) |

## 3. What hashes can and cannot do

- **Signatures from hashes exist and are mature.** SLH-DSA (FIPS 205, SPHINCS+) is stateless; LMS and XMSS (RFC 8554, RFC 8391, NIST SP 800-208) are stateful and much smaller and faster. Public keys are 32 octets.
- **Key agreement from hashes does not exist** in any practical form. There is no hash based KEM; Merkle puzzles need quadratic work. The honest options against recorded traffic are a shared secret that a quantum computer never sees (section 4.1), or a KEM from another family: ML-KEM (lattice), HQC (code based, selected by NIST in 2025, standard not final when this was written: check), Classic McEliece (code based, public keys of 261 KB, not usable here).
- **Sizes are the price.** A hash based signature is 0.9 to 17 KB. That does not fit a 250 octet radio frame, so it can only travel on IP links and streams, once per link, never per frame.

## 4. Proposal

Three layers, each usable alone, in the order of urgency.

### 4.1 A symmetric secret in the handshake (confidentiality)

Contacts that met in person (QR code, invitation) share a 32 octet secret that goes into the Noise handshake as a pre-shared key (`XXpsk2`, `IKpsk2`; supported by the Snow library already in use). The key schedule then depends on the secret as well as on X25519: an attacker must break both, and a quantum computer alone cannot read the session. Cost: zero octets on the wire, one more hash. It works on every link class, including the compact radio handshake, whose neighbours are cached anyway.

- The invitation carries the secret; both sides store it with the contact. A contact that has one is served protected services only in a session that ran under it: a plain session is a neighbour session for the mesh and nothing more (no silent downgrade, no refusal of the link itself).
- Sessions with strangers (open handshake, first radio contact) get no such protection. This is a hard limit: only a KEM can protect a first contact against recording. See decision D1.
- After a restore from the seed the secrets are gone and contacts must pair again; the interface says so.

### 4.1a Strangers: a KEM as the pre-shared key (design)

For a first contact over IP the secret comes from a KEM instead of a QR code, with the same Noise mechanism as 4.1 and no new construction: before message 1 the responder sends its KEM public key (in the first flight that the cookie exchange already costs, [IM-Links](IM-Links.md)), the initiator encapsulates, sends the ciphertext with message 1 and both use the shared secret as the `psk` of `XXpsk0`. The result is secure while either the KEM secret or the X25519 exchange holds (a hybrid), passive recording is defeated, and the authentication of the identities stays in the Noise pattern. Cost on the wire: about 2.2 KB down and 4.5 KB up (HQC-128), once per link, on TCP, UDP streams and any link with a fragment layer. The standard pieces are Noise (psk modifier), HQC and SHA-256; nothing else is new. An active attacker who substitutes the KEM key still has to break X25519 in real time.

**Once per contact, not once per link.** The secret is stored with the contact and stays the same until it is replaced by hand (since 2026-12 there is no renewal), so the KEM cost (about 6.7 KB) falls only at the first contact; every later link, on every path including LoRa, costs nothing extra and stays protected. Security boundary: the secret does not ratchet, so whoever learns it can read recorded sessions of that contact that were protected only by it and can protect new ones; the session keys stay fresh for every handshake, but there is no forward secrecy against a later compromise of the secret and no claim of post-quantum forward secrecy is made. The earlier per session renewal gave that healing for a session an attacker missed; it was removed (decision of the maintainer, 2026-12) for simple, crash safe state: the secret is written once and never changes, so there is nothing to synchronize after a restart, an interrupted handshake or two simultaneous dials. State: both sides keep the one secret; a contact restored from a backup has no secret and must pair again, visibly (no silent downgrade).

**A secret that came over the network** (after a contact request was accepted, [IM-Applications](IM-Applications.md)) is as safe as the classical session that carried it: it makes protected contacts and keeps others out, but recorded traffic of that exchange could be opened by a future quantum computer, so it gives no post-quantum protection. Only a secret exchanged in person (QR code, pairing code) does; pair in person again where that matters.

**Protected services need the secret; the mesh does not.** A contact that holds a secret for you serves protected services (chat, files, rooms, mail, gateway) only over a session under that secret (`im_link::PskRules`, `Node::limited`). A session without it (an address dialled without a name, a contact that lost the secret) is a neighbour link: routes and forwarding work, protected services are not served and nothing waiting is sent, and the contact is shown as "pair again". It is never carried on as a protected one. Reach such a contact by its address together with its identity (the contact link or the pairing code names it, a signed service record or a neighbour's announcement gives the owner of a hint; the owner is kept across restarts). The apps claim "protected" nowhere per contact: they only show "Not protected, pair again" when a session with a contact that shares a secret came plain.

| Path | Secret from | Size per link | Notes |
| --- | --- | --- | --- |
| TCP, UDP stream, Wi-Fi, Ethernet, 4G/5G | contact secret (4.1) or KEM (4.1a) | 0 or about 6.7 KB | the full protection, default on |
| ESP-NOW and BLE with fragments | contact secret, or KEM over fragments | 0 or about 27 frames | KEM only at first contact, once per neighbour |
| LoRa (51 to 222 octets, duty cycle) | contact secret only | 0 | a 6.7 KB exchange costs minutes of airtime; first contact stays classical, the risk of D1 |

### 4.2 Identity from hashes (authentication and addresses)

- **Address version 2.** The payload stays 32 octets but is the SHA-256 of a hash based root public key, so the address length and the display forms do not change and the address no longer reveals a curve key. Version 1 and 2 coexist; there is no downgrade of an address that has a version 2 form.
- **Root key: SLH-DSA-SHA2-128s** (signature 7856 octets, public key 32), stateless, derived from the backup seed exactly like today, so the backup, restore and the recovery shares need no change. It signs rarely: certificates for operational keys and long lived statements.
- **Operational key: LMS** (SHA-256/192, height 10, Winternitz 8; signature about 900 octets, 1024 signatures per key, computed from RFC 8554, not measured). It signs the identity proof of each link and the short statements. State is a counter in the device's storage, advanced in steps of 16 before use so that a crash never repeats a leaf. The operational key is never restored from a backup: a restored identity makes a new one and certifies it with the root. This removes the known weakness of stateful schemes (rolled back state signs twice) from the backup path.
- **Certificate:** the root signs `(operational public key, valid until, serial)`. A link proof carries the certificate (about 8 KB) on the first link of an epoch and a 4 octet serial afterwards.
- **Where it travels:** IP links and streams only. Radio links rely on 4.1 and on the cached neighbour identity.
- **Standalone relays** make their own root at first start (one signature of about 30 seconds on an ESP32, estimated, then never again within the epoch).

### 4.3 Routing announcements

Announcements are the one place where a hash based signature cannot work (1 to 8 KB per sequence number). Two ways, to be decided (D3):

- **Keep Ed25519 on announcements** and document that a quantum attacker can misdirect or silence routes but not impersonate or read. Smallest change; the announcement stays 129 octets.
- **Hash chain authenticator** (the idea of SEAD, Hu, Johnson and Perrig 2002, only hashes): the destination publishes the anchor `h_n` of a hash chain as its routing handle and reveals `h_(n-s)` for sequence `s`. A router checks the element against the last one it verified (a few hashes) and nobody can announce a sequence the destination has not revealed. The announcement shrinks to about 91 octets and needs no curve and no certificate for routing; the handshake binds the handle to the identity. Open: the cost of verifying a handle seen for the first time (up to `n` hashes, to be bounded by the work nonce and a short chain of chains), the lifetime of a chain and what a restored identity does (it starts a new chain). It touches the routing handle, so it needs its own review.

## 5. Measurements

Measured on the build host (one x86-64 core, `slh-dsa` 0.2 and `ed25519-dalek` 2, release build, one 32 octet SHA-256 takes 77 ns there). They show sizes and the work in hash calls; the time on a board is an estimate and must be measured.

| Scheme | Public key | Signature | Sign | Verify | Work (hash calls, sign / verify) |
| --- | --- | --- | --- | --- | --- |
| Ed25519 | 32 | 64 | 0.03 ms | 0.06 ms | |
| SLH-DSA-SHA2-128s | 32 | 7856 | 246 ms | 0.27 ms | about 3.2 million / 3500 |
| SLH-DSA-SHA2-128f | 32 | 17088 | 13 ms | 0.8 ms | about 170 000 / 10 000 |
| SLH-DSA-SHA2-192s | 48 | 16224 | 614 ms | 0.57 ms | |
| SLH-DSA-SHA2-256s | 64 | 29792 | 591 ms | 0.61 ms | |
| LMS SHA-256/192 H10 W8 | 48 | about 900 | | | about 3300 / 3500 (computed) |

Estimate for an ESP32 class chip, assuming about 10 microseconds per software SHA-256 block (not measured; the hardware SHA unit may be faster): SLH-DSA-128s signs in about 30 seconds and verifies in about 35 ms; 128f signs in about 2 seconds; LMS signs and verifies in about 30 to 40 ms. Verifying hash based signatures is not slower than Ed25519 on such a chip; signing with the root is the cost, which is why the root signs rarely and an operational LMS key signs the links. The other cost is memory: an LMS key keeps its tree (1024 leaves, about 24 KB) or recomputes it.

## 6. Decisions for the owner

- **D1. Strangers (decided by the owner: protect them too, and accept the risk only where it is not possible).** Protection of a first contact against recording needs a KEM next to X25519 in the open handshake. The choice is HQC (code based: neither lattice nor curve; public key about 2.2 KB, ciphertext about 4.5 KB), on IP links and streams only, as a hybrid so that it is secure while either part holds. It is possible, but not for the first stable release unless a library qualifies: the pure Rust crate `hqc-kem` is a 0.1 release candidate without an outside review, and the standard was not final when this was written. Rule: the suite is reserved in the frozen format (section 7); it is switched on when a stable, reviewed implementation exists and passes the known answer tests. Until then the risk stands and is documented: sessions with strangers and radio first contacts can be recorded today and read later by an attacker with a large quantum computer; contacts with a shared secret (4.1) cannot. A state actor that records traffic is the case this covers.
- **D2. Root parameter set:** 128s (small, 30 seconds to sign on a chip) or 128f (large, 2 seconds). Recommendation: 128s, because the root signs rarely.
- **D3. Announcements:** keep Ed25519 for 1.0 or take the hash chain. Recommendation: keep for 1.0 and specify the chain separately, because routing does not decide who a peer is.
- **D4. Timing (decided by the owner: fast and secure from the start, on every path, as the standard).** No later add-on: the frozen format 1.0 contains the suite octet, the `psk` handshakes, the address version 2 and the certificate slot, and the default suite on IP links is the hybrid. The KEM library is the gate: it needs a stable release and a review before 1.0 is declared; if none exists then, the suite stays reserved and D1 stands. Speed: the added work per link is one KEM operation pair and a few hashes (HQC-128 takes milliseconds on a PC, to be measured on boards), and the hash based verification is not slower than Ed25519.

## 7. Effect on the freeze

The frozen wire format must at least contain: a suite octet in the handshake prologue (so a later suite is possible without a new protocol; the current open handshake is `XXpsk2`), the address version 2 in the encoding (it can be allowed and unused), and a certificate slot in the identity proof. Without these three the later steps are a new protocol version, not an extension. Test vectors for the PSK handshake and the SLH-DSA verification (NIST known answer tests) go into [IM-Vectors](IM-Vectors.md) when the layers are built. An outside review of this draft is part of the 1.0 review.
