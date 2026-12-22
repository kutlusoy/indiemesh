# IndieMesh: Routing wire vectors

Conformance vectors for IM-0034. They are executed by `crates/im-route/tests/vectors.rs`: the encoders must produce exactly these octets and the decoders must accept them. An independent implementation must do the same. The identities are Ed25519 keys derived from a 32 octet seed whose every octet is 1 (node A) or 2 (node B). Ed25519 signatures are deterministic, so the announcement is fixed.

| Name | Octets (hex) |
| --- | --- |
| Identity of A (IM-0004 encoding) | `0024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c` |
| Destination id of A | `4ed23fd6359db2962819c4e3d8fa6596` |
| Announcement of A (version 2): hop limit 30, sequence 7, lifetime 90 s, flags 3 (forwarding, gateway), nonce 0, hops 2, metric 230, path MTU 1200 | `011e000002010024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a00030000000000000000d390f32623d10926df848312b19b50904ac2131d68a6b50621bd3b733a2fd2ae05947ad12b1bc731f3080f8be9a9ba75aefef80463fea52eabc08e89f70ed9090200e604b0` |
| The same with work of at least 12 bits mined into the nonce | `011e000002010024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a000100000000000009324349412c96bcdb163061ed24cbb39cb1cf1b8675604be68e646b0384fdbbc9da89215f20ec24f14ce42648169f29fbe4ec64f1e9a539617c8d088c3e85debc050200e604b0` |
| Data frame from A to B, hop limit 31, payload `vector` | `001f00002b12cb01bc0d5ee1a3b92ce5f6ee396c4ed23fd6359db2962819c4e3d8fa6596766563746f72` |
| Error frame for destination B | `030100002b12cb01bc0d5ee1a3b92ce5f6ee396c` |

The signature covers the identity, sequence, lifetime, flags and nonce. The work is the number of leading zero bits of SHA-256 over `IndieMesh/IM-0034/v1/work:` and the signed fields that follow the signature label (version, kind, identity, sequence, lifetime, flags, nonce). Hops, metric and path MTU are rewritten by every relay and are not signed.

## Decoder robustness

Every decoder of untrusted input is run by tests against random and corrupted octets: the routing frames (`im-route`, wire and router), the application frames (`im-app::frame`), the gateway request and the SOCKS5 greeting and request. The tests assert that nothing panics and that table and queue bounds hold. They are deterministic and fast; they are not a replacement for coverage guided fuzzing, which remains open.

## Not covered yet

The group and multipath messages of IM-0029 and IM-0030.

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

## Fragmented datagram profile (IM-0009, IM-0010)

The same test file runs the fragmented profile with the same seeds and the same entropy stream (counter restarted): the three handshake flights, the confirmation and the sealed fragments of the message `0123456789` sent with an MTU of 44, which leaves four octets of payload per fragment and gives three records. The plaintext layout of a fragment is pinned separately by the golden vector in `fragment/tests.rs`.

| Message | Hex |
| --- | --- |
| fragment_first | `7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51` |
| fragment_second | `7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae216154326648c223779921064aa22cdbf72b5a2185d6a0e19a9207b875d7ac3f6dd5b58fffc05b9c130b8a2edb095d263ac370168575b488bbfa939b915c09b2edd21f1ad58bce39b395943ba5c6f2dfc5e4670a2d98e8b8e4685177547919154` |
| fragment_third | `cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a3a8ffd4fcba191d2a8f6e2310b89b6e2d5906a3ac2af3a3546d50635663bc9f7eef99152907e8147f08bd65087ca6711ecc21edde223f12e535d64490b25a057b4c088cf0cfc6f6e3e241ed4315a00d4d9f2d50fb5db76abc1b7f4379df8a9360` |
| fragment_confirmation | `f0aacddba3c26c356a69f01f363a2096` |
| fragment_record | `0000000000000001f82ecb757ee8591a4f8d1336f200a7b5ac9786faef1216f67a3c578a461cb70d9bf4b339` |
| fragment_record | `0000000000000002f63ebb4ec38f487c284b00a3c07064e883cbd57bef7b32b12b19197d38e75d93d4e0c9cf` |
| fragment_record | `00000000000000034e8c308a7a22a7513cd7669ad252dcc0cdcea1b96597e00bc983a269ed751f80ca03` |

## Application layer (IM-0037, IM-0041)

`crates/im-app/src/vectors.rs` pins the channel frames inside a session, the gateway request and status octets and the routed application packet. A frame is the kind (1 octet), the channel (4 octets, big endian) and the body. The service identifier is the first 16 octets of SHA-256 over `IndieMesh/IM-0037/v1/service:` and the service name. Mode codes: message 1, stream 2. Rejection reasons: no service 1, busy 2, refused 3. A routed packet is a kind octet followed by the body: 0 application datagram, 1 to 3 the three handshake messages, 4 and 5 the proof records, 6 session data; the handshake bodies are the octets of the open handshake vectors above.

