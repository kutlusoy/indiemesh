# Transport and cryptographic review

- Date: 2026-12-21
- Reviewed baseline: `7aa26da25b5c5539d5e5b0b61ad6cc1a8eadac68`
- Scope: host TLS, identity proofs, UDP handshake filtering, admission, managed lifecycle, multipath group and fragment framing, and CI evidence.

This is a source review and targeted regression update, not an independent audit or a claim of production readiness.

## Hybrid TLS

The client sets TLS 1.3 as both minimum and maximum, configures only X25519MLKEM768, checks the certificate chain and hostname, and compares the presented leaf certificate DER with the provisioned certificate DER. Both profiles reject resumed sessions and require their distinct ALPN. Early data is disabled. Responder admission is acquired before TLS setup.

The application proof binds the role, expected identities in initiator/responder order and a digest of a TLS exporter (with the identity pair in its context). The exporter label and digest domain differ across profiles. Both the Ed25519 and ML-DSA-44 signatures must verify; the conservative profile additionally requires SLH-DSA-SHA2-128s. No fallback is present in these verification paths. Payload APIs are exposed only after confirmation. The existing tests include wrong pin and hostname, wrong identity, classical-only group rejection, cross-session proof replay, conservative signature corruption and ALPN mismatch.

The classical certificate alone is not the hybrid identity. The initiator transmits its identity proof before validating the responder application proof, so identity privacy against an entity able to impersonate the pinned certificate is not guaranteed. Protection against future cryptanalytic breakthroughs cannot be guaranteed.

The source review found no concrete authentication bypass in the inspected paths. It did identify inconsistent clearing of caller output on early receive errors. The update clears TLS and managed receive output before any preflight or transport operation and adds regression tests. Direct TLS idle timeouts remain fail-closed.

## Build evidence

OpenSSL 3.5 introduced X25519MLKEM768. OpenSSL 3.0.13 does not satisfy the reference profile's explicit minimum version check. See https://docs.openssl.org/3.5/man3/SSL_CTX_set1_curves/.

On the reviewed baseline, Actions run 50865221542 passed the required hybrid group test and formatting on Linux, macOS and Windows. All three stopped at the same Clippy lint in the mobile C ABI; the full suites and interoperability steps were skipped. RISC-V build and Android run 50865221657 passed. A separate local OpenSSL 3.5.10 loopback TLS 1.3 handshake with certificate and hostname verification negotiated X25519MLKEM768 successfully. This was an OpenSSL CLI check, not an IndieMesh TLS test.

The lint is addressed without disabling Clippy. CI now runs the workspace suites with --no-fail-fast, allows tests to run after lint failure if hybrid setup passed, and runs classical transport tests separately if hybrid setup fails. A failed gate still fails the workflow. No local Rust toolchain was available.

Follow-up evidence for `6d1874579ebfcd5c7b986c4da9a7c6d16cdfa4a6`: [Linux host job](https://github.com/kutlusoy/indiemesh/actions/runs/50875013268/job/157031526486) ran OpenSSL 3.5.10, strict Clippy, formatting, 161 passing tests in each release and debug suite, three additional passing OpenSSL interoperability tests, the release build and C ABI smoke test. The environment-dependent mDNS test remained ignored. The RISC-V job and [Android workflow](https://github.com/kutlusoy/indiemesh/actions/runs/50875013293) also passed. macOS and Windows were pending at the time of this follow-up.

## Multipath

Group creation and joining are explicit and use an exclusive, mutually authenticated ordered association. Both directional group identifiers, both challenge values and the selected mode are confirmed. Existing group membership and identity bindings must match. The mobile supervisor retires a path on negotiation failure. Fragment validation checks the directional group, marker, canonical fragment layout and maximum record size before reassembly. Existing tests cover out-of-order fragments, duplicates, conflicts, group mismatch, expiration and invalid size.

The native API supports explicit selection and local-write-based preferences. This is not a remote throughput or RTT measurement. Serialized I/O, single-message reassembly, physical path diversity, end-to-end acknowledgments and coordinated parallel transmission remain outstanding. C/JNI and Android integration are not independently audited.

## UDP and lifecycle

A connected UDP socket filters other sources at the OS layer, not authenticated identities. Initial attempts, rejected cryptographic flights and elapsed time are bounded. Admission has global/concurrent and per-source fixed-window limits and normalizes IPv4-mapped addresses. The existing tests exercise concurrency release, rate exhaustion, table limits and window rollover. Fixed-window bursts, source address changes and shared network addresses remain availability limitations.

Replay handling continues to authenticate records before checking the replay window to avoid introducing a sequence-dependent early-discard timing distinction. See RFC 9147 section 4.5.1. Invalid local UDP MTU, fragmentation and reliability settings are now rejected before key establishment and responder admission; a loopback regression verifies that a local configuration error does not send a first flight or exhaust the source allowance. The UDP handshake does not retransmit lost flights. Spoofed or otherwise injected traffic can still exhaust finite rejection budgets. Increasing or removing these limits would not establish availability under flooding. A future reliability design must preserve fresh state, explicit deadlines, bounded work and authenticated confirmation; no handshake wire change is introduced here.

The datagram regression exercises repeated corruptions in different encrypted portions of the second and third handshake flights before a valid retry, plus a corrupt confirmation and a valid Noise message with an incorrect identity proof. The regression passed in both Linux profiles on `6d18745`.

The follow-up review inspected the Snow 0.10.3 release tag at commit `5916408bb44b1039dcaeb40cea08fd56fc0265b7`. In [handshakestate.rs](https://github.com/mcginty/snow/blob/5916408bb44b1039dcaeb40cea08fd56fc0265b7/src/handshakestate.rs), `read_message` checkpoints before reading and restores on error; handshake position and turn change only on success. Its checkpoint includes remote ephemeral/static keys and symmetric state. In [symmetricstate.rs](https://github.com/mcginty/snow/blob/5916408bb44b1039dcaeb40cea08fd56fc0265b7/src/symmetricstate.rs), restoration reinstates the hash, chaining state and cipher key/nonce where a key was present. This supports retry after the selected unauthenticated errors in the configured XX pattern. It is not a guarantee about other patterns, versions, or arbitrary resolver implementations. A regression now also exercises a rejected low-order ephemeral key followed by the valid second flight. A failed regression must block release. On `f86be66`, the Linux and macOS host jobs in https://github.com/kutlusoy/indiemesh/actions/runs/50876072864 passed, including the low-order key rollback regression; RISC-V also passed. Windows and Android had not yet concluded at the time of this update.

Managed lifecycle checks authenticated binding, fresh replacement statistics, deadlines and bounded backoff. It drops expired associations and does not replay a failed payload. Existing tests cover wrong binding, old replacement, expiry, retry and ambiguous delivery. The new preflight output-clearing test also covers disconnected and invalid-timeout receives.

The classical Noise identity proof signs a per-handshake static key under a profile-specific domain rather than the handshake hash. A protocol change would require versioned transcript and interoperability analysis. Neither that change nor automatic handshake retransmission is included in this revision.

## Remaining work

- Confirm the complete CI matrix, including all hybrid TLS and multipath tests and OpenSSL interoperability.
- Keep rollback regressions mandatory when updating Snow; reassess restored fields and error classes for any dependency change.
- Design bounded loss recovery and compare admission alternatives under controlled network conditions.
- Independently review protocol state machines, cryptographic dependency implementation, mobile lifecycle and metadata exposure.
