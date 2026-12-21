# IndieMesh

IndieMesh is a research project for decentralized, transport-independent communication across heterogeneous radio and IP links.

IndieMesh and IndieMesh Lite share one protocol. Both are intended to originate, receive and relay traffic without a mandatory central controller.

## Status

Initial development. The reference implementation currently contains an experimental, allocation-free frame codec. It is not a secure networking implementation and MUST NOT be deployed for real communication.

## Goals

- Support Linux, Windows, macOS, BSD, Android, iOS and embedded platforms.
- Support independent multi-hop mesh operation using compatible radio links.
- Support text, Elektron Net transactions, sensor data, voice and files, subject to link capacity.
- Evaluate Tor and I2P integration over suitable IP-capable links.
- Research passive propagation and compatible, authorized external relay paths without relying on third-party devices.

## Build and test

```sh
cargo build --workspace
cargo test --workspace
```

See [IM-0001](doc/im-0001.md) for the initial protocol and architecture draft.
