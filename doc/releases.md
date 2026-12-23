# Versions, releases and the wire format freeze

How versions are numbered, how releases are built and what is frozen when.

Contents: [Versions and Releases](#versions-and-releases); [Wire Format Freeze Plan](#wire-format-freeze-plan)


## Versions and Releases



### 1. Versions

Every program has a version of the form `MAJOR.MINOR.PATCH`, kept in one file:

| Program | File | Where it shows |
| --- | --- | --- |
| Libraries, C library, desktop programs | `VERSION` | every crate (`Cargo.toml`, `Cargo.lock`), `im_version()` in the C interface, `indie-chat --version` |
| Android app | `platform/android/VERSION` | `versionName` of the APK, the line under the title in the app; the version code is `MAJOR * 1000000 + MINOR * 1000 + PATCH` |

The two move independently: an app fix does not force a new library version. The protocol version ([Wire Format Freeze Plan](#wire-format-freeze-plan)) is a separate number and is not derived from either.

`tools/version.py` is the only way to change them:

```bash
python3 tools/version.py set core 0.2.0
python3 tools/version.py set android 0.1.1
python3 tools/version.py check
```

`check` runs in CI and fails when a crate, the lock file or the Android build disagrees with its version file. A new iOS app gets its own file in the same way.

Rules: a change of the wire format ([Wire Format Freeze Plan](#wire-format-freeze-plan)) raises MINOR before 1.0 and MAJOR after. A fix raises PATCH. Android version codes only grow.

### 2. Release

Pushing a tag `v<version>` (for example `v0.0.3`) starts the workflow `Release (all platforms)` (`.github/workflows/release.yml`); it can also be started by hand with the version as input. **The tag is the version**: the number is written into the build on the runner (`tools/version.py set core` and `set android`), so nothing has to be committed for a release, and the files of a tag always carry the number of the tag. The workflow:

1. checks the tag (`MAJOR.MINOR.PATCH` with an optional `-suffix`), that no release of that tag exists, and waits for every check of the commit (the workflow `CI`) to finish and pass (up to four hours; the jobs of `CI` run one after the other);
2. creates a draft release; the build jobs then run one after the other (libraries, desktop, Android, publish) and the legs of each matrix one at a time, so they do not block each other;
3. builds and attaches, each with a `.sha256` file:
   - Linux x86_64 and arm64, macOS arm64 and x86_64, Windows x86_64: the C library (static and shared), `indiemesh.h`, the `indie-chat` program, `VERSION`, `README.md`, `LICENSE`;
   - desktop apps with the Qt window: Linux x86_64 and arm64, Windows x86_64;
   - Android: the signed APK (`IndieMesh-<version>.apk`) and, with the release key, the app bundle (`IndieMesh-<version>.aab`) for Google Play;
4. publishes the release when every build succeeded. A tag with a suffix (`v0.0.3-rc1`) and any release signed with the test key is published as a **pre-release**. If a build fails the draft stays for inspection.

**Android signing.** With the release key in the environment `android-release` (secrets `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`, variable `ANDROID_CERT_SHA256`) Gradle signs the APK and the bundle with it, the fingerprint is checked, and that key is the one registered with Google (developer verification, Play upload key; see the Android signing guideline). **Without a release key** the build is signed with the public test key `platform/android/app/test-signing/indiemesh-test.jks` (the password is public by design, as in the other repositories of the maintainer), the file is named `-testkey.apk`, the release is a pre-release and says so. The test key also signs debug builds and the CI builds. A release made with it must not be used for distribution or registration.

iOS is not part of the release: there is no iOS wrapper yet (todo D3).

### 3. Steps for a release

1. Wait for green CI on the commit to release.
2. `git tag v0.0.3 && git push origin v0.0.3` (the workflow waits for the checks itself).
3. Review the published release; if the release key was not set up, add it and tag again with the next number.

### 4. Workflows

| File | Name | Does |
| --- | --- | --- |
| `ci.yml` | CI | The only workflow that runs on a push. Jobs: Core (format, Clippy, tests on Linux, Windows and macOS, C interface smoke test, bare-metal build, vectors, version and string checks), Android (JNI libraries, debug and release APK, both with the public test key, emulator test), Desktop (Qt window on Linux and Windows, run offscreen). It creates no files for download. |
| `release.yml` | Release (all platforms) | The only workflow that creates files: a release with every platform, Android signed with the key of the environment `android-release`, else with the public test key. Started by a tag `v*` or by hand; does not repeat the tests, it requires the CI checks of the commit to be green. |

The release builds the desktop archives with the window: Linux x86_64 and arm64 as a folder with the Qt libraries beside the program (`platform/desktop/package-linux.sh`, RPATH and `qt.conf`, no Qt needed on the machine) and Windows x86_64 with `windeployqt`; Qt 6.8.3 from the Qt installer through `aqtinstall` on Windows. The packages carry `licenses/` (LGPL-3.0, GPL-3.0, Qt notice) as [Desktop Apps for Windows and Linux](clients.md#desktop-apps-for-windows-and-linux) section 3 requires. macOS has no desktop archive yet (it needs signing and notarisation). Release job names start with `Release:` so that the release check can tell them from the checks it waits for.

There are two workflows and no others: a push starts one run (`CI`), and everything that produces files is in `Release`. In both workflows the jobs run one after the other (`needs`, `max-parallel: 1`), so that they do not compete for runners (in `CI` the core tests on the three systems come last and macOS at the very end, because macOS runners are often scarce); in `CI` a failed job does not stop the later ones. The release workflow does not repeat the tests that `CI` ran on the same commit.


## Wire Format Freeze Plan




### 1. Purpose

Until now every format may change at any time. Another implementation, a long lived deployment or a stored backup needs formats that stay readable. This document says what "frozen" means, lists every format with its state, and sets the conditions under which the set is declared protocol version 1.0. It does not freeze anything by itself.

### 2. What freezing means

1. A frozen format is identified by the pair of a name and a version, and its octets are fixed by this repository's specification and pinned vectors.
2. A change that makes old and new octets differ is a new version of that format. It is introduced next to the old one, never in place of it. Receivers of the old version keep working until a stated end date.
3. The vectors in [vectors.md](vectors.md) are normative. A change that breaks a vector without a new version is a defect.
4. Bounds (queue sizes, timeouts, quotas) are local policy and are not frozen. Only what two implementations must agree on is.
5. Freezing does not mean the formats were audited. The audit (todo E3) is a separate condition, see section 5.

### 3. Where the version lives

Two levels exist today:

- **Suite version.** The Noise prologue of the open handshake is `IndieMesh/IM-0036/v1`. Both ends bind it into the handshake hash, so peers on different suites cannot complete a session. Everything that runs inside an authenticated session (application frames, routed frames, the reliable transport) is covered by the suite version. A change to any of those formats that is not backward compatible MUST bump the prologue.
- **Per format version.** Routing announcements carry a version octet (now 2). The gateway request carries one (1) and its service name ends in `/1`. Backup files and the recovery code carry a format octet, addresses a version octet (1), and the domain separation labels contain `v1`.

Gap: application frames (kinds 1 to 9) and the transport packets (DATA, ACK, PING, CLOSE) carry no version of their own. This is acceptable only because the suite version protects them. The plan keeps it that way and does not add version octets, which would cost octets on every record on radio links.

### 4. Inventory

| Format | Specification | Version carrier | Vectors | State |
| --- | --- | --- | --- | --- |
| Peer identity encoding | [Peer Identity Profile](identity.md#peer-identity-profile) | type octets inside the encoding | yes (identity) | candidate |
| Destination identifier | [Routing Design](routing.md#routing-design) section 3 | label `v1` | yes | candidate |
| Routing announcement | [Routing Design](routing.md#routing-design) section 4 | version octet 2 | yes, with and without work | candidate (changed on 2026-12-22 for the work nonce) |
| Routing data and error frames | [Routing Design](routing.md#routing-design) section 6 | none, covered by the routing header kind | yes | candidate |
| Open handshake (Noise XX, proofs) | [Open Link Handshake Profile](links.md#open-link-handshake-profile) | prologue `v1` | yes | candidate |
| Stateless Retry and cookie | [Open Link Handshake Profile](links.md#open-link-handshake-profile) | tag octet, label `v1` | yes | candidate |
| Datagram, fragmented and reliable profiles | [Authenticated Datagram Sessions](links.md#authenticated-datagram-sessions) to [Bounded Reliable Message Delivery](links.md#bounded-reliable-message-delivery) | profile in the handshake | datagram, fragmented, reliable and the [Reliable transport over datagram links](links.md#reliable-transport-over-datagram-links) record stream | candidate |
| Fragment messages | [Bounded Authenticated Fragmentation](links.md#bounded-authenticated-fragmentation) | none | golden vector in the unit test and sealed vector | candidate |
| Reliable transport packets | [Reliable transport over datagram links](links.md#reliable-transport-over-datagram-links) | none, suite version | yes | candidate (ACK changed on 2026-12-22, 256 bit field) |
| Application frames | [Application Interface](applications.md#application-interface) | none, suite version | yes | candidate |
| Routed session packets (handshake over routing) | [Routing Design](routing.md#routing-design) section 12 step 6 | none | yes | candidate |
| Gateway request and answer | [Application gateway](applications.md#application-gateway) | version octet 1, service name | yes | candidate |
| Address text and binary | [Address Format](identity.md#address-format) | version octet 1 | yes | candidate |
| Backup: recovery code, file, shares | [Identity Backup and Recovery](identity.md#identity-backup-and-recovery) | format octet, labels `v1` | yes | candidate |
| C ABI | [Application Interface](applications.md#application-interface) section 7 | `im_abi_version` 1 | C smoke test | separate: ABI compatibility, not wire |

"Candidate" means no known reason to change it. It does not mean reviewed.

### 5. Conditions for declaring protocol version 1.0

All of the following, in this order:

1. Every format in section 4 has pinned vectors that another implementation can reproduce, including the ones marked "needs vectors".
2. The open questions in [Routing Design](routing.md#routing-design) section 11 that touch the wire are decided or explicitly left out: the compact profile for very small records (item 3) and route privacy (item 4) change headers, so they MUST be decided now or accepted as a later, separate version.
3. A second, independent implementation or at least a differential test against the vectors has been written and run, even a small one in another language (a decoder and encoder for announcements and the handshake). One implementation cannot show that the specification alone is enough.
4. A review of the formats by someone who did not write them (todo E3). If no review happens, the release is called "frozen, unreviewed" and MUST NOT be offered for real communication, as in the earlier reviews.
5. A written deprecation rule: how long old versions are accepted, who may remove them.

### 6. Decisions before the freeze

Decided on 2026-12-22 for protocol version 1.0. Each can be reopened until the tag exists.

1. **Strict decoding is the extension rule.** A receiver rejects an unknown version, an unknown kind, an unknown flag and a non-zero reserved octet, as the routing codec does today. Extending a format therefore means a new version octet or a new kind, never a repurposed reserved field. Old nodes drop what they do not understand and lose nothing else. Senders MUST write zero into reserved fields.
2. **Compact announcement: out of scope for 1.0.** The 129 octet announcement does not fit very slow LoRa settings. Such links are not supported by 1.0. A compact form is a later announcement version (the version octet exists for this) and does not change the data header or the sessions.
3. **Route privacy: out of scope for 1.0.** The 36 octet data header shows source and destination to relays by design. A hiding layer is the anonymity design of [Anonymity Layer (design sketch)](anonymity.md#anonymity-layer-design-sketch), carried as a separate kind inside the application layer, so no 1.0 header changes for it.
4. **Application frame header stays at five octets.** Kind plus a 32 bit channel identifier is enough: channels are per session and a session has no reason to approach 2^32 channels. Lengths come from the record and need no field.
5. **Reliable transport stays as pinned.** Delayed acknowledgement is a sender and receiver behaviour that does not change a packet. The selective acknowledgement field (256 records) is part of the format. A wider span is a new packet kind, not a change.
6. **Work function stays as pinned.** The hash, the label and the leading zero bit rule are fixed. A different schedule (the number of bits asked for) is local policy and not a format. A different function is a new announcement version.
7. **Hybrid post-quantum identities** are carried by the identity encoding and need no change to routing frames. A hybrid peer in a session vector is still to be added (todo F1).

### 7. Deprecation rule

1. A format version is **current**, **accepted** or **removed**. A new version is introduced as accepted-and-current at the same time; the previous one becomes accepted.
2. Senders emit the current version only, unless the peer is known to understand only an older one (learned from a rejected attempt, never from a claim in a message).
3. Receivers accept the current version and every accepted one. Removing a version needs a release that announces the removal, and at least 12 months between the announcement and the removal.
4. No one can force a removal on the network: the network is open ([Open Network Principles](architecture.md#open-network-principles)) and every node decides locally what it accepts. The rule fixes what a release of this repository does, nothing more.
5. A version with a known break in its security (a forgeable signature, a recoverable key) is removed without the delay. The release notes name the reason.
6. The suite version (the handshake prologue) follows the same rule. A session never downgrades: both ends use the suite named in the prologue, and a failed handshake does not trigger a retry with an older suite on its own.

### 8. Steps

1. Vectors for the formats marked "needs vectors", one commit per format (todo F1).
2. A small independent implementation in another language, run against the vectors (todo F2). `tools/conformance/check.py` covers the routing, application, address, transport and group formats and the complete open handshake (a from-scratch Noise XX, both proofs, the first record). The datagram profiles, the Retry cookie, the fragment and reliable layers and backup are not yet covered by it.
3. Section 6 is decided (todo F3). Remaining: write the strict decoding rule into [Routing Design](routing.md#routing-design) and [Application Interface](applications.md#application-interface).
4. Request the review (todo E3). The deprecation rule is section 7 (todo F4).
5. Tag the repository as protocol version 1.0, with the state ("reviewed" or "unreviewed") in the tag message and in the README.
