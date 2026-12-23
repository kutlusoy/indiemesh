//! Conformance vectors for the routing wire format (doc/IM-Vectors.md).
//! Another implementation must produce and accept exactly these octets.

use im_core::identity::IdentityKey;
use im_route::wire::{self, Announcement, DestId, Frame};

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    let a = key(1);
    let b = key(2);
    let dest_a = DestId::of(&a.peer_id().unwrap());
    let dest_b = DestId::of(&b.peer_id().unwrap());
    let mut announcement =
        Announcement::sign(&a, 7, 90, wire::FLAG_FORWARDING | wire::FLAG_GATEWAY).unwrap();
    announcement.hops = 2;
    announcement.metric = 230;
    announcement.path_mtu = 1200;
    let mut worked = Announcement::sign_with_work(&a, 7, 90, wire::FLAG_FORWARDING, 12).unwrap();
    worked.hops = 2;
    worked.metric = 230;
    worked.path_mtu = 1200;
    assert!(worked.work() >= 12);
    vec![
        ("identity", a.peer_id().unwrap().as_bytes().to_vec()),
        ("destination", dest_a.as_bytes().to_vec()),
        ("announce", wire::encode_announce(30, &announcement)),
        ("announce_work", wire::encode_announce(30, &worked)),
        ("data", wire::encode_data(31, &dest_b, &dest_a, b"vector")),
        ("error", wire::encode_error(&dest_b)),
        (
            "services",
            wire::encode_services(
                30,
                &wire::ServiceRecord::sign(&a, 7, 90, &[[1; 16], [2; 16]]).unwrap(),
            ),
        ),
        (
            "topic",
            wire::encode_topic(
                30,
                &wire::TopicMessage::sign(&a, [3; 16], 9, b"height 100").unwrap(),
            ),
        ),
    ]
}

const PINNED: &[(&str, &str)] = &[
    ("identity", "0024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c"),
    ("destination", "4ed23fd6359db2962819c4e3d8fa6596"),
    ("announce", "011e000002010024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a00030000000000000000d390f32623d10926df848312b19b50904ac2131d68a6b50621bd3b733a2fd2ae05947ad12b1bc731f3080f8be9a9ba75aefef80463fea52eabc08e89f70ed9090200e604b0"),
    ("announce_work", "011e000002010024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a000100000000000009324349412c96bcdb163061ed24cbb39cb1cf1b8675604be68e646b0384fdbbc9da89215f20ec24f14ce42648169f29fbe4ec64f1e9a539617c8d088c3e85debc050200e604b0"),
    ("data", "001f00002b12cb01bc0d5ee1a3b92ce5f6ee396c4ed23fd6359db2962819c4e3d8fa6596766563746f72"),
    ("error", "030100002b12cb01bc0d5ee1a3b92ce5f6ee396c"),
    ("services", "041e000002040024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c00000007005a020101010101010101010101010101010102020202020202020202020202020202a81419838ca8101049f2f51e03560a03be30aed01b25fa73d65fee19cd501ae4dfdb2c1fc110604baca25607d1b6d6e535924f0a3aae77202834f8955943400500"),
    ("topic", "051e000002050024080112208a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c03030303030303030303030303030303000000090a68656967687420313030e0f4ffd1015f2a50a9f790ac262581b8a62404afa40ddc847ad221e2a264a1a38cb7008dd033a5112719b2734d30c6a7b6134307bd32cdb74b005e28e98d5c01"),
];

#[test]
fn encoders_produce_the_published_octets() {
    for ((name, bytes), (pinned_name, pinned)) in vectors().into_iter().zip(PINNED) {
        assert_eq!(name, *pinned_name);
        assert_eq!(hex(&bytes), *pinned, "{name}");
    }
}

#[test]
fn decoders_accept_the_published_octets() {
    let unhex = |s: &str| -> Vec<u8> {
        (0..s.len() / 2)
            .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
            .collect()
    };
    let get = |name: &str| unhex(PINNED.iter().find(|(n, _)| *n == name).unwrap().1);
    let announce = get("announce");
    let Ok(Frame::Announce {
        hop_limit,
        announcement,
    }) = wire::decode(&announce)
    else {
        panic!()
    };
    assert_eq!(hop_limit, 30);
    let Ok(Frame::Announce {
        announcement: worked,
        ..
    }) = wire::decode(&get("announce_work"))
    else {
        panic!()
    };
    let Ok(Frame::Services { hop_limit, record }) = wire::decode(&get("services")) else {
        panic!()
    };
    record.verify().unwrap();
    assert_eq!(
        (
            hop_limit,
            record.sequence,
            record.lifetime,
            record.offered().len()
        ),
        (30, 7, 90, 2)
    );
    let Ok(Frame::Topic { message, .. }) = wire::decode(&get("topic")) else {
        panic!()
    };
    message.verify().unwrap();
    assert_eq!(
        (message.sequence, message.payload()),
        (9, &b"height 100"[..])
    );
    worked.verify().unwrap();
    assert!(worked.work() >= 12);
    assert_eq!(
        (
            announcement.sequence,
            announcement.lifetime,
            announcement.flags
        ),
        (7, 90, 3)
    );
    assert_eq!(
        (
            announcement.hops,
            announcement.metric,
            announcement.path_mtu
        ),
        (2, 230, 1200)
    );
    assert!(announcement.verify().is_ok());
    assert_eq!(
        announcement.dest().as_bytes().as_slice(),
        get("destination").as_slice()
    );
    let data = get("data");
    let Ok(Frame::Data {
        hop_limit,
        payload,
        source,
        ..
    }) = wire::decode(&data)
    else {
        panic!()
    };
    assert_eq!((hop_limit, payload), (31, b"vector".as_slice()));
    assert_eq!(source.as_bytes().as_slice(), get("destination").as_slice());
    assert!(matches!(
        wire::decode(&get("error")),
        Ok(Frame::Error { .. })
    ));
}

#[test]
#[ignore]
fn print_vectors() {
    for (name, bytes) in vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}
