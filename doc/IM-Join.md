# Joining: a new platform or another implementation

What somebody needs to bring a new device, operating system or program into the network, and the rules that keep every platform the same and the network open and safe.

## 1. Open for everybody

A key pair and the documents are enough. There is no registration, no certificate, no server to ask and no list to be put on ([IM-Architecture](IM-Architecture.md#2-principles)). Nothing in a client may add one: no mandatory internet service, no account, no central block list, no store check inside the protocol. Each node decides locally whom it serves, forwards for or blocks, and that never binds another node. Identities are free, so limits count what cannot be made for free: bandwidth, airtime, memory and computation.

## 2. Safe by default

The same defaults hold on every platform; a client that changes one of them for its users says so in its documents.

- Everything between two nodes is encrypted and authenticated; the address is the key, so there is nothing to impersonate without it ([IM-Identity](IM-Identity.md)).
- A stranger can talk to you only as far as your rules admit; being a neighbour, being listed by a neighbour or being on a route grants no right. Contacts are what you added yourself; a shared secret from meeting in person makes a link stronger, never weaker.
- Relaying is on, the internet gateway is off, automatic updates are off, and an update is taken only when the owner authorized it ([IM-Releases](IM-Releases.md#2-release)).
- Names and lists that others tell you are hints; nothing is trusted because it was told.
- Radio is never used with an unknown profile or an unconfirmed band.

## 3. The way in

1. **Vectors first.** Decode and encode the pinned examples of [IM-Vectors](IM-Vectors.md); `tools/conformance/check.py` is an independent check that shares no code with the Rust crates.
2. **Links.** The open handshake, the records and the framing of the link you carry ([IM-Links](IM-Links.md)); radio carriers without IP are in [IM-Radio](IM-Radio.md).
3. **Frames and routing.** The application frames inside a session, the routing announcements and the services every node answers ([IM-Routing](IM-Routing.md), [IM-Applications](IM-Applications.md)).
4. **Discovery.** Beacons on every link class you have ([IM-Architecture](IM-Architecture.md#8-bootstrap-by-beacons)), so that nobody has to be told where to connect.
5. **Test.** Two of your nodes and one reference node, over every link you added, then the [device test](IM-Devicetest.md). A platform counts as supported only after that list passed on a real device.

## 4. One standard on every platform

Do not reimplement the logic; reuse it.

- **The core is one Rust program** (`no_std` where it has to be). A new platform is a thin layer: Android uses `im-mobile` (JNI), any other language can use the C library `im-capi` (`crates/im-capi/include`, `im_version()` tells which one), a desktop or router can run `indiemesh run` and talk to it over the control channel ([IM-Clients](IM-Clients.md#3-control-channel)), which is exactly what the Qt window does.
- **The same commands** (`im-simple`): every action of the simple and the expert mode is one command of the control channel, so a new window or a script offers the same things as the other apps.
- **The same texts:** one catalogue `i18n/*.json` for all platforms; a new language is one file ([IM-Clients](IM-Clients.md#1-simple-and-expert-mode)); `tools/strings.py` keeps them complete.
- **The same behaviour in the same words:** one address format (`<key>.indie`, `.anon` reserved), one contact link, one backup format, one update format. Another format for the same thing is a defect, not a feature.
- **Wire constants** that look like names (`IndieMesh/IM-00xx/...`) are part of the protocol and are never changed for branding.

## 5. Before you ship

- Vectors and conformance pass; `cargo test --workspace --all-features` passes if you build on the crates.
- The device test is done on the real thing, and what was not run is written down as not run.
- No claim beyond the tests: no anonymity, post-quantum or range promise the documents do not make.
- The licence and the documents travel with the program.
