# IndieMesh: Routing wire vectors

Conformance vectors for [Routing Design](IM-Routing.md#1-decision-and-model). They are executed by `crates/im-route/tests/vectors.rs`: the encoders must produce exactly these octets and the decoders must accept them. An independent implementation must do the same. The identities are Ed25519 keys derived from a 32 octet seed whose every octet is 1 (node A) or 2 (node B). Ed25519 signatures are deterministic, so the announcement is fixed.

| Name | Octets (hex) |
| --- | --- |
| Identity of A ([Identity](IM-Identity.md#1-identity) encoding) | `0024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c` |
| Destination id of A | `4ed23fd6359db2962819c4e3d8fa6596` |
| Announcement of A (version 2): hop limit 30, sequence 7, lifetime 90 s, flags 3 (forwarding, gateway), nonce 0, hops 2, metric 230, path MTU 1200 | `011e000002010024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a00030000000000000000d390f32623d10926df848312b19b50904ac2131d68a6b50621bd3b733a2fd2ae05947ad12b1bc731f3080f8be9a9ba75aefef80463fea52eabc08e89f70ed9090200e604b0` |
| The same with work of at least 12 bits mined into the nonce | `011e000002010024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a000100000000000009324349412c96bcdb163061ed24cbb39cb1cf1b8675604be68e646b0384fdbbc9da89215f20ec24f14ce42648169f29fbe4ec64f1e9a539617c8d088c3e85debc050200e604b0` |
| Data frame from A to B, hop limit 31, payload `vector` | `001f00002b12cb01bc0d5ee1a3b92ce5f6ee396c4ed23fd6359db2962819c4e3d8fa6596766563746f72` |
| Error frame for destination B | `030100002b12cb01bc0d5ee1a3b92ce5f6ee396c` |
| Services record of A: hop limit 30, sequence 7, lifetime 90 s, two services (sixteen octets of `01` and of `02`), hops 0 | `041e000002040024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a020101010101010101010101010101010102020202020202020202020202020202a81419838ca8101049f2f51e03560a03be30aed01b25fa73d65fee19cd501ae4dfdb2c1fc110604baca25607d1b6d6e535924f0a3aae77202834f8955943400500` |
| Topic message of A: hop limit 30, topic id sixteen octets of `03`, sequence 9, payload `height 100` | `051e000002050024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c03030303030303030303030303030303000000090a68656967687420313030e0f4ffd1015f2a50a9f790ac262581b8a62404afa40ddc847ad221e2a264a1a38cb7008dd033a5112719b2734d30c6a7b6134307bd32cdb74b005e28e98d5c01` |

The signature covers the identity, sequence, lifetime, flags and nonce. The work is the number of leading zero bits of SHA-256 over `IndieMesh/IM-0034/v1/work:` and the signed fields that follow the signature label (version, kind, identity, sequence, lifetime, flags, nonce). Hops, metric and path MTU are rewritten by every relay and are not signed.

## Decoder robustness

Coverage guided fuzzing (`fuzz/`, cargo-fuzz and libFuzzer, nightly Rust) runs twelve targets: the routing frames, the application frames, addresses and identities, invitations and introductions and revocations, sealed messages and the compact handshake and retry packets, serial dongle messages and beacons, address book payloads and name claims and room invites, backup codes and shares, the update transport (manifests, announcements, questions and answers, the records a board keeps in flash), the open datagram handshake with one damaged, cut, doubled or replayed flight (a damaged flight is never accepted, the real one still goes through, an established session carries traffic) and the datagram and fragment traffic of an established session (records lost, doubled, damaged and out of order open only once and only as what was sent; fragments in any order complete only as the message that was sent) and the stream handshake (TCP and routed sessions, with and without a shared secret, one of five messages damaged: it ends the handshake, an intact one gives two sessions that carry traffic). The chat records are the application frames already covered. `cargo +nightly fuzz run <target>` in `fuzz/` starts one; CI runs each for 30 seconds on every push, and a crash fails the build. Not yet covered: long runs (hours) with a kept corpus.

Every decoder of untrusted input is also run by tests against random and corrupted octets: the routing frames (`im-route`, wire and router), the application frames (`im-app::frame`), the gateway request and the SOCKS5 greeting and request. The tests assert that nothing panics and that table and queue bounds hold. They are deterministic and fast; they are not a replacement for coverage guided fuzzing, which remains open.

## Not covered yet


## Open handshake (Open Link Handshake Profile)

`crates/im-session/tests/vectors.rs` runs the open handshake with identities from the seeds `01 x 32` (initiator) and `02 x 32` (responder) and a fixed entropy stream: block `n` is SHA-256 of the ASCII text `im-session test entropy` followed by `n` as 8 octets big endian, `n` counting from 0, one block per 32 octets requested. The ephemeral keys of both sides come from that stream in the order in which the Noise implementation requests them. The test pins the octets of the first message (32), the second (96), the third (64), both proof records and a first application record (`vector`) sealed by the initiator. An implementation that supplies the same ephemeral keys must produce these octets; the signatures are deterministic.

| Message | Hex |
| --- | --- |
| first | `7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51` |
| second | `7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae2ead38b711fd5460d193605c0b12eb14bc947fc186ef57c245775e0cb2e298e4f` |
| third | `cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a34b49ffdcb5e0332f8a21fca111a5551416cd49ff1730af6c5982a32aa02833e3` |
| initiator_proof | `4ea8987bd577d9eba18c6685759ebe3ee12133b8181cc366bd02320b39c05f3414f8b56b84d8024e72f0d8bcfbc6ecef5047c42671ec5608cc4545a782d13fe76e252a56319cd6cb19a5f458186855d2cde5af4cbe82b6f0e97b704a4ad8d66ae457d7794f029b9217ae3e737e260b2359943026bb3b` |
| responder_proof | `99f03977f57af6676233fca3e84e676e04b92ce4aead8989b34122abb54ddb20451234707d29d40fbf5140d9176dff1b0971fb104c247972684f53f5b2e9c99f55ea4a7f19ada14037c58b4a9b0d3e8419d3c8592022f9cb20559c825f2185fd2cdbed29c938383942004fa9d9e6763f010c4196addd` |
| record | `c74aa801119a0a33e0a983b630c33de126fd61c52c90` |

## Open handshake under a shared secret (Open Link Handshake Profile, post-quantum draft)

The same test file, same seeds, secret `07 x 32`, `Noise_XXpsk2_25519_ChaChaPoly_SHA256` with the same prologue (see [IM-Links](IM-Links.md#41-shared-secret)). The entropy blocks are taken in the order they are asked for: 0 initiator static key, 1 the nonce of the hint (its first 4 octets), 2 initiator ephemeral key, 3 responder static key of the first read (which only finds the secret and is discarded), 4 responder static key, 5 responder ephemeral key. The first message is `e` and the sealed hint (4 octets nonce, 4 octets `SHA-256("IndieMesh/IM-0053/v1/psk-hint:" || secret || nonce)`), 56 octets in all; the others have the sizes of the plain handshake. `psk_next` is `SHA-256("IndieMesh/IM-0053/v1/psk-next:" || secret || handshake hash)`. The handshake bytes are unchanged by the removal of the renewal; a node no longer stores `psk_next`, the value stays as a check of the handshake hash and of the session under the secret.

| Message | Hex |
| --- | --- |
| psk_first | `e8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce2501ca04099baf3a2810c65a02c391c74af` |
| psk_second | `006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60bea62487a5edbe22af6284286e0adc72e95f825e589e9f61315c905165f319a5c` |
| psk_third | `319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa88c528ab3638fda78333f0a1ef0e25498d687746f9a7a993e4bfe85a4ab6f2591` |
| psk_initiator_proof | `0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e24efd388f146f62975a3481e2fa91eab34e5412363f0d84c643300c429b6477a51935613e13f41e82f58a99ab64d4a58be4a60e85ea4ea9cd9c6c567c10a0dc8f8771e2a9d93abb94eabb47bc6345bf28` |
| psk_responder_proof | `8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcafe502c6ec004d69a64de11e02a4c9e2767fec4e1c709f93ccba14dc279e943f79a6689f01559cdb45e60abf0d3ad95de7856d1c9b182cb14ea0c6e3312eda284cdf447abdf018b9109f71250571c898aa` |
| psk_record | `f7f645eb6a3c4b019f0ba44190522a2cb226c8561b60` |
| psk_next | `7a0c8c30280bf1ffbc0a749471b8c527322e66fbd00a624cff44dde22769a7d7` |

## Compact radio handshake under a shared secret (Compact Radio Link Profile, post-quantum draft)

Seeds as above, secret `07 x 32`, `Noise_IKpsk2_25519_ChaChaPoly_SHA256`, prologue `IndieMesh/IM-0036/v1/compact`, the static keys are the X25519 forms of the identities (the Ed25519 secret scalar: SHA-512 of the seed, first 32 octets, clamped). The first message is the suite octet `01` and the 96 octet message. Entropy block 0 is the initiator ephemeral key, block 1 the responder ephemeral key (the responder reads the first message twice but generates no key for the first read). `compact_psk_next` is derived as in the open handshake from the handshake hash.

| Message | Hex |
| --- | --- |
| compact_psk_first | `0146209134864fc8472924a25a584e302f3ed3f654c111a52fdd6dd98b0167444175990af7259066f63495c6b9970a59bc07c177ce3ef71976788744ffd7def38a5fc67ba8b105615fbd1081ac254a39f46429421224d2c066f413def714f7482d` |
| compact_psk_second | `7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a5187a0ad05275327eefcdc889b72ab6188` |
| compact_psk_next | `773e3902d26d7a2b55653124294573227c4e32e32b2948ef5bc3fc87dad5e0ed` |

## Open datagram handshake under a shared secret (Open Link Handshake Profile, post-quantum draft)

As the stream handshake under a secret, with the prologue `IndieMesh/IM-0036/v1/datagram`, the proof label `IndieMesh/IM-0036/v1/datagram/channel-binding:` and the Retry of the plain datagram vectors; the proof records are sealed with nonce 0 of their direction. The first message behind the cookie is 20 + 56 octets.

| Message | Hex |
| --- | --- |
| datagram_psk_first_with_cookie | `00000010ada283168a148c8505a385192c87c0cae8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce250d9f248becffcb1473009b7eb4423b860` |
| datagram_psk_second | `006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60b0c11f29a375d0287da59d13f1631167d162f725456be85a14cc697140df043f3` |
| datagram_psk_third | `319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa881aa63c70d410871a63a4c0bf4ec6a41f3a188a9470653eaa80c44a241cfce2b` |
| datagram_psk_initiator_proof | `0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e2bda5526ce3bc70837d2fa83c42dde480649c0f1f559c59f0a5864ebbdafa27119965cbaa78fe20204266b8a9c6321caa265418277cf22ef040b6ef626e25328702075b90f5841421c7421065da9424a5` |
| datagram_psk_responder_proof | `8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcaf952dc07901e1d8c2b29e14dfbf2f4cda21a4b9e6aa9f778ce46317b02411cdd6aa21d3e121fb8f4589090ccd55c2a25aad4736ceced8007ccfc1a322d207c34d63029049763e9b1b55779eaa0485fa9b` |
| datagram_psk_next | `cb94173f701b720f156ac7d2243d303f545d04217706d6294aa75b5c738f04f5` |

## Fragmented and in-session reliable handshakes under a shared secret (Open Link Handshake Profile, post-quantum draft)

The datagram handshake under the secret `07 x 32` with the prologue `IndieMesh/IM-0036/v1/fragmented` or `.../reliable`, the proof label `IndieMesh/IM-0036/v1/fragmented/channel-binding:` or `.../reliable/channel-binding:`, and the entropy order of the stream handshake. The first message is shown without a cookie.

| Message | Hex |
| --- | --- |
| fragmented_psk_first | `e8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce25032e5b9dce5f9d189ae4537b78041f17a` |
| fragmented_psk_second | `006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60bbda3163663d1faeabdb130c1ff3d4f2b47c26de626c7698b41ac7fe8a66a8ed5` |
| fragmented_psk_third | `319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa8bb875baeb1ab2daef57fcc55d67e16a3a6e7f6d8d3dad436ed79009e5e2cb41d` |
| fragmented_psk_initiator_proof | `0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e295855c527aebb9d7eb2d4bc57ae5d3e77e358d8bd53775f75bc634609dc403c9cc63dd86616f77f9a5f53a323730142b794cec914237727e4fccafe76c36118f231b6b8a37912de571ccddd88aa3112c` |
| fragmented_psk_responder_proof | `8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcaffc95ef4d58b6fc3995bccfbc93e3230dabc22fa32cff4535b31cb98503e62de4d766fcd5b4f824900ffab8c8b65d37a9b7f9624e48c7f29c974ac575e7a98b4264a6ce9fbc4b1d3abe1f1396d7fa67d0` |
| fragmented_psk_next | `0a0f9ff5ad4adabd65947789ff3bc70c18d4f5666ecd0d2d661797ee6747e216` |
| reliable_psk_first | `e8f21f0e5e8255931aee2b5e688587f50c889c65684a92fe36ff00d40cb9232cc55283534c8ce250345a523318278a121f926162af1f6ff0` |
| reliable_psk_second | `006d881887c877d532209b638548bcebd37a3e855c6fdfbff2eca4de64b3b5073384f18fcd80712e60a276e8231f5b75f5f5f0f6886332b4a4c7e1138a09a60b57f2ac52d8a2db8cfac24a483bb71c878474023dd87718cdd555afff64d06ea1` |
| reliable_psk_third | `319ef4bb630f2fe0eedda82cdaee205a0a0935c149b1092f9ef914583f8c6aa86655adf2db7e24d097000b46aadee0adeddcdf0532e089878130dd39c4c7f9b5` |
| reliable_psk_initiator_proof | `0aecc2a0043868fa2b22170fd1cc55496ef3eb6cf64ee472689f8f4e56dd5ceb9bb80712e3e257fb6ddc58aade4edac9b953682d9bf9e4b1a715b9a21873d0ed9b078630868e2e48ec1e66c65ee99738c466d82a457b3ec45794a791eb6fa613048131794b8a543af10febc9cfd2227500a0c0767422` |
| reliable_psk_responder_proof | `8f04e34888ffda5fcd8672df70035616f7f571bf7af0a57d8ca4316d8b118c942fadb82bfcaf6910f85caee1dd0e767ab607cec5c2f51d40ad7e06c6b993282604c458b5e43a406d6f96e5c69c27331806c27b8ddb34be7cccbe8e6b567f4cbd02035002bc4280861b9f339cbc4ae780df160e2ee83a` |
| reliable_psk_next | `7601373fc3a78a176e2b7be5eeefb1ec2267f5af5b4e2e2de97448b47006dcf6` |

## Fragmented datagram profile (Authenticated Datagram Sessions, Bounded Authenticated Fragmentation)

The same test file runs the fragmented profile with the same seeds and the same entropy stream (counter restarted), fragmented mode of the open handshake: the sealed fragments of the message `0123456789` sent with an MTU of 44, which leaves four octets of payload per fragment and gives three records. The plaintext layout of a fragment is pinned separately by the golden vector in `fragment/tests.rs`.

| Message | Hex |
| --- | --- |
| fragment_record | `0000000000000001f82ecb757ee8591a4f8d1336f200a7b5ac9786faef1216f67a3c578a461cb70d9bf4b339` |
| fragment_record | `0000000000000002f63ebb4ec38f487c284b00a3c07064e883cbd57bef7b32b12b19197d38e75d93d4e0c9cf` |
| fragment_record | `00000000000000034e8c308a7a22a7513cd7669ad252dcc0cdcea1b96597e00bc983a269ed751f80ca03` |

## Application layer (Application Interface, Application gateway)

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

### Chat and rooms

File records ([Files and pictures](IM-Applications.md#37-files-and-pictures-in-chat)) are version 1 and kind 1 OFFER (id 8, size 4, SHA-256 32, name length 1, name), 2 ACCEPT, 3 REFUSE or 4 DONE (id 8, offset 4); the rows below pin OFFER, ACCEPT and DONE.

Pinned by the same file ([Chat](IM-Applications.md#36-chat), rooms). Identities A and B come from the seeds `01 x 32` and `02 x 32` (38 octets each as in the routing vectors). The room has id `03 x 16`, key `04 x 32`, end 60 minutes after 2026-01-01 and name `Hike`. A tag is the first 16 octets of HMAC-SHA256 under the room key over the label and the fields, in order. Records of a chat channel are version 1, kind 1 (text: id 8, time 8 in milliseconds, length 2, text) or kind 2 (ack: id 8); room records are version 1, kind 1 JOIN (room id 16, tag), 2 MSG (room id 16, message id 8, time 8, length 2, text) or 3 JOINED (room id 16, tag); the opener of a room channel is the smaller identity.

| Name | Octets (hex) |
| --- | --- |
| Service identifier of `indiemesh/chat/1` | `859d5f7ffcfe87fda3c18347be18a98c` |
| Service identifier of `indiemesh/room/1` | `52eeebc6f1aec44efc15d795efb7e469` |
| Chat text: id `07 x 8`, time 1800000000000, `hello` | `01010707070707070707000001a3185c5000000568656c6c6f` |
| Chat ack: id `07 x 8` | `01020707070707070707` |
| Chat ping: id `07 x 8`, time 1800000000000 (kind 3, no text) | `01030707070707070707000001a3185c5000` |
| Service identifier of `indiemesh/file/1` | `0f1384cabaa6bedcb11db0f16e661973` |
| File OFFER: id `05 x 8`, size 1000, SHA-256 field `06 x 32`, name `a.jpg` | `01010505050505050505000003e8060606060606060606060606060606060606060606060606060606060606060605612e6a7067` |
| File ACCEPT: id `05 x 8`, offset 300 | `010205050505050505050000012c` |
| File DONE: id `05 x 8` | `0104050505050505050500000000` |
| Room file OFFER (kind 5) of A: the file OFFER above, then room id `03 x 16` and the proof (label `IndieMesh/IM-0052/v1/room-file:`, room id, A, file id, SHA-256 field; room key `04 x 32`) | `01050505050505050505000003e8060606060606060606060606060606060606060606060606060606060606060605612e6a7067030303030303030303030303030303036b99b0ac3a4b4ebfee766047be396834` |
| Room invite, the text after `indiemesh-room:` (base32, lower case) | `aebqgaydambqgaydambqgaydambqibaeaqcaibaeaqcaibaeaqcaibaeaqcaibaeaqcaibaeaqcaibaaaaadybcinfvwk` |
| Room presence tag of A (label `IndieMesh/IM-0052/v1/room-presence:`, room id, A) | `de1c2c22b297c8a3a60fec234f5343ca` |
| Room JOIN, opener A, acceptor B (label `IndieMesh/IM-0052/v1/room-join:`, room id, A, B) | `010103030303030303030303030303030303d89e2c05a2b3a2b0dc4ca8bab3315906` |
| Room JOINED, opener A, acceptor B (label `IndieMesh/IM-0052/v1/room-joined:`, room id, A, B) | `010303030303030303030303030303030303216bb76c8fb89266e9244d83c0922bf1` |
| Room MSG: message id `09 x 8`, time 1800000000000, `hi` | `0102030303030303030303030303030303030909090909090909000001a3185c500000026869` |

## Address format (Address Format)

`crates/im-core/tests/vectors.rs`. The identities are those of the seeds `01 x 32` (A) and `02 x 32` (B).

| Name | Text |
| --- | --- |
| address_a | `rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib` |
| address_b | `qe4xodvipulv6vvdkrtmgtd6ztfy3curwtxdpis56yhvxd6jwokmwayb` |
| host_a | `rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib.indie` |
| host_a_service | `chat-1.rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib.indie` |

## Identity backup (Identity Backup and Recovery)

`crates/im-backup/tests/vectors.rs`. The seed is 32 octets of `42`. The test entropy is the sequence `3, 10, 17, ...` (octet `n` is `7n + 3` modulo 256, counting from 0 across all requests of one run). The password file uses the password `correct horse` and the smallest accepted Argon2id parameters (19 MiB, 2 passes, 1 lane); the parameters are stored in the file. The shares are a 2 of 3 split.

| Name | Value |
| --- | --- |
| recovery_code | `qeaueqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqscijbeeqsqficwuz4n` |
| password_file | `494d424b010100004c000000000201030a11181f262d343b424950575e656c737a81888f969da4abb2b9c04cfe51e339b3cf4f0d463222fc9f689eef5a8ca5c16102434b22910b924ec3b774acd584020285c3006e8642d118e688` |
| share_1 | `qibadbmms6pkdkftxk6uit2wlfqgw4tvpqdq4eiyemvc2nb7y3e5bw7cqy5wrxcc` |
| share_2 | `qibafv6f6pqz7dn3vgtu4wdkoqdbairmh3envzhwqcjjzlvykfhx22yz7k6vobje` |
| share_3 | `qibagealey6xyz2kkfmeqvl6n4sdseq3acgznn5m4h5phwgf2xco74vzvpfjzefp` |

## Reliable transport packets (Reliable transport over datagram links)

`crates/im-link/tests/vectors.rs` (maximum record 100, pacing off). Packet kinds: DATA 1, ACK 2, PING 3, CLOSE 4. DATA is the kind, the 32 bit sequence number and the record. ACK is the kind, the next expected sequence number (4), the advertised window (2) and a 256 bit selective bitmap (32 octets) in which bit `i` (octet `i / 8`, bit `i % 8` counted from the least significant) marks sequence `next + 1 + i`. The sequence shows two records sent, the first lost, a selective acknowledgement, the cumulative acknowledgement after the first arrives, a keepalive ping and the close.

| Name | Octets (hex) |
| --- | --- |
| data_0 | `010000000068656c6c6f` |
| data_1 | `0100000001776f726c64` |
| ack_selective | `020000000000400100000000000000000000000000000000000000000000000000000000000000` |
| ack_cumulative | `020000000200400000000000000000000000000000000000000000000000000000000000000000` |
| ping | `03` |
| close | `04` |

## Open datagram handshake with Retry (Open Link Handshake Profile)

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

## Record stream over a datagram session (Reliable transport over datagram links)

Same test file. The identities are the seeds `01 x 32` and `02 x 32`, the handshake is the open datagram handshake in the plain datagram mode (not listed, see above), and the entropy is the sequence in which octet `n` is `7n + 3` modulo 256, counting from 0 across all requests. A record of 1500 octets (octet `i` is `i` modulo 251) is queued over MTU 576 and leaves as three sealed datagrams; the receiver delivers the whole record and answers with one acknowledgement. Every datagram starts with the 8 octet record sequence number. The plaintext inside is a transport DATA or ACK packet whose payload begins with a fragment octet (1 more fragments follow, 0 last).

| Name | Hex |
| --- | --- |
| stream_data | `000000000000000116de20cb6c3a5ba52cb7121480cc383ca42d5fa27d557992ddc9e4a94458ae3e813ca917edd9997acd1420d1615474c2c9c6ba561c00c97d61baf48d088834989c74d6b84ee78574b3b08741d4dbc62a27d9ab1a50562d216372042102f8c9ce5597da458f600f6ec0a9cf3ddb8db5865104a9767f88fbd74c2d504ea2a98d71bf4418a04896465f12d4ad8638cd9033e6a32eee2946fd8d0ec1dfc7fc3ba1b31b04c79dc5f3b1377d46d9d01b86b7cceb02e66bb7ad69c89667c00fe934a08a719ec544059de7b7eeb06402f4a6c56ba092e858e48b63d98b5d4bb2cf7274e32c4c983cac4c375740315323886dd77be4b86d088cc13486d44b610c3305b97386c7c40e2a381021b59d28e9ca81e709fc5bfdc2dd8a05304d9518f82237dae0e2075dd90a1ced7b56643a51687adb0fc32ccaec1bc84207b1adf424f44148aedf1bdcc29eeb1d6f0ab26b8f393e1debcc072461eb5f9004a409c15be93b40f0100ab3d87a920e44389de7257a5721a27fabfc55cc2457efb2e93ab77d18096a51ecdacb3ce0d8ed01514ab1c9769977ff81a5bdd312605345cfe74c0ae271c8d34e0ead941e748023b2f692328394722d3fbc43c50c582356a5df262e0e3303f5b7c89e7012a9ad7f62f2f45e86c96d93fa75f72b8518fe69c68fac1154bdacd9922d4a9c6688af0060171dfc4bb3a7db72fa6bd3803a19c514e8471d04f5ecce76204e54f13cc2dd84936ef6056e9f5edbf6d73bb3034ce9f1bb592f3c4ff376925ff6bc0e3984a3001054a25a43968a70e0b72b5fe045` |
| stream_data | `00000000000000029371bf29c2c7b3e5f3a2c51a277a09748b1c4f7814253ba4ae22e01d74965976942d6d49f819deb7500c53caa5f03966b9bf62914d45459c4c91b6fcd010dabef031725c74709de751d2b6e7bc136ea8611b1fe414109ebcd6b9030042380cac8d36c9bf796a41750abfb4d57296a229b547628f54861e8f4455696a9bc8996ea5ec1dae4bd358110c403f03f81253ad53a7a47ed5218e439cde3c7772e0cae385fb4763873bad171414c3fe08e4ae4b51c257858abcd15e0e47d514fda5a216185f8b4633a1b950c31d1aaf94efca10e8a90e12cb9d862e42b0306fa72c4a691ed2d86ab4580f2c219caa4b76a379d747970c004cee19e92563c8ea34a44717632458b60e26b40e4af75e5ff5127585917c5aa8a4b5a50101376ffbeea2bac3ebb4a63f97884c699f50f248034b86efa81508ddfbce966420b318d64e8f6070666fe6404b96a5af48a25438584d834fffa1769db4785704d7282cb211d37aaa0b1ec33daeb731061a9c6b28b1aeddc47b5dcab53cb82ded5120a3e9774a04eb06f517af368725a5a52031b2fb0faba17da615455f213b359c19ba4929691d4a01df90bf1552758b4eab4587690d6ecb11535a1efab482d8dd98ce4f11bb7b74329116e329f206682c1b3153a56ae6cfa4d8af44c5db1a4b972993166b854da001750e0313aece0833b0997d1db01c7ac7a94bf5837dbb0a91ff1b4fb19cf6090e2013d7c848f50047a71f42442ba255151a723fb6e1fa669b2f23465a4e4bd1fc170813071082e5371ee2a2d27329df688d68c892efc423` |
| stream_data | `000000000000000395f5592fb92c9a68e7ff5c4ab59fa83277df3195f6d544abb942db6f4fe72fc391f4da202c2e8269950ce3866c70591e2e916b1d788853b0c318ef9213759d82c25ddbe9ef911be31d7163868a710cb604005e66da18367bea8a6efea5064a54bba345171253d5ae4e961066d6d446a85730a659a8c5e1897dd662694e63f0c0c1e8f679213abd19ff1b032abe094423a1ece438f9729fd940de6c4db19b9103718af2b610a032b608dbd12b41b229f8f1e15f6725222ee45d26779360a0d8be9f37bfa88f641b7603696ad44bd8836abeae19edff4d2d0b51cc57ca5c9b5165d07cda8a7bb95d69c74a6d20d6c83b8abec4fd5d9f5ef67c5bec8a7c35daca2d05b44d98130ac3686adad926b6620bb02eea30a5a947cf3fa975d5cdbcc505a4b7ac9fe2fb7b01a0d734e09ce7578441432eb2699e6441d1be3b9e165d90dfc4092571c4f34516fbb8516febbf7c1595b4bc210614d9fed97ee77ecbdec56487f88c5d8e1bdb5195741861e17e70e44bc22b347d4a7115988b296f8a5d545816c2c34a220573474d698b31aa3c4cb36567634ff4fe514d020a64e9a905b6b70a589e3b7492c3e65adaa346fdd262` |
| stream_ack | `00000000000000017d5d24e6941a10692e5051666bb45f265a95c6803d3471eec3084a229de72be6cab00432bfc81f48f657a7eecb8106e6ad58142ac87d66` |

## In-session reliable profile (Bounded Reliable Message Delivery)

Same test file, same seeds and entropy as the open handshake vectors (counter restarted), reliable mode of the open datagram handshake (handshake flights not listed). The message is 60 octets (octet `i` is `i`), MTU 64, window 3, so it leaves as fragments of 24, 24 and 12 octets, each sealed as one record. The sender is polled at times 0, 1, 2, ..., the receiver answers each fragment with an acknowledgment ([Records](IM-Links.md#3-records) section 2), sealed with the receiver's own sequence numbers, which start at 1.

| Name | Hex |
| --- | --- |
| reliable_data | `0000000000000001f82ecb757ee8591a4f8d1300f21ca7b59ca7b6ca75670155f15993b1535003f9412b45c3e37231b36e8997444616221c8f5f463019bb9e60` |
| reliable_ack | `0000000000000001784eca08ae598539f81cdc55652261c014d8d47ba3af1dde8bd21dd6ca1c07fce741` |
| reliable_data | `0000000000000002f63ebb4ec38f487c284b0095c06c64e8afe7f957767f6f4ef0b21695face73bfacb0dfe171bef3fa2af393640cbfa7754c6a161e1475765d` |
| reliable_ack | `0000000000000002eb56de41b9167ea24f2442fd1265a0d1f583a4687d5d0d09d203252c4513f4030838` |
| reliable_data | `00000000000000034e8c308a7a22a7513cd766acd24edcc0c5c6a622c8ad8b9942199d32a6106725ceb42852773d540fca51faea` |
| reliable_ack | `0000000000000003ad121bbeccae1ca0ec4fdd53aa478b4f7b896f857ccb746097e047ddbd97d5d05148` |

## Updates over the air (Owner-authorized updates, update transport)

Executed by `crates/im-update/src/tests.rs` (module `vectors`, which reads this table) and rebuilt from the specification alone by `tools/conformance/check.py`. The owner secret is the 32 octets `00 01 .. 1f`. Integers are big endian. The tag is `HMAC-SHA256(secret, "IndieMesh/IM-0060/v2/update:" || header)`, the topic id the first 16 octets of `SHA-256("IndieMesh/IM-0051/v1/topic-id:" || name)`. A part is at most 128 octets.

| Name | Hex |
| --- | --- |
| update_manifest | `494d555002000007d0040000000000240c2bc58160d546e1f9aaebccef78f3f7b8c0537b6319375b2a6e1d2bf79ae27662993e2f4c91cf21fdae49632de4ceeba5516bd2fa6607cb00709a64d87c53c8a2d26dbe7c9b85923f46b4b2135a0dd2857c327b4cceb8dddbb5c56b0fd8ae7d8e` |
| update_list | `993e2f4c91cf21fdae49632de4ceeba5516bd2fa6607cb00709a64d87c53c8a2` |
| update_announcement | `000007d0040000398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec430` |
| update_topic_esp32c6 | `b9a143e24e968211eda2e24a8672de70` |
| update_hello | `04000007d004` |
| update_get_manifest | `0101398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec43000000000` |
| update_get_list | `0102398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec43000000000` |
| update_get_chunk | `0103398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec43000000000` |
| update_reply_manifest | `0201398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec430000000000000007171494d555002000007d0040000000000240c2bc58160d546e1f9aaebccef78f3f7b8c0537b6319375b2a6e1d2bf79ae27662993e2f4c91cf21fdae49632de4ceeba5516bd2fa6607cb00709a64d87c53c8a2d26dbe7c9b85923f46b4b2135a0dd2857c327b4cceb8dddbb5c56b0fd8ae7d8e` |
| update_reply_chunk | `0203398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec430000000000000002424496e6469654d657368207465737420696d61676520286e6f74206669726d77617265290a` |
| update_missing | `0303398c637f8b3761c8bac0af99187f8a0ddd1bbc6f4d85a58fd6e6e7027b5ec43000010000` |

- `update_manifest`: Manifest authorized by the owner secret (octets `00 01 .. 1f`): version 2000, target 4 (ESP32-C6), board 0, image `IndieMesh test image (not firmware)\n`; 81 octet header and the 32 octet tag (113).
- `update_list`: Hash list of that image: SHA-256 of its one chunk.
- `update_announcement`: Announcement: version, target, board, package id (39).
- `update_topic_esp32c6`: Topic id of `indiemesh/update/4`.
- `update_hello`: Hello: tag 4, version 2000, target 4.
- `update_get_manifest`: Get the manifest of the package, named by its id, the SHA-256 of the whole signed manifest.
- `update_get_list`: Get the hash list, part 0.
- `update_get_chunk`: Get chunk 0, part 0.
- `update_reply_manifest`: Reply with the manifest: total 113, 113 octets in this part.
- `update_reply_chunk`: Reply with chunk 0: total 36, 36 octets.
- `update_missing`: Missing: the question for chunk 1 (tag 3 in place of 1).
