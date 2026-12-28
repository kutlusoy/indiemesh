# IndieMesh

**The network nobody can switch off.**

Phones, laptops, small boards and radios find each other and talk directly: over Wi-Fi, cable or radio. No provider, no account, no server in the middle. Every device that joins makes the network bigger and stronger. Where one node has internet, it can share it with the rest.

> **Status: release candidate, not audited.** It has not been reviewed by outsiders and has not run on real radio hardware or on direct phone-to-phone links yet. Do not use it for anything that must stay secret or safe.

## Why you will like it

- **Works where nothing else does.** Chat, send files and pictures, run rooms and your own small services with no internet at all.
- **Open for everybody.** Anyone can join, nobody asks permission, nobody can throw you out. Your address is your key, ending in `.indie`: nobody hands it out and nobody can take it away.
- **Every device helps.** Each node passes traffic on for others. Long distances are crossed by many small steps, over ESP32 relays, Raspberry Pis, routers or phones.
- **Private from end to end.** Everything is encrypted. Contacts you met in person get an extra shared secret on top.
- **Nothing to set up.** Nodes in reach find each other and connect by themselves. New people can send you a hello with a personal message, even when you can only reach each other over the air.
- **Lose your phone, keep your identity.** Save your key as a code, a file or in parts among friends.
- **Light and simple.** A clean messenger-style app for everyone, an expert mode with full control for those who want it.

## Try it

**Android:** download the app from the [releases](https://github.com/kutlusoy/indiemesh/releases), open it, press *Start*, add a friend by QR code, link or nearby.

**Windows and Linux:** install the desktop app from the same page. **Mac:** the `indiemesh` program from the same page, run in the terminal; a window app is built on request and is not notarised. It runs a small background service and a window; `indiemesh` does the same in a terminal.

## Devices

A node is one program, so it runs almost anywhere. *Works* has been run, *builds* is tested in CI but not on the real thing yet.

| Device | Role | Status |
| --- | --- | --- |
| Android phone | Endpoint and relay while on, background service; direct links without a router are off by default and not run on a device | works |
| Windows or Linux PC | Endpoint or stationary relay | works |
| Mac | `indiemesh` in the terminal, with the radio dongle for radio; a window app on request, not notarised | builds |
| Raspberry Pi, ARM Linux board, OpenWrt router (ARM) | Always-on relay, no screen: `indiemesh run` | builds |
| ESP32 (C2, C3, C5, C6, C61, S3) | Standalone battery or solar relay over ESP-NOW, updates over the air ([boards](firmware/relay/README.md)); the S3 is new and not run on a board yet | builds |
| USB radio dongle (ESP32-C2, C3, C5, C6, C61) | Adds radio to a PC ([dongle](firmware/dongle/README.md)) | builds |
| LoRa board | Links of kilometres, very slow | planned |

Typical set-ups: a **home mesh** of phones and a PC on one Wi-Fi; a **neighbourhood backbone** of a few Pis or routers on roofs; **off grid** relays on solar between villages; an **internet gateway** that shares one connection. Details and honest limits: [IM-Radio](doc/IM-Radio.md), [device test](doc/IM-Devicetest.md).

## Build from source

You need Rust (stable).

```sh
cargo test --workspace --all-features
cargo build --workspace --release
```

Android: [instructions](platform/android/README.md). Desktop window: `platform/desktop/qt`.

## Documentation

| Document | Content |
| --- | --- |
| [IM-Architecture](doc/IM-Architecture.md) | Idea, principles, scope |
| [IM-Identity](doc/IM-Identity.md) | Keys, `.indie` addresses, trust, backup |
| [IM-Links](doc/IM-Links.md) | Connecting two nodes, encryption, shared secrets |
| [IM-Routing](doc/IM-Routing.md) | Finding a way across many nodes |
| [IM-Applications](doc/IM-Applications.md) | Chat, files, rooms, contact requests, services, gateway |
| [IM-Anonymity](doc/IM-Anonymity.md) | What is hidden today, what is planned |
| [IM-Radio](doc/IM-Radio.md) | LoRa, ESP-NOW and other carriers without IP |
| [IM-Clients](doc/IM-Clients.md) | The apps: simple and expert mode |
| [IM-Devicetest](doc/IM-Devicetest.md) | Checklist for real devices |
| [IM-Join](doc/IM-Join.md) | Bring a new platform or implementation into the network |
| [IM-Releases](doc/IM-Releases.md) | Versions, releases, wire format freeze |
| [IM-PostQuantum](doc/IM-PostQuantum.md) | Draft: protection against quantum computers |
| [IM-Vectors](doc/IM-Vectors.md) | Test vectors for other implementations |
| [todo](doc/todo.md) | All open points before 1.0 |

## License

MIT, see [LICENSE](LICENSE).
