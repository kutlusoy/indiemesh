# IndieMesh

IndieMesh is a research project for decentralized, transport-independent communication across heterogeneous radio and IP links.

IndieMesh and IndieMesh Lite share one protocol. Both are intended to originate, receive and relay traffic without a mandatory central controller.

## Status

Initial development. The reference implementation currently contains an experimental, allocation-free frame codec, authenticated-sequence replay bookkeeping, bounded session-path bookkeeping, and an experimental Ed25519 peer identity profile. No authenticated session protocol is implemented. It is not a secure networking implementation and MUST NOT be deployed for real communication.

## Goals

- Support Linux, Windows, macOS, BSD, Android, iOS and embedded platforms.
- Support independent multi-hop mesh operation using compatible radio links.
- Support arbitrary application payloads through datagram, stream and deferred-delivery interfaces, subject to link capacity.
- Evaluate Tor and I2P integration over suitable IP-capable links.
- Research passive propagation and compatible, authorized external relay paths without relying on third-party devices.

## Build and test

```sh
cargo build --workspace
cargo test --workspace
```

See [IM-0001](doc/im-0001.md) for the initial framing draft, [IM-0002](doc/im-0002.md) for the transport and security architecture, [IM-0003](doc/im-0003.md) for peer discovery and multipath transport, and [IM-0004](doc/im-0004.md) for the peer identity profile.
