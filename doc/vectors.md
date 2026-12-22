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
| Services record of A: hop limit 30, sequence 7, lifetime 90 s, two services (sixteen octets of `01` and of `02`), hops 0 | `041e000002040024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a020101010101010101010101010101010102020202020202020202020202020202a81419838ca8101049f2f51e03560a03be30aed01b25fa73d65fee19cd501ae4dfdb2c1fc110604baca25607d1b6d6e535924f0a3aae77202834f8955943400500` |
| Topic message of A: hop limit 30, topic id sixteen octets of `03`, sequence 9, payload `height 100` | `051e000002050024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c03030303030303030303030303030303000000090a68656967687420313030e0f4ffd1015f2a50a9f790ac262581b8a62404afa40ddc847ad221e2a264a1a38cb7008dd033a5112719b2734d30c6a7b6134307bd32cdb74b005e28e98d5c01` |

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
| Routed session data packet (kind 6) around a record of the octets `00 .. 01 aa bb` | `060000000000000001aabb` |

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

## Record stream over a datagram session (IM-0040)

Same test file. The identities are the seeds `01 x 32` and `02 x 32`, the handshake is the closed datagram handshake (the initiator knows the responder), and the entropy is the sequence in which octet `n` is `7n + 3` modulo 256, counting from 0 across all requests. A record of 1500 octets (octet `i` is `i` modulo 251) is queued over MTU 576 and leaves as three sealed datagrams; the receiver delivers the whole record and answers with one acknowledgement. Every datagram starts with the 8 octet record sequence number. The plaintext inside is a transport DATA or ACK packet whose payload begins with a fragment octet (1 more fragments follow, 0 last).