| Name | Octets (hex) |
| --- | --- |
| Service identifier of `chat/1` | `fbe6265ea27a7db86fd4aee381216cbc` |
| Open: channel 1, service `chat/1`, stream mode, window 16384 | `0100000001fbe6265ea27a7db86fd4aee381216cbc0200004000` |
| Accept: channel 1, window 16384 | `020000000100004000` |
| Reject: channel 1, reason busy | `030000000102` |
| Data: channel 1, `hello` | `040000000168656c6c6f` |
| Credit: channel 1, 4096 | `050000000100001000` |
| Fin: channel 1 | `0600000001` |
| Reset: channel 1 | `0700000001` |
| Datagram: service `chat/1`, `ping` | `0800000000fbe6265ea27a7db86fd4aee381216cbc70696e67` |
| Route frame: `route` | `0900000000726f757465` |
| Gateway CONNECT 93.184.216.34:443 | `0101015db8d82201bb` |
| Gateway CONNECT [2001:db8::1]:80 | `01010220010db80000000000000000000000010050` |
| Gateway CONNECT `example.org`:443 | `0101030b6578616d706c652e6f726701bb` |
| Gateway status ok | `00` |
| Gateway status denied | `01` |
| Gateway status timeout | `05` |
| Routed application packet `datagram` | `00646174616772616d` |

## Address format (IM-0038)

`crates/im-core/tests/vectors.rs`. The identities are those of the seeds `01 x 32` (A) and `02 x 32` (B).

| Name | Text |
| --- | --- |
| address_a | `rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib` |
| address_b | `qe4xodvipulv6vvdkrtmgtd6ztfy3curwtxdpis56yhvxd6jwokmwayb` |
| host_a | `rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib.indie` |
| host_a_service | `chat-1.rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib.indie` |

## Identity backup (IM-0039)

`crates/im-backup/tests/vectors.rs`. The seed is 32 octets of `42`. The test entropy is the sequence `3, 10, 17, ...` (octet `n` is `7n + 3` modulo 256, counting from 0 across all requests of one run). The password file uses the password `correct horse` and the smallest accepted Argon2id parameters (19 MiB, 2 passes, 1 lane); the parameters are stored in the file. The shares are a 2 of 3 split.

| Name | Value |
| --- | --- |
| recovery_code | `qeaueqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqsqficwuz4n` |
| password_file | `494d424b010100004c000000000201030a11181f262d343b424950575e656c737a81888f969da4abb2b9c04cfe51e339b3cf4f0d463222fc9f689eef5a8ca5c16102434b22910b924ec3b774acd584020285c3006e8642d118e688` |
| share_1 | `qibadbmms6pkdkftxk6uit2wlfqgw4tvpqdq4eiyemvc2nb7y3e5bw7cqy5wrxcc` |
| share_2 | `qibafv6f6pqz7dn3vgtu4wdkoqdbairmh3envzhwqcjjzlvykfhx22yz7k6vobje` |
| share_3 | `qibagealey6xyz2kkfmeqvl6n4sdseq3acgznn5m4h5phwgf2xco74vzvpfjzefp` |

## Reliable transport packets (IM-0040)

`crates/im-link/tests/vectors.rs` (maximum record 100, pacing off). Packet kinds: DATA 1, ACK 2, PING 3, CLOSE 4. DATA is the kind, the 32 bit sequence number and the record. ACK is the kind, the next expected sequence number (4), the advertised window (2) and a 256 bit selective bitmap (32 octets) in which bit `i` (octet `i / 8`, bit `i % 8` counted from the least significant) marks sequence `next + 1 + i`. The sequence shows two records sent, the first lost, a selective acknowledgement, the cumulative acknowledgement after the first arrives, a keepalive ping and the close.

| Name | Octets (hex) |
| --- | --- |
| data_0 | `010000000068656c6c6f` |
| data_1 | `0100000001776f726c64` |
| ack_selective | `020000000000400100000000000000000000000000000000000000000000000000000000000000` |
| ack_cumulative | `020000000200400000000000000000000000000000000000000000000000000000000000000000` |
| ping | `03` |
| close | `04` |

## Open datagram handshake with Retry (IM-0036)

The same test file, same seeds and entropy stream (counter restarted), plain datagram mode. The Retry is for the address text `192.0.2.1:4000` at the time 1 000 000 ms with the cookie secret `11 x 32`. A Retry is the tag 1, the time bucket (4 octets, big endian, time divided by 60 000 ms) and a 16 octet cookie. The first message is repeated behind the 20 octet cookie prefix (the bucket and the cookie). The record is a sealed `vector` with sequence number 1 in the first 8 octets.

| Message | Hex |
| --- | --- |
| datagram_retry | `0100000010ada283168a148c8505a385192c87c0ca` |
| datagram_first_with_cookie | `00000010ada283168a148c8505a385192c87c0ca7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51` |
| datagram_second | `7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae23ffc3c00566f1e6bb40ffc21d616c85e1721823f0ca882b7313e8d0003a80201` |
| datagram_third | `cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a351136736380d80316334acf4179385255754f119f51b31fcb0f2d1e085b68484` |
| datagram_initiator_proof | `4ea8987bd577d9eba18c6685759ebe3ee12133b8181cc366bd02320b39c05f3414f8b56b84d877dc9de42f2d17f756b8891297faa5f4fa3d7d93be70997a191bc2ada4c23dd31a4ba6b1fd89756cb8ec8d0b45e5b226747e1c4b763e04c7b9231b3eac17ee04969baa9d90c483015c920f8407a37522` |
| datagram_responder_proof | `99f03977f57af6676233fca3e84e676e04b92ce4aead8989b34122abb54ddb20451234707d29e494ee884be734fa4bbbf7c88f38d129f2fa36117b12f444fd62e78b9997a1257549e3a86288fa6a7df8c0ed109242343168aea49231a80d582473f4d0abe7367eb0e40cdbb05293a4c965641a1af9f0` |
| datagram_record | `0000000000000001c74aa801119a74bcc17ce52eec3c1a2708c2fb7bb683` |
