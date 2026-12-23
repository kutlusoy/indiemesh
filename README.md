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
| [IM-Releases](doc/IM-Releases.md) | Versions, releases and the wire format freeze |
| [IM-Vectors](doc/IM-Vectors.md), [todo](doc/todo.md) | Test vectors for other implementations, open work |

## License

MIT, see [LICENSE](LICENSE).