| Name | Hex |
| --- | --- |
| stream_first | `09b00ab64fba91f6ee73a7e2f85355b3ae395e7ae3b4b83ad68774933c0f1624` |
| stream_second | `d83ef30d462b8d1618485446fe6a06fa21541ce2697aaa55a527459ab37d3763f0a1f206694e18954c51f1690c022b845fec61acd81dd62c279c7b9799ce2c617a36a9ce88e35a6b1ec92ece13d70d61fad238ee84cb8afef302cc7f68bb2e946a4c8d6aa80f7ff0a8418ec3a48310aec827188317b3c0c288818b80bd9cda92b016f5391d0f0942afd02e8a9f4a3d9ca8c26438309211d937040777bb34c6cf` |
| stream_third | `f786421b4e716fda93825cb9b320dc6b5aada562fd6c43e52b75d353ce20b8fe3e1cf99874afe94c96c9c237c33b726ca1fc2500c4875fb6a40b45bbad28c325f7a0bcd4c347574da0084803e677575e97b8d4df41031d45797299536f3b25b3802cc3d1f234d27567547240ebb4307665965944c427725f8dc1b81dc555b97e` |
| stream_confirmation | `d03f2fd9da1ffdadec576e24264ef393` |
| stream_data | `000000000000000116de20cb6c3a5ba52cb7121480cc383ca42d5fa27d557992ddc9e4a94458ae3e813ca917edd9997acd1420d1615474c2c9c6ba561c00c97d61baf48d088834989c74d6b84ee78574b3b08741d4dbc62a27d9ab1a50562d216372042102f8c9ce5597da458f600f6ec0a9cf3ddb8db5865104a9767f88fbd74c2d504ea2a98d71bf4418a04896465f12d4ad8638cd9033e6a32eee2946fd8d0ec1dfc7fc3ba1b31b04c79dc5f3b1377d46d9d01b86b7cceb02e66bb7ad69c89667c00fe934a08a719ec544059de7b7eeb06402f4a6c56ba092e858e48b63d98b5d4bb2cf7274e32c4c983cac4c375740315323886dd77be4b86d088cc13486d44b610c3305b97386c7c40e2a381021b59d28e9ca81e709fc5bfdc2dd8a05304d9518f82237dae0e2075dd90a1ced7b56643a51687adb0fc32ccaec1bc84207b1adf424f44148aedf1bdcc29eeb1d6f0ab26b8f393e1debcc072461eb5f9004a409c15be93b40f0100ab3d87a920e44389de7257a5721a27fabfc55cc2457efb2e93ab77d18096a51ecdacb3ce0d8ed01514ab1c9769977ff81a5bdd312605345cfe74c0ae271c8d34e0ead941e748023b2f692328394722d3fbc43c50c582356a5df262e0e3303f5b7c89e7012a9ad7f62f2f45e86c96d93fa75f72b8518fe69c68fac1154bdacd9922d4a9c6688af0060171dfc4bb3a7db72fa6bd3803a19c514e8471d04f5ecce76204e54f13cc2dd84936ef6056e9f5edbf6d73bb3034ce9f1bb592f3c4ff376925ff6bc0e3984a3001054a25a43968a70e0b72b5fe045` |
| stream_data | `00000000000000029371bf29c2c7b3e5f3a2c51a277a09748b1c4f7814253ba4ae22e01d74965976942d6d49f819deb7500c53caa5f03966b9bf62914d45459c4c91b6fcd010dabef031725c74709de751d2b6e7bc136ea8611b1fe414109ebcd6b9030042380cac8d36c9bf796a41750abfb4d57296a229b547628f54861e8f4455696a9bc8996ea5ec1dae4bd358110c403f03f81253ad53a7a47ed5218e439cde3c7772e0cae385fb4763873bad171414c3fe08e4ae4b51c257858abcd15e0e47d514fda5a216185f8b4633a1b950c31d1aaf94efca10e8a90e12cb9d862e42b0306fa72c4a691ed2d86ab4580f2c219caa4b76a379d747970c004cee19e92563c8ea34a44717632458b60e26b40e4af75e5ff5127585917c5aa8a4b5a50101376ffbeea2bac3ebb4a63f97884c699f50f248034b86efa81508ddfbce966420b318d64e8f6070666fe6404b96a5af48a25438584d834fffa1769db4785704d7282cb211d37aaa0b1ec33daeb731061a9c6b28b1aeddc47b5dcab53cb82ded5120a3e9774a04eb06f517af368725a5a52031b2fb0faba17da615455f213b359c19ba4929691d4a01df90bf1552758b4eab4587690d6ecb11535a1efab482d8dd98ce4f11bb7b74329116e329f206682c1b3153a56ae6cfa4d8af44c5db1a4b972993166b854da001750e0313aece0833b0997d1db01c7ac7a94bf5837dbb0a91ff1b4fb19cf6090e2013d7c848f50047a71f42442ba255151a723fb6e1fa669b2f23465a4e4bd1fc170813071082e5371ee2a2d27329df688d68c892efc423` |
| stream_data | `000000000000000395f5592fb92c9a68e7ff5c4ab59fa83277df3195f6d544abb942db6f4fe72fc391f4da202c2e8269950ce3866c70591e2e916b1d788853b0c318ef9213759d82c25ddbe9ef911be31d7163868a710cb604005e66da18367bea8a6efea5064a54bba345171253d5ae4e961066d6d446a85730a659a8c5e1897dd662694e63f0c0c1e8f679213abd19ff1b032abe094423a1ece438f9729fd940de6c4db19b9103718af2b610a032b608dbd12b41b229f8f1e15f6725222ee45d26779360a0d8be9f37bfa88f641b7603696ad44bd8836abeae19edff4d2d0b51cc57ca5c9b5165d07cda8a7bb95d69c74a6d20d6c83b8abec4fd5d9f5ef67c5bec8a7c35daca2d05b44d98130ac3686adad926b6620bb02eea30a5a947cf3fa975d5cdbcc505a4b7ac9fe2fb7b01a0d734e09ce7578441432eb2699e6441d1be3b9e165d90dfc4092571c4f34516fbb8516febbf7c1595b4bc210614d9fed97ee77ecbdec56487f88c5d8e1bdb5195741861e17e70e44bc22b347d4a7115988b296f8a5d545816c2c34a220573474d698b31aa3c4cb36567634ff4fe514d020a64e9a905b6b70a589e3b7492c3e65adaa346fdd262` |
| stream_ack | `00000000000000017d5d24e6941a10692e5051666bb45f265a95c6803d3471eec3084a229de72be6cab00432bfc81f48f657a7eecb8106e6ad58142ac87d66` |

## Multipath groups (IM-0029, IM-0030)

