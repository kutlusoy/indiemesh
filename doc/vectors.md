# IndieMesh: Routing wire vectors

Conformance vectors for IM-0034. They are executed by `crates/im-route/tests/vectors.rs`: the encoders must produce exactly these octets and the decoders must accept them. An independent implementation must do the same. The identities are Ed25519 keys derived from a 32 octet seed whose every octet is 1 (node A) or 2 (node B). Ed25519 signatures are deterministic, so the announcement is fixed.

| Name | Octets (hex) |
| --- | --- |
| Identity of A (IM-0004 encoding) | `0024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c` |
| Destination id of A | `4ed23fd6359db2962819c4e3d8fa6596` |
| Announcement of A: hop limit 30, sequence 7, lifetime 90 s, flags 3 (forwarding, gateway), hops 2, metric 230, path MTU 1200 | `011e000001010024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a00037cf667beb30bbb0b75e21a3ff6042cd6c8b71d8a64a5f9cd778594d6107f3774330b6dde85a9f1b53b41ce32196edad80ffe504ddf4f64c2bd526c8d34abe00a0200e604b0` |
| Data frame from A to B, hop limit 31, payload `vector` | `001f00002b12cb01bc0d5ee1a3b92ce5f6ee396c4ed23fd6359db2962819c4e3d8fa6596766563746f72` |
| Error frame for destination B | `030100002b12cb01bc0d5ee1a3b92ce5f6ee396c` |

The signature covers the identity, sequence, lifetime and flags. Hops, metric and path MTU are rewritten by every relay and are not signed.

## Decoder robustness

Every decoder of untrusted input is run by tests against random and corrupted octets: the routing frames (`im-route`, wire and router), the application frames (`im-app::frame`), the gateway request and the SOCKS5 greeting and request. The tests assert that nothing panics and that table and queue bounds hold. They are deterministic and fast; they are not a replacement for coverage guided fuzzing, which remains open.

## Not covered yet

Noise handshake transcripts (they need fixed ephemeral keys in the test build), record encodings and the fragment and group messages of IM-0010 and IM-0029.
