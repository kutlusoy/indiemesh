# IndieMesh

**A network that works without the internet.**

IndieMesh lets phones, laptops and small radio devices find each other and talk directly, over Wi-Fi, cable or radio. No provider, no account, no server in the middle. Everybody can join, nobody can switch it off.

> **Status: early development.** It has not been audited by outsiders. Do not use it for anything that must stay secret or safe yet.

## What you get

- **Messages and programs without the internet.** Chat, share files or run your own small services. Any program can use the network, not only one app.
- **Every device helps.** Each installed node also passes traffic on for others, so the network grows with its users. Some nodes have an internet connection and can share it as a gateway.
- **Your address is your key.** A node that offers something is reached at an address ending in `.indie`. Nobody hands out these addresses and nobody can take them away.
- **Private by design.** Everything is encrypted from end to end. Today the network hides what you send but not who talks to whom; the plan for more is in [IM-Anonymity](doc/IM-Anonymity.md).
- **Nothing to set up.** Nodes on the same network find each other by themselves and connect without asking.
- **Lose your phone, not your identity.** You can save your key as a code or file and restore it on a new device.

## Try it

**Android:** download the app from the [releases](https://github.com/kutlusoy/indiemesh/releases) page, open it, press *Start*. Add a friend by exchanging addresses.

**Windows and Linux:** install the desktop app from the same page. It runs a small background service and a window; the command `indiemesh` does the same from a terminal.

In *Simple mode* you see only your contacts and one status line. *Expert mode* shows links, services and limits.

## Devices

A node is one program, so it runs on more than phones and PCs. Status is meant honestly: *works* has been run, *possible* should work but nobody has tried it, *planned* needs firmware or hardware that is not built yet.

| Device | Role | Status |
| --- | --- | --- |
| Android phone | Endpoint and relay while it is on; background service | works (app) |
| Windows or Linux PC | Endpoint, stationary relay, window or `indiemesh` in a terminal | works |
| Raspberry Pi (3 and newer) or any small ARM Linux board | Always-on relay at home or on a roof, no screen: `indiemesh run`, `indiemesh relay on` | static program in the release (arm64 and armv7); builds in CI, not yet run on a board |
| Router with OpenWrt, DD-WRT or similar and an ARM CPU | Relay on the router that already has Wi-Fi and cable: copy the static program, start it | same file as the Pi; untested, memory use not measured. Older MIPS routers are not covered |
| ESP32 (ESP-NOW, no router and no internet) | Standalone, fully automatic relay on a battery or solar panel: power on and it is part of the network | firmware builds in CI (relay, ESP-NOW, identity in flash, settings and updates over the air with trial and rollback); flashed with one small window program from one zip per release ([boards and flashing](firmware/relay/README.md)). Planned for 1.0 only after a test on real boards (memory, signature time, current). **Not run on a board yet**; the parts list (board, antenna, battery and panel, case) is in [IM-Radio](doc/IM-Radio.md#9-standalone-esp32-relay-goal-after-10) |
| ESP32 or similar with a LoRa board | Long range links of kilometres, very slow | planned (firmware K4) |
| USB radio dongle on a PC or phone | Adds ESP-NOW (later LoRa) to a device that has none | firmware builds in CI for ESP32-C2, C3, C5, C6 and C61 ([boards and flashing](firmware/dongle/README.md)); the flasher (double click on Windows) finds and flashes the board. The desktop program finds a dongle and links to the node it hears (up to 4 neighbours per dongle). Not yet run with a real board |

Typical set-ups:

- **Home mesh without the internet:** two phones and a PC on one Wi-Fi find each other by themselves. Nothing else is needed.
- **Neighbourhood backbone:** a few Raspberry Pis or routers with `relay on`, placed high, linked by cable or a Wi-Fi bridge. Phones in reach join without setup.
- **Off grid:** ESP32 LoRa relays on solar power between villages, a phone with a dongle as the entry. Not buildable yet; the design is in [IM-Radio](doc/IM-Radio.md).
- **Internet gateway:** one node with an internet connection can share it; see [IM-Applications](doc/IM-Applications.md).

Before you rely on a device class, read [IM-Radio](doc/IM-Radio.md) and [the device test list](doc/IM-Devicetest.md).

## Build from source

You need Rust (stable).

```sh
cargo test --workspace --all-features
cargo build --workspace --release
```

The Android app has its own instructions: [Android](platform/android/README.md); the desktop window is built from `platform/desktop/qt`.

## Documentation

For people who want to know how it works. Every document covers one area.

| Document | Content |
| --- | --- |
| [IM-Architecture](doc/IM-Architecture.md) | The idea, the principles and the scope |
| [IM-Identity](doc/IM-Identity.md) | Keys, `.indie` addresses, trust, backup and recovery |
| [IM-Links](doc/IM-Links.md) | How two nodes connect and exchange encrypted data |
| [IM-Routing](doc/IM-Routing.md) | How data finds its way across several nodes |
| [IM-Applications](doc/IM-Applications.md) | How programs use the network, the gateway to the internet |
| [IM-Anonymity](doc/IM-Anonymity.md) | What is hidden today and what is planned |
| [IM-Radio](doc/IM-Radio.md) | LoRa, ESP-NOW, Bluetooth and other carriers without IP |
| [IM-Clients](doc/IM-Clients.md) | The apps: simple and expert mode, desktop, Android |
| [IM-Devicetest](doc/IM-Devicetest.md) | A checklist to try the apps on real devices |
| [IM-Releases](doc/IM-Releases.md) | Versions, releases and the wire format freeze |
| [IM-PostQuantum](doc/IM-PostQuantum.md) | Draft: quantum resistant identity and handshake from hashes and symmetric keys, with measurements |
| [IM-Vectors](doc/IM-Vectors.md), [todo](doc/todo.md) | Test vectors for other implementations, open work |
| [Review request](doc/Review-Request.md) | What an outside review should look at, and what is still open |
| [Review response](doc/Review-Response.md) | What was done about each finding of the December 2026 review, and what stays open |

## License

MIT, see [LICENSE](LICENSE).
