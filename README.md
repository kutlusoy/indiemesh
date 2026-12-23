# IndieMesh

IndieMesh is a research project for decentralized, transport-independent communication across heterogeneous radio and IP links.

IndieMesh and IndieMesh Lite share one protocol. Both are intended to originate, receive and relay traffic without a mandatory central controller.

## Status

Initial development. The reference implementation currently contains an experimental, allocation-free frame codec, authenticated-sequence replay bookkeeping, bounded session-path bookkeeping, and an experimental Ed25519 peer identity profile. Separate crates provide experimental ordered Noise XX sessions, bounded peer discovery, an optional IPv4 mDNS host adapter, and authenticated TCP links with bounded peer association pools, and authenticated unordered datagram sessions, bounded message fragmentation and poll-driven reliable message delivery with optional UDP host adapters. An experimental Android reference project exposes manual, pinned reliable UDP message exchange through the Rust core and opt-in scoped Nearby discovery of unverified TCP hints; its APK and on-device behavior remain unvalidated. The mobile native host supports up to four independently authenticated TCP associations for a common identity pair over platform-supplied sockets, with explicit per-path I/O and round-robin send selection exposed through Rust, C and JNI APIs. The Android UI supports up to four manually attached paths on the authorized default network with explicit path selection and round-robin send, plus Nearby, opt-in bounded local identity advertisement and single-path endpoint renewal. An isolated experimental post-quantum module provides hybrid identity proofs and ephemeral agreement primitives. An optional experimental host TLS 1.3 profile combines hybrid key agreement with mutual hybrid identity authentication. Existing UDP, Noise and Android sessions remain classical. An opt-in conservative host profile additionally requires SLH-DSA-SHA2-128s authentication. Host responders require shared admission limits, and ordered Noise sessions have a bounded record budget. An opt-in host lifecycle manager establishes fresh authenticated ordered associations with bounded renewal and retry policies. A provisioned route pool can retain multiple independently authenticated ordered connections and maintain them in round-robin order. The host TCP discovery driver reconciles authorized, expiring hints into this pool and authenticates each new association. A bounded experimental application framing layer reconstructs messages across independently authenticated paths with explicit authenticated directional group creation and membership confirmation. Native Rust path selection can optionally use bounded local write observations, with periodic round-robin exploration and group-specific eligibility. The C and JNI bridge exposes local path observations and preferred raw sends, also available in the Android console. See the [transport and cryptographic review](doc/security-review-2026-12-21.md) for the latest review scope and remaining limitations. Since then the project has gained an open handshake profile and a UDP listener, reliable transport over UDP, multi-hop routing with a deterministic simulator, end-to-end sessions across relays, local trust as a preference, a node interface with a C ABI, an address format, identity backup, an application gateway with a SOCKS5 front end, and routing wire vectors; the work list in [doc/todo.md](doc/todo.md) tracks what remains. The implementation has not been independently audited and MUST NOT be deployed for real communication.

## Goals

- Support Linux, Windows, macOS, BSD, Android, iOS and embedded platforms.
- Support independent multi-hop mesh operation using compatible radio links.
- Support arbitrary application payloads through datagram, stream and deferred-delivery interfaces, subject to link capacity.
- Evaluate Tor and I2P integration over suitable IP-capable links.
- Research passive propagation and compatible, authorized external relay paths without relying on third-party devices.

## Build and test

```sh
cargo test --workspace --all-features --locked
cargo build --workspace --all-features --locked
```

The all-features test suite requires OpenSSL 3.5 or later, including its development headers and a provider supporting the TLS 1.3 group `X25519MLKEM768`. The library linked by the Rust OpenSSL bindings must meet this requirement; the command-line executable alone does not establish that. Check the local installation with:

```sh
openssl version
openssl list -tls1_3 -tls-groups
```

The optional host TLS profiles reject unavailable hybrid groups without falling back to classical key agreement. Run the separate OpenSSL CLI interoperability tests explicitly:

```sh
cargo test -p im-pq --all-features --release --locked --test openssl_interop -- --ignored
```

With default features, `cargo test --workspace --locked` does not exercise all optional host, Android or post-quantum code paths. It is not a substitute for the all-features suite.

## Continuous integration

