# Request for an outside review

What the project asks of a review team, in what order, and what is still open. It covers the whole project; security comes first. The README says it plainly: nobody outside the project has audited this code yet, and it must not be used for anything that has to stay secret or safe until this review is done.

Contents: [1 The project in one paragraph](#1-the-project-in-one-paragraph); [2 What we ask for](#2-what-we-ask-for); [3 Security questions by area](#3-security-questions-by-area); [4 Other areas](#4-other-areas); [5 Open points that need the review](#5-open-points-that-need-the-review); [6 Decisions that are ours, not the reviewers'](#6-decisions-that-are-ours-not-the-reviewers); [7 How to build, test and read](#7-how-to-build-test-and-read); [8 What we do not claim](#8-what-we-do-not-claim); [9 What we expect back](#9-what-we-expect-back).

## 1. The project in one paragraph

IndieMesh is a network that works without the internet and without anyone's permission: phones, PCs, Raspberry Pi class boards and small radio devices (ESP32, ESP-NOW, later LoRa) find each other, authenticate each other by key and carry messages, files and programs end to end, over Wi-Fi, cable or radio. Some nodes have internet and may share it. The address is the key (`<address>.indie`); there is no registry, no certificate authority, no server that must exist. The rules every change is measured against are in [Architecture](IM-Architecture.md#2-principles): permissionless, no global authority, local choices only, limits that do not depend on identity (identities are free). The core is `no_std` Rust (about 56 000 lines in 14 crates, 314 tracked files), with thin Android (Java), Qt and command line layers.

## 2. What we ask for

1. **A security review of the design and of the code**, as specified in section 3. This is the main request.
2. **Physical validation** with real hardware (REV-V1, section 5), which no desk review can replace.
3. **A look at the whole**: whether the parts fit the stated aim, whether the documents match the code, whether anything is larger than it needs to be (the project wants to stay small and plain).

Please start with sections 3 and 8. A finding that says "this claim in the document is not true" is as valuable as a bug.

## 3. Security questions by area

Threat model in short: the attacker controls the network between nodes (can read, drop, replay, inject, reorder), may run many identities for free, may run relays and gateways, may be a neighbour on the same radio channel, may steal a device, and may try to make a node spend memory, CPU, airtime or battery. The attacker does not break the standard primitives. Anonymity against a global observer is **not** claimed (section 8).

| Area | Where | What we want checked |
| --- | --- | --- |
| Identity and addresses | `im-core`, [Identity](IM-Identity.md) | Ed25519 identity from a seed, the 35 octet address with checksum, the `.indie` host form and its parsing, confusion between forms, domain separation labels (`IndieMesh/IM-00xx/...`). |
| Open handshake | `im-session`, [Links](IM-Links.md#2-open-handshake) | `Noise_XX_25519_ChaChaPoly_SHA256` with the identity binding proof; the stateless Retry cookie for UDP (no state and no DH before the cookie verifies); downgrade, replay, reflection, amplification; pending handshake bounds. |
| Contact secret (PSK) | `im-session`, [Links](IM-Links.md#41-shared-secret) | `XXpsk2` for contacts, `IKpsk2` on radio; the renewal of the secret after every session (the earlier one is kept for one more session); crash safety of the state on both sides; what an attacker learns from a failed run. See REV-S2. |
| Session and transport | `im-session`, `im-link` | AEAD framing, counters and replay windows, rekeying, the reliable stream over UDP (windowing, pacing, fragment reassembly), records per poll, resource use by a hostile peer. |
| Routing | `im-route`, [Routing](IM-Routing.md) | Signed announcements with proof of work, distance vector with a feasibility rule, forwarding, the lying-neighbour and black-hole cases, announcement floods and the verification budget, services and topic messages, the simulator's coverage. |
| Routed sessions | `im-app` (`node`), [Routing](IM-Routing.md) | Open handshake over relays, the identity learned must hash to the dialled destination, pending handshake slots (16) and how far spoofed sources can delay new sessions. |
| Gateway and proxy | `im-app` (`gateway`, `socks`), [Applications](IM-Applications.md#4-gateway) | Destination policy (ports 80 and 443, no private addresses by literal or by name), per client limits, the PC daemon offering a gateway to contacts only, SOCKS5 on loopback, host name parsing (`service.address.indie`, petnames), sessions ending when the offer is switched off. |
| Local bridge and services | `im-app` (`bridge`), `im-desktop` | `expose` and `dial`, who may use a service (contacts or everybody), a service for everybody pointing only at this device, the admit callback per identity. |
| Applications | `im-app` (`chat`, `file`, `room`, `book`, `names`) | Sealed chat records, file offers (ids, limits, resets, partial files), rooms and their proofs, the address book and peer exchange (what a node passes on, what counts as verified, poisoning), name claims. |
| Backup and restore | `im-backup`, [Identity](IM-Identity.md#4-backup-and-recovery) | Recovery code, the protected file (`IMBK`, Argon2id with the parameters in the document, ChaCha20-Poly1305), Shamir shares over GF(256), the sealed key on each platform (DPAPI, Secret Service, macOS Keychain, Android Keystore; a sealed file where none exists), file permissions. |
| Updates | `im-update`, `im-relay` (`trial`), [Radio](IM-Radio.md), [Releases](IM-Releases.md) | One scheme: a 113 octet manifest with an HMAC tag made with the owner's secret, for boards and programs alike; version floor, failed candidate floor, chunk and image checks, trial boot and rollback, the policy (automatic update off by default, boards and Linux programs only over the air, Windows, macOS and Android only a notice). The owner secret storage and the flasher. |
| Radio | `im-radio`, `im-relay`, [Radio](IM-Radio.md) | The compact handshake (K2), the pieces layer for small frames (K3), airtime and duty cycle behaviour, region setting, the dongle protocol, what a neighbour on the channel can do. |
| C ABI | `im-capi` | Pointer and length handling, no panic across the boundary, handle lifetime (the header documents the thread rule), queue bounds. |
| Decoders of untrusted input | all, `fuzz/` | Twelve fuzz targets run in CI for 30 seconds each; please run them longer and name decoders that are not covered. |
| Build, release, supply chain | `.github/workflows`, [Releases](IM-Releases.md), `platform/android` | Pinned actions and toolchains, dependency set and versions (`Cargo.lock`), reproducibility, signing steps and the protected environment `android-release`, the firmware flasher. |

Two internal reviews exist and show what has been looked at and what was accepted: [2026-12-21](security-review-2026-12-21.md) and [2026-12-22](security-review-2026-12-22.md). They are not a substitute for an outside one. Findings there marked "accepted" are open to challenge.

## 4. Other areas

- **Correctness against the documents.** Every document under `doc/` names its reference code and tests. Please tell us where text and code disagree. [Vectors](IM-Vectors.md) hold pinned wire vectors that the tests execute (`python3 tools/conformance/check.py` checks that the documents and vectors agree).
- **Privacy honesty.** [Anonymity](IM-Anonymity.md) lists what the network hides today (content) and what it does not (who talks to whom, who is on which radio channel, beacons in the clear). The cell layer is a design only, not built; we ship it only after review (M2).
- **Usability and clarity of the simple mode**, in the sense of [Clients](IM-Clients.md): is anything in the screens misleading about what is protected? The page "What you offer" is the new place where a person switches on relaying, sharing internet, the local proxy and programs.
- **Size and need.** Please say what you would remove. The project wants a small core and no feature that nobody needs.

## 5. Open points that need the review

These are the open items of [the work list](todo.md) that depend on people or on hardware. Each is needed before a 1.0 tag.

| Item | What is needed |
| --- | --- |
| REV-V1 physical validation (P0) | Two standalone relays between two nodes with the path enforced and checked in the route statistics; offline two hop chain with byte identical payload; failover when a relay is removed and restored; IP to ESP-NOW through host, dongle and relay; heap, stack, flash, airtime, CPU, throughput, latency, a 24 hour soak; range steps. Stage by chip, start with one board; a chip not tested is not promoted. See [Device test](IM-Devicetest.md). |
| REV-V2 release gate | Fixes for the review findings with cross transport regression tests, physical multi-hop and failover shown, release key custody defined and verified, long fuzz runs from a kept corpus, signed builds. |
| REV-U updates | The hardware part: bootloader rollback and the failure gate on every chip; a real board run of the owner secret flow. The host failure model is built (`crates/im-relay/tests/failure.rs`). |
| REV-S2 | The decision between per session renewal of the contact secret and one stable secret per contact with explicit re pairing (section 6); the reviewers' view on crash safety of the renewal. |
| REV-Q1 and the post quantum draft | Whether the stated scope is right: no general claim without a reviewed key agreement; HQC only with a stable reviewed library; no custom hash chain signatures; LMS only with crash and clone safe state. Whether the contact secret on LoRa and the hybrid for strangers on IP are sound ([Post quantum](IM-PostQuantum.md)). |
| M2 cell layer | Review of the design before any code ships ([Anonymity](IM-Anonymity.md#4-cell-layer)): frame kind 6, layer keys, padding, rendezvous through service records, and the claim "no relay learns both ends". |
| K2 compact radio handshake | Pinned vectors and an outside look before the wire freeze. |
| Wire freeze | Everything under `IM-Vectors` and the frame kinds, handshake patterns and manifest formats; please tell us what you would change now rather than after the freeze. |
| Device runs | Two phones and a PC ([device test](IM-Devicetest.md)); the ARM programs on Raspberry Pi and OpenWrt (built in CI, not yet run on a board); the gateway to a real web site; IPv6 beacons on a real network; two radio islands over a bridge. |
| Usability | A test with five people. |
| Release signing | Android developer verification and the release key, installers and signed builds ([signing guideline](../platform/android/guideline-distribution-and-signing.md)). |

## 6. Decisions that are ours, not the reviewers'

Reviewers may and should advise on these, but the project owner decides:

- Per session renewal against one stable secret (REV-S2).
- The scope of any post quantum claim (REV-Q1) and whether to wait for a stable library.
- The 1.0 tag and publishing.
- Anything that would limit who can join: the network stays open and permissionless; no proposal that needs an authority, a registry or a block list at protocol level can be adopted.

## 7. How to build, test and read

```
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features            # the big crate is im-app (a few minutes)
python3 tools/conformance/check.py               # documents against vectors
python3 tools/strings.py check                   # the 12 language catalogue
cd fuzz && cargo +nightly fuzz run <target> -- -max_total_time=600
```

Firmware (no board needed to build): `cd firmware/relay && cargo build --release --locked --target riscv32imc-unknown-none-elf --no-default-features --features esp32c3` with the pinned toolchain; boards and flashing in [firmware/dongle/README.md](../firmware/dongle/README.md). The Qt program builds with CMake in `platform/desktop/qt`; the Android app with Gradle in `platform/android` (CI builds and runs it on an emulator).

Reading order for a security review: [Architecture](IM-Architecture.md), [Identity](IM-Identity.md), [Links](IM-Links.md), [Routing](IM-Routing.md), [Applications](IM-Applications.md), [Radio](IM-Radio.md), [Post quantum](IM-PostQuantum.md), [Anonymity](IM-Anonymity.md), [Releases](IM-Releases.md), [Vectors](IM-Vectors.md).

## 8. What we do not claim

- No protection against traffic analysis: who talks to whom, who is near whom and which relays carry a flow can be seen by a global or local observer. Beacons are unsigned and in the clear.
- No post quantum security today. The primitives are classical; the draft says what is planned and what is not.
- No NAT traversal. Internet links need an address someone can dial.
- The gateway shows its operator the client identity and the destination.
- Boards have not been run in the field; the firmware builds and passes host tests, nothing more.
- A stolen unlocked device gives away its identity; the sealed key helps against file copies, not against a logged in attacker.

## 9. What we expect back

For each finding: the area (section 3), the file or document and line, a short description, a way to reproduce it or a reason why it holds, the effect, and a suggested fix if you have one. Please rate each as: must fix before 1.0, should fix, or note. Please say what you looked at and what you did not, so that the gaps are known. We will publish the report in `doc/` with our answer to each finding, as was done for the internal reviews.
