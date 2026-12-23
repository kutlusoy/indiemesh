# IndieMesh

An alternative network that works without the internet. Any program can reach any other over cable, wireless or radio. It is open to everybody, needs no permission and has no central authority, so nobody can stop it. A node that offers a service is reached by its `.indie` address, which is its key. Every host is a server and a relay; some hosts also bring the internet in as gateways.

The design and the review of its scope are in [IM-0052](doc/im-0052.md). The open points are in [doc/todo.md](doc/todo.md).

**Status:** early development. The implementation has not been independently audited and MUST NOT be used for real communication yet.

## How it fits together

| Part | Crate | Document |
| --- | --- | --- |
| Identity, `.indie` address, local trust | `im-core` | [IM-0004](doc/im-0004.md), [IM-0038](doc/im-0038.md), [IM-0033](doc/im-0033.md) |
| Open handshake and sessions | `im-session` | [IM-0036](doc/im-0036.md), [IM-0009](doc/im-0009.md) to [IM-0011](doc/im-0011.md) |
| Links: TCP, UDP with reliable transport | `im-link` | [IM-0040](doc/im-0040.md), [IM-0015](doc/im-0015.md) |
| Beacons, discovery | `im-discovery` | [IM-0052](doc/im-0052.md) section 5 |
| Routing, service records, topics | `im-route` | [IM-0034](doc/im-0034.md), [IM-0051](doc/im-0051.md) |
| Node, bridge, gateway, mailbox, names | `im-app` | [IM-0037](doc/im-0037.md), [IM-0041](doc/im-0041.md), [IM-0051](doc/im-0051.md) |
| Backup and recovery of the key | `im-backup` | [IM-0039](doc/im-0039.md) |
| Simple mode, desktop node and window, Android app | `im-simple`, `im-desktop`, `im-mobile`, `platform/` | [IM-0044](doc/im-0044.md), [IM-0047](doc/im-0047.md), [IM-0048](doc/im-0048.md), [IM-0049](doc/im-0049.md) |
| C ABI | `im-capi` | [IM-0037](doc/im-0037.md) |
| Radio mesh | planned | [IM-0050](doc/im-0050.md) |

The principles are in [IM-0035](doc/im-0035.md), the wire format freeze in [IM-0043](doc/im-0043.md), versions and releases in [IM-0045](doc/im-0045.md).

## Build and test

```sh
cargo test --workspace --all-features --locked
cargo build --workspace --all-features --locked
```

The workflow [CI](.github/workflows/ci.yml) runs on every push and creates no files. The workflow [Release](.github/workflows/release.yml) builds every file when a version tag is pushed. Android: [platform/android/README.md](platform/android/README.md).

## License

MIT, see [LICENSE](LICENSE). Code of other projects is not copied into this repository; the evaluation of NoModem (AGPL) is in [IM-0046](doc/im-0046.md).