The single workflow [CI](.github/workflows/ci.yml) runs on every push and creates no files for download. Its core jobs run host builds and tests on Linux, macOS and Windows, enforces hybrid TLS support, checks formatting and Clippy, and builds the bare-metal RISC-V target. Its Android job builds JNI libraries, a debug APK and an unsigned release APK for arm64-v8a and x86_64 and verifies their application IDs, packaged native libraries and 16 KiB alignment. It runs a debug instrumentation smoke test on an Android emulator. Its desktop jobs build the Qt window on Linux and Windows and run it offscreen through every page. Nothing of this is a release or evidence of on-device validation. All release files come from the separate workflow [Release](.github/workflows/release.yml), started by hand.

Android application IDs are `com.kutlusoy.indiemesh` (release) and `com.kutlusoy.indiemesh.debug` (debug). See the [Android README](platform/android/README.md) and [distribution and signing guideline](platform/android/guideline-distribution-and-signing.md) for developer verification, local signing and distribution.

See [IM-0001](doc/im-0001.md) for the initial framing draft, [IM-0002](doc/im-0002.md) for the transport and security architecture, [IM-0003](doc/im-0003.md) for peer discovery and multipath transport, [IM-0004](doc/im-0004.md) for the peer identity profile, [IM-0005](doc/im-0005.md) for authenticated ordered sessions, [IM-0006](doc/im-0006.md) for peer discovery, [IM-0007](doc/im-0007.md) for ordered IP links, [IM-0008](doc/im-0008.md) for transport and relay candidates, [IM-0009](doc/im-0009.md) for authenticated datagram sessions, [IM-0010](doc/im-0010.md) for bounded authenticated fragmentation, [IM-0011](doc/im-0011.md) for bounded reliable message delivery, [IM-0012](doc/im-0012.md) for platform nodes and access gateways, [IM-0013](doc/im-0013.md) for post-quantum identity and key agreement foundations, [IM-0014](doc/im-0014.md) for experimental hybrid host sessions and the cryptographic review, [IM-0015](doc/im-0015.md) for host admission and ordered record limits, [IM-0016](doc/im-0016.md) for experimental three-signature authentication, [IM-0017](doc/im-0017.md) for managed association renewal, [IM-0018](doc/im-0018.md) for handshake input handling, idle TCP links and TLS validation, [IM-0019](doc/im-0019.md) for the common node console, [IM-0020](doc/im-0020.md) for the local node supervisor, [IM-0021](doc/im-0021.md) for the device admission policy, [IM-0022](doc/im-0022.md) for the provisioned association route pool, [IM-0023](doc/im-0023.md) for the scoped discovery association driver, [IM-0024](doc/im-0024.md) for Android scoped Nearby discovery, [IM-0025](doc/im-0025.md) for supervised TCP socket handoff, [IM-0026](doc/im-0026.md) for scoped listener advertisement, [IM-0027](doc/im-0027.md) for bounded mobile endpoint renewal, [IM-0028](doc/im-0028.md) for bounded native mobile multipath, [IM-0029](doc/im-0029.md) for authenticated multipath message framing, [IM-0030](doc/im-0030.md) for authenticated group confirmation, [IM-0031](doc/im-0031.md) for local association quality, [IM-0032](doc/im-0032.md) for the development plan, [IM-0033](doc/im-0033.md) for the peer trust model, [IM-0034](doc/im-0034.md) for the routing design, [IM-0035](doc/im-0035.md) for the open network principles, [IM-0036](doc/im-0036.md) for the open link handshake profile, [IM-0037](doc/im-0037.md) for the application interface, [IM-0038](doc/im-0038.md) for the address format, [IM-0039](doc/im-0039.md) for identity backup and recovery, [IM-0040](doc/im-0040.md) for reliable transport over datagram links, [IM-0041](doc/im-0041.md) for the application gateway, [IM-0042](doc/im-0042.md) for the anonymity layer design sketch, [IM-0043](doc/im-0043.md) for the wire format freeze plan, [IM-0044](doc/im-0044.md) for the simple and expert modes, [IM-0045](doc/im-0045.md) for versions and releases, [IM-0046](doc/im-0046.md) for the NoModem evaluation, [IM-0047](doc/im-0047.md) for the Windows and Linux apps, [IM-0048](doc/im-0048.md) for the local control channel, [IM-0049](doc/im-0049.md) for the Android simple mode app, and [IM-0050](doc/im-0050.md) for the radio mesh, [IM-0051](doc/im-0051.md) for programs on the mesh, and [IM-0052](doc/im-0052.md) for the scope review.

## License

MIT, see [LICENSE](LICENSE). Code of other projects is not copied into this repository; the evaluation of NoModem (AGPL) is in [IM-0046](doc/im-0046.md).
