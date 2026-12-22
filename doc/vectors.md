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

## Open handshake (IM-0036)

`crates/im-session/tests/vectors.rs` runs the open handshake with identities from the seeds `01 x 32` (initiator) and `02 x 32` (responder) and a fixed entropy stream: block `n` is SHA-256 of the ASCII text `im-session test entropy` followed by `n` as 8 octets big endian, `n` counting from 0, one block per 32 octets requested. The ephemeral keys of both sides come from that stream in the order in which the Noise implementation requests them. The test pins the octets of the first message (32), the second (96), the third (64), both proof records and a first application record (`vector`) sealed by the initiator. An implementation that supplies the same ephemeral keys must produce these octets; the signatures are deterministic.

| Message | Hex |
| --- | --- |
| first | `7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51` |
| second | `7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae2ead38b711fd5460d193605c0b12eb14bc947fc186ef57c245775e0cb2e298e4f` |
| third | `cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a34b49ffdcb5e0332f8a21fca111a5551416cd49ff1730af6c5982a32aa02833e3` |
| initiator_proof | `4ea8987bd577d9eba18c6685759ebe3ee12133b8181cc366bd02320b39c05f3414f8b56b84d8024e72f0d8bcfbc6ecef5047c42671ec5608cc4545a782d13fe76e252a56319cd6cb19a5f458186855d2cde5af4cbe82b6f0e97b704a4ad8d66ae457d7794f029b9217ae3e737e260b2359943026bb3b` |
| responder_proof | `99f03977f57af6676233fca3e84e676e04b92ce4aead8989b34122abb54ddb20451234707d29d40fbf5140d9176dff1b0971fb104c247972684f53f5b2e9c99f55ea4a7f19ada14037c58b4a9b0d3e8419d3c8592022f9cb20559c825f2185fd2cdbed29c938383942004fa9d9e6763f010c4196addd` |
| record | `c74aa801119a0a33e0a983b630c33de126fd61c52c90` |
