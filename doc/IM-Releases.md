# Versions, releases and the wire format freeze

How versions are numbered, how releases are built and what is frozen when.

Contents: [1 Versions](#1-versions); [2 Release](#2-release); [3 Workflows](#3-workflows); [4 Wire format freeze](#4-wire-format-freeze).

## 1. Versions

Every program has a version `MAJOR.MINOR.PATCH`, kept in one file:

| Program | File | Shows in |
| --- | --- | --- |
| Libraries, C library, desktop programs | `VERSION` | every crate (`Cargo.toml`, `Cargo.lock`), `im_version()`, `indiemesh --version` |
| Android app | `platform/android/VERSION` | `versionName`, the line under the title; version code is `MAJOR * 1000000 + MINOR * 1000 + PATCH` |

The two move independently. The protocol version ([section 4](#4-wire-format-freeze)) is a third number, derived from neither. `tools/version.py` is the only way to change them (`set core 0.2.0`, `set android 0.1.1`, `check`); `check` runs in CI and fails when a crate, the lock file or the Android build disagrees with its file. A change of the wire format raises MINOR before 1.0 and MAJOR after; a fix raises PATCH; Android version codes only grow.

## 2. Release

Pushing a tag `v<version>` (for example `v0.0.3`) starts `release.yml`; it can also be started by hand with the version as input. **The tag is the version**: the number is written into the build on the runner, so nothing is committed for a release. The workflow:

1. checks the tag (`MAJOR.MINOR.PATCH` with an optional `-suffix`), that no release of it exists, and waits up to four hours for every `CI` check of the commit to pass (it stops after ten minutes if the commit has no CI run at all, and goes on without the macOS check if every other check passed and macOS has not finished after fifteen more minutes; a failed macOS check still stops it);
2. creates a draft release and builds one job after the other:
   - the program alone, `indiemesh` with `VERSION`, `README.md` and `LICENSE`: Linux arm64 and armv7 (static musl builds for Raspberry Pi class boards and routers with OpenWrt or DD-WRT that have an ARM CPU, cross built with `rust-lld`) and macOS arm64 and x86_64. Routers with a MIPS CPU are not covered (no stable Rust target); the C library is not released (build it from source, `crates/im-capi`, CI tests it);
   - desktop apps with the Qt window: Linux x86_64 and arm64 (a folder with the Qt libraries beside the program, no Qt needed on the machine), Windows x86_64 (`windeployqt`), with `licenses/` (LGPL-3.0, GPL-3.0, Qt notice). They contain the `indiemesh` program too. macOS has no desktop archive yet (needs signing and notarisation);
   - the ESP32 boards, **one file** `indiemesh-esp32-<version>.zip` for every system: `README.txt` (what to do and which file belongs where), the flasher for each system (`indiemesh-flasher.exe`, `indiemesh-flasher-linux`, `indiemesh-flasher-macos`: one small window, written in Rust, no Python and no other tool needed), `images/` with `relay-<chip>.bin` (a **standalone** node, 4 MB flash) and `dongle-<chip>.bin` (an **antenna** for a PC or phone) for the ESP32-C2, C3, C5, C6 and C61, `update/` with the plain app images that updates are signed over, and the settings template `relay.conf.example` (a `relay.conf` made from it, laid beside the flasher, is written to a standalone board). The Linux run builds everything and the Windows and macOS runs only add their flasher to the same file. Plug in the board and start the flasher: it finds the board on the USB ports, shows which chip it is, asks what the board should become (standalone or antenna) and, after the board is ticked as erasable, writes the matching image and the settings;
   - Android: the signed APK and, with the release key, the app bundle for Google Play;
   - the last job writes one `SHA256SUMS` with every file and attaches it;
3. publishes when every build succeeded. A tag with a suffix (`v0.0.3-rc1`) and any release signed with the test key is a **pre-release**. If a build fails, the draft stays for inspection.

**Android signing.** The full steps (key, developer verification, store channels, checklist) are in the [signing guideline](../platform/android/guideline-distribution-and-signing.md). With the release key in the environment `android-release` (secrets `ANDROID_KEYSTORE_BASE64`, `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`, variable `ANDROID_CERT_SHA256`) Gradle signs the APK and bundle and the fingerprint is checked; that key is the one registered with Google. Without it the build uses the public test key `platform/android/app/test-signing/indiemesh-test.jks`, the file is named `-testkey.apk` and the release is a pre-release. A release made with the test key must not be used for distribution or registration. iOS is not part of the release (no wrapper yet).

**Update keys and signing.** Updates over the air ([IM-Radio](IM-Radio.md#9-standalone-esp32-relay-goal-after-10)) are accepted only with signatures of release keys that every build pins. The keys are listed in `update-keys.txt` (one line per holder, the position is the key index; `threshold` signatures out of at most three are needed, so no single holder can release; `tools/update_keys.py check` runs in CI and refuses test keys, repeats and a threshold that does not fit). `release.yml` hands the list to every build as `IM_UPDATE_KEYS` and `IM_UPDATE_THRESHOLD`; while the list is empty no build takes any update. Ceremony: each holder makes their own key on a machine of their own, offline (`cargo run -p im-update --example sign -- keygen`), keeps the seed (a hardware token or a paper copy in a safe, not on a networked disk) and sends only the public line, which is added by a reviewed change. To release, the first holder runs `sign IMAGE VERSION TARGET BOARD OUT INDEX:SEED`, passes `OUT` on, and the others run `cosign OUT INDEX:SEED` until the threshold is met; `check OUT KEYS THRESHOLD` verifies the result before it is published. The versions must go up, and a lost key is replaced by a change to the list in a release that enough other holders signed. The Android app signing key is a different key and has no part in this.

**One key per holder, not per version.** A holder keeps one key for years. What a signature covers is one release: the manifest holds the version, the chip, the hash list and the image hash, so a signature of one version is of no use for another. A board only takes a version higher than the one it runs (the floor), so an old signed image cannot be replayed. A fresh key for every version (one-time signatures that chain to the next key) was considered and left out: somebody would have to hold the next key in advance, which brings back a single holder, and a board that missed a release could not follow the chain.

**Boards far away.** A board with two neighbours for life gets its update when one of them holds the image: it takes it from any neighbour, checks everything itself and cannot be forced, rolled back (the version floor) or fed a forged image; a neighbour can only withhold it, and the board then keeps working on its old version (the wire stays compatible). Boards update by themselves by default (`auto_update = yes`), because a board has no screen for the owner to confirm; `auto_update = no` turns it off. Its trial is confirmed by time, not by neighbours, so a bridge with few contacts does not roll back wrongly. Keys: a board only trusts the list it was built with, so a board that missed one or more releases still accepts the next image if enough of its own keys signed it. For that, a change of holders **adds** keys first (the new list is the old one plus the new keys, at most eight) and the release is signed by at least the threshold of keys that older boards know; keys are dropped only for a lost or stolen key, accepting that boards that are behind need the release that drops it as a stepping stone, which carriers keep.

**Signing the board images of a release, step by step.** The release zip `indiemesh-esp32-<version>.zip` holds the plain images in `update/relay-<chip>.app.bin`; they are built reproducibly, so every holder can rebuild and compare the hash before signing. Then:

1. The first holder unpacks the zip and runs `tools/sign_release.sh sign UNPACKED_ZIP VERSION OUT INDEX:SEED` (VERSION like `0.1.1`; it becomes the number `major*10000 + minor*100 + patch`, which must be higher than the running one). That writes `OUT/relay-<chip>.manifest` and a copy `OUT/relay-<chip>.bin` for every chip.
2. The folder `OUT` goes to the next holder, who runs `tools/sign_release.sh cosign OUT INDEX:SEED`; and so on until the threshold of `update-keys.txt` is met. Check one with `sign check OUT/relay-esp32c3.manifest KEYS THRESHOLD`.
3. One holder packs `OUT` as `indiemesh-update-<version>.zip` and attaches it to the release (`gh release upload TAG indiemesh-update-<version>.zip`). Those are the only extra files: one zip with a manifest and an image per chip.

How the images reach the boards: the owner of any PC or phone that has release keys in its build downloads `indiemesh-update-<version>.zip`, and gives the manifest and image of the board kind to the program (`update-carry relay-esp32c3.manifest relay-esp32c3.bin`, or both files in the folder `carry/` of the data folder). The program announces them to the boards around it, each board checks signatures, version and hashes itself and installs with trial and rollback. A Linux program or board that hears the announcement of its own kind fetches without any step. Nothing has to be flashed again, and nobody has to be near every board: one carrier in radio reach of one board is enough. A board that got the image serves it on after its restart and announces it, so an update spreads from board to board; the first board needs a source in reach: a carrier, or a program of its own kind that holds the image.

**Reproducible images.** The ESP32 images are built from the tag in the fixed folder `/build/indiemesh` with the pinned toolchain, `--locked` and the paths of the checkout, the cargo registry and the toolchain replaced (`build.sh`), so the same source gives the same bytes; the Windows package takes the images of the Linux build instead of building its own. `tools/reproduce.sh [chip]` builds twice from a clean copy and compares the app images (they match). Anybody can build the tag the same way and compare the hash of `relay-<chip>.app.bin` with the one that was signed. The programs for the desktop and the phone are not reproducible yet.

**Steps.** Wait for green CI on the commit; `git tag v0.0.3 && git push origin v0.0.3`; review the published release. Tagging and publishing are the maintainer's decision.

## 3. Workflows

| File | Name | Does |
| --- | --- | --- |
| `ci.yml` | CI | The only workflow that runs on a push (and by hand). Core (static ARM programs for boards and routers, format, Clippy, tests on Linux, Windows and macOS, C interface smoke test, bare-metal build, vectors, version and string checks), Android (JNI libraries, debug and release APK with the public test key, emulator test), Desktop (Qt window on Linux and Windows, run offscreen). Creates no files for download. |
| `release.yml` | Release (all platforms) | The only workflow that creates files. Started by a tag `v*` or by hand; requires green CI on the commit and does not repeat the tests. Its jobs start with `Release:` so the check can tell them from the checks it waits for. |

The jobs of `CI` run side by side, so a run takes as long as its slowest job (Android with the emulator, the Windows Qt build); a failed job does not stop the others; a newer push cancels an older run.

## 4. Wire format freeze

Until 1.0 every format may change. Another implementation, a long lived deployment or a stored backup needs formats that stay readable. Nothing is frozen by this document; it says what freezing means, lists the formats with their state and sets the conditions for protocol version 1.0.

### 4.1 What freezing means

1. A frozen format is a name plus a version; its octets are fixed by the specification and the pinned vectors in [IM-Vectors](IM-Vectors.md), which are normative. Breaking a vector without a new version is a defect.
2. A change that makes old and new octets differ is a new version, introduced next to the old one, never in place of it.
3. Bounds (queue sizes, timeouts, quotas) are local policy and not frozen; only what two implementations must agree on is.
4. Frozen does not mean audited; the review is a separate condition (4.4).

### 4.2 Where the version lives

- **Suite version:** the Noise prologue `IndieMesh/IM-0036/v1` of the open handshake. Both ends bind it into the handshake hash, so peers on different suites cannot complete a session. Everything inside an authenticated session (application frames, routed frames, the reliable transport) is covered by it. A change to any of those that is not backward compatible bumps the prologue.
- **Per format:** routing announcements carry a version octet (now 2); the gateway request one (1) with a service name ending in `/1`; backup files and the recovery code a format octet; addresses a version octet (1); domain labels contain `v1`.
- Application frames (kinds 1 to 10) and transport packets (DATA, ACK, PING, CLOSE) carry no version of their own; the suite version protects them. No version octets are added, since they would cost octets on every record on radio links.

### 4.3 Inventory

| Format | Specification | Version carrier | Vectors | State |
| --- | --- | --- | --- | --- |
| Peer identity encoding | [Identity](IM-Identity.md#1-identity) | type octets | yes | candidate |
| Address text and binary | [Address](IM-Identity.md#2-address) | version octet 1 | yes | candidate |
| Backup: recovery code, file, shares | [Backup](IM-Identity.md#4-backup-and-recovery) | format octet, labels `v1` | yes | candidate |
| Destination identifier | [Routing](IM-Routing.md#1-decision-and-model) | label `v1` | yes | candidate |
| Routing announcement | [Routing](IM-Routing.md#1-decision-and-model) | version octet 2 | yes, with and without work | candidate (changed 2026-12-22 for the work nonce) |
| Routing data and error frames | [Routing](IM-Routing.md#1-decision-and-model) | routing header kind | yes | candidate |
| Address book payload (frame kind 10) | [Address book](IM-Routing.md#9-address-book-and-peer-exchange) | suite version | unit test | candidate |
| Open handshake (Noise XX, proofs) | [Open handshake](IM-Links.md#2-open-handshake) | prologue `v1` | yes | candidate |
| Stateless Retry and cookie | [Open handshake](IM-Links.md#2-open-handshake) | tag octet, label `v1` | yes | candidate |
| Datagram, fragmented, reliable profiles; fragment messages | [Records](IM-Links.md#3-records) | profile in the handshake | yes | candidate |
| Reliable transport packets | [Reliable stream](IM-Links.md#6-reliable-stream-over-udp) | suite version | yes | candidate (ACK changed 2026-12-22, 256 bit field) |
| Application frames | [Applications](IM-Applications.md#1-interface-and-addresses) | suite version | yes | candidate |
| Routed session packets | [Routing](IM-Routing.md#1-decision-and-model) | suite version | yes | candidate |
| Gateway request and answer | [Gateway](IM-Applications.md#4-gateway) | version octet 1 | yes | candidate |
| C ABI | [Applications](IM-Applications.md#1-interface-and-addresses) | `im_abi_version` 1 | C smoke test | separate: ABI, not wire |

"Candidate" means no known reason to change it, not that it was reviewed.

### 4.4 Conditions for protocol version 1.0

In this order:

1. Every format above has pinned vectors another implementation can reproduce.
2. The wire-touching open questions are decided or explicitly left to a later version (4.5).
3. A second, independent implementation, or at least a differential test against the vectors, exists and ran, even a small one in another language. `tools/conformance/check.py` already covers routing, application, address and transport formats and the complete open handshake (a from-scratch Noise XX, both proofs, the first record); the datagram profiles, the Retry cookie, fragments, reliable layers, backup and the address book payload are not covered yet.
4. A review of the formats by someone who did not write them. Without one the release is called "frozen, unreviewed" and must not be offered for real communication.
5. The deprecation rule (4.6) is written.

### 4.5 Decisions for 1.0

Decided on 2026-12-22 (the address book frame on 2026-12-23); each can be reopened until the tag exists.

1. **Strict decoding is the extension rule.** A receiver rejects an unknown version, kind, flag and a non-zero reserved octet. Extending a format means a new version or kind, never a repurposed reserved field; old nodes drop what they do not understand and lose nothing else. Senders write zero into reserved fields.
2. **Compact announcement: later.** The 129 octet announcement does not fit very slow LoRa; a compact form is a later announcement version and changes neither data header nor sessions.
3. **Route privacy: later.** The 36 octet data header shows source and destination to relays. The hiding layer ([Cell layer](IM-Anonymity.md#4-cell-layer)) is a separate kind in the application layer, so no 1.0 header changes for it, but it must be decided before the freeze whether it ships.
4. **Application frame header stays at five octets** (kind and 32 bit channel); lengths come from the record.
5. **Reliable transport stays as pinned**, including the 256 record acknowledgement field; a wider span is a new packet kind.
6. **Work function stays as pinned** (hash, label, leading zero bits); the schedule of bits is local policy; a different function is a new announcement version.

### 4.6 Deprecation rule

1. A format version is **current**, **accepted** or **removed**; a new version arrives as current and the previous becomes accepted.
2. Senders emit the current version, unless the peer is known to understand only an older one (learned from a rejected attempt, never from a claim in a message).
3. Receivers accept the current and every accepted version. Removing one needs a release that announces it and at least 12 months before the removal.
4. Nobody can force a removal on the network; every node decides locally what it accepts. The rule fixes only what a release of this repository does.
5. A version with a known security break (a forgeable signature, a recoverable key) is removed without delay and the notes say why.
6. The suite version follows the same rule. A session never downgrades, and a failed handshake never retries with an older suite on its own.

### 4.7 Steps

1. Vectors for the formats still missing them, one commit per format (todo F1).
2. The independent implementation (todo F2), extended to the profiles listed in 4.4.
3. Write the strict decoding rule into [IM-Routing](IM-Routing.md#1-decision-and-model) and [IM-Applications](IM-Applications.md#1-interface-and-addresses).
4. Request the review (todo E3).
5. Tag protocol version 1.0 with the state ("reviewed" or "unreviewed") in the tag message and the README.