Same test file. The exchange is a group creation between the identities of the seeds `01 x 32` (initiator) and `02 x 32` (responder). The entropy is the SHA-256 counter stream of the handshake vectors, restarted at block 100 for the initiator and block 200 for the responder, so each side draws its identifiers and challenges from its own sequence. The control records are 72 octets (layout in IM-0030): offer, reply, confirm, acknowledgment; confirm and acknowledgment repeat the reply except the kind octet. The fragments are the plaintext of IM-0029 records, before the carrier seals them, for the message `0123456789` with a chunk budget of 4: `IMP1`, the 16 octet group identifier of the initiator's outbound direction, the 16 octet fragment header (message identifier 1, total 10, chunk 4, index), then the data.

| Name | Hex |
| --- | --- |
| group_offer | `494d473101010000fad6d55d734ec2aa9b48137f983b316c00000000000000000000000000000000a3d493922af4703d982ef0c9c88c706b00000000000000000000000000000000` |
| group_reply | `494d473102010000fad6d55d734ec2aa9b48137f983b316cd695bb4581fca7a4820bc8cdab5113c8a3d493922af4703d982ef0c9c88c706b39b8d4b6ef354e62fb95d7881b36875f` |
| group_confirm | `494d473103010000fad6d55d734ec2aa9b48137f983b316cd695bb4581fca7a4820bc8cdab5113c8a3d493922af4703d982ef0c9c88c706b39b8d4b6ef354e62fb95d7881b36875f` |
| group_ack | `494d473104010000fad6d55d734ec2aa9b48137f983b316cd695bb4581fca7a4820bc8cdab5113c8a3d493922af4703d982ef0c9c88c706b39b8d4b6ef354e62fb95d7881b36875f` |
| group_fragment | `494d5031fad6d55d734ec2aa9b48137f983b316c49010000000000000001000a0004000030313233` |
| group_fragment | `494d5031fad6d55d734ec2aa9b48137f983b316c49010000000000000001000a0004000134353637` |
| group_fragment | `494d5031fad6d55d734ec2aa9b48137f983b316c49010000000000000001000a000400023839` |

## In-session reliable profile (IM-0011)

Same test file, same seeds and entropy as the open handshake vectors (counter restarted), reliable profile of the closed datagram handshake. The message is 60 octets (octet `i` is `i`), MTU 64, window 3, so it leaves as fragments of 24, 24 and 12 octets, each sealed as one record. The sender is polled at times 0, 1, 2, ..., the receiver answers each fragment with an acknowledgment (IM-0011 section 2), sealed with the receiver's own sequence numbers, which start at 1.

| Name | Hex |
| --- | --- |
| reliable_first | `7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51` |
| reliable_second | `7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae27f6affde7747750b0c2d82ed299394f053c2a71d56c67acde40e3ff3a3bb586e18fa7a1e619dc7454a416c49cdadf17633efe2f303489aa97f7cb153690b9cce0aca88b565dc5fa232e3dc7e34fa03f1a586b5952a8adbbad2d7bcee9d9c872e` |
| reliable_third | `cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a3c89d9d98f7e5a93e53e5a36c906d33499e0362b95d7f4c95404d64fda5590b62be85b972bc6d18255c28d125ae0f0323f9d0e58dc52aef7ea75a94f4721ac531b8daa94afcbedea2f2201d8dc1af944b7e63614fad087acf6eda934c7aacc348` |
| reliable_confirmation | `f0aacddba3c26c356a69f01f363a2096` |
| reliable_data | `0000000000000001f82ecb757ee8591a4f8d1300f21ca7b59ca7b6ca75670155f15993b1535003f9412b45c3e37231b36e8997444616221c8f5f463019bb9e60` |
| reliable_ack | `0000000000000001784eca08ae598539f81cdc55652261c014d8d47ba3af1dde8bd21dd6ca1c07fce741` |
| reliable_data | `0000000000000002f63ebb4ec38f487c284b0095c06c64e8afe7f957767f6f4ef0b21695face73bfacb0dfe171bef3fa2af393640cbfa7754c6a161e1475765d` |
| reliable_ack | `0000000000000002eb56de41b9167ea24f2442fd1265a0d1f583a4687d5d0d09d203252c4513f4030838` |
| reliable_data | `00000000000000034e8c308a7a22a7513cd766acd24edcc0c5c6a622c8ad8b9942199d32a6106725ceb42852773d540fca51faea` |
| reliable_ack | `0000000000000003ad121bbeccae1ca0ec4fdd53aa478b4f7b896f857ccb746097e047ddbd97d5d05148` |
