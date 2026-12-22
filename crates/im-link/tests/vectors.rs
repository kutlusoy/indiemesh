//! Pinned octets of the reliable transport packets (IM-0040, IM-0043
//! section 4). The packets are the plaintext of datagram session records.

use im_link::udp::transport::{Config, Transport};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn config() -> Config {
    let mut config = Config::new(100);
    config.pacing = false;
    config
}

fn packet(t: &mut Transport, now: u64) -> Vec<u8> {
    let mut out = [0u8; 256];
    let n = t.poll_transmit(now, &mut out).unwrap();
    out[..n].to_vec()
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    let mut a = Transport::new(config(), 0).unwrap();
    let mut b = Transport::new(config(), 0).unwrap();
    a.send(b"hello").unwrap();
    a.send(b"world").unwrap();
    let first = packet(&mut a, 0);
    let second = packet(&mut a, 0);
    // The first data packet is lost: the receiver sees only the second and
    // acknowledges it selectively.
    b.receive(&second, 10).unwrap();
    let selective = packet(&mut b, 10);
    b.receive(&first, 20).unwrap();
    let cumulative = packet(&mut b, 20);
    a.receive(&cumulative, 30).unwrap();
    // After the keepalive interval of an idle link a ping goes out.
    let ping = packet(&mut a, 6_000);
    a.close();
    let close = packet(&mut a, 6_001);
    vec![
        ("data_0", first),
        ("data_1", second),
        ("ack_selective", selective),
        ("ack_cumulative", cumulative),
        ("ping", ping),
        ("close", close),
    ]
}

const PINNED: &[(&str, &str)] = &[
    ("data_0", "010000000068656c6c6f"),
    ("data_1", "0100000001776f726c64"),
    (
        "ack_selective",
        "020000000000400100000000000000000000000000000000000000000000000000000000000000",
    ),
    (
        "ack_cumulative",
        "020000000200400000000000000000000000000000000000000000000000000000000000000000",
    ),
    ("ping", "03"),
    ("close", "04"),
];

#[test]
#[ignore]
fn print_vectors() {
    for (name, bytes) in vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn transport_vectors_are_stable() {
    let produced = vectors();
    assert_eq!(produced.len(), PINNED.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The record stream of IM-0040 over a datagram session: handshake flights, then one record of 1500
/// octets sent over MTU 576, which needs three fragments, and the receiver's
/// acknowledgement.
fn stream_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_core::identity::IdentityKey;
    use im_link::udp::stream::RecordStream;
    use im_session::{
        datagram::{Initiator, Responder},
        EntropyError,
    };
    use std::cell::Cell;

    thread_local! {
        static COUNTER: Cell<u8> = const { Cell::new(0) };
    }
    fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
        for byte in out.iter_mut() {
            let n = COUNTER.with(|c| {
                let n = c.get();
                c.set(n.wrapping_add(1));
                n
            });
            *byte = n.wrapping_mul(7).wrapping_add(3);
        }
        Ok(())
    }
    let (a, b) = (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    );
    let (ap, bp) = (a.peer_id().unwrap(), b.peer_id().unwrap());
    let (initiator, first) = Initiator::start(&a, bp, entropy).unwrap();
    let (responder, second) = Responder::accept(&b, ap, entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (right, confirmation) = responder.finish(&third).unwrap();
    let left = waiting.finish(&confirmation).unwrap();
    let mut sender = RecordStream::new(left, 576, 0).unwrap();
    let mut receiver = RecordStream::new(right, 576, 0).unwrap();
    let record: Vec<u8> = (0..1500u32).map(|i| (i % 251) as u8).collect();
    sender.queue(&record).unwrap();
    let mut datagrams = Vec::new();
    sender
        .transmit(0, |d| {
            datagrams.push(d.to_vec());
            Ok(())
        })
        .unwrap();
    assert_eq!(datagrams.len(), 3);
    for d in &datagrams {
        assert!(receiver.receive_packet(d, 10));
    }
    assert_eq!(receiver.pop_record().unwrap().as_deref(), Some(&record[..]));
    let mut acks = Vec::new();
    receiver
        .transmit(10, |d| {
            acks.push(d.to_vec());
            Ok(())
        })
        .unwrap();
    let mut out = vec![
        ("stream_first", first.to_vec()),
        ("stream_second", second.to_vec()),
        ("stream_third", third.to_vec()),
        ("stream_confirmation", confirmation.to_vec()),
    ];
    for d in datagrams {
        out.push(("stream_data", d));
    }
    for d in acks {
        out.push(("stream_ack", d));
    }
    out
}

const PINNED_STREAM: &[(&str, &str)] = &[
    ("stream_first", "09b00ab64fba91f6ee73a7e2f85355b3ae395e7ae3b4b83ad68774933c0f1624"),
    ("stream_second", "d83ef30d462b8d1618485446fe6a06fa21541ce2697aaa55a527459ab37d3763f0a1f206694e18954c51f1690c022b845fec61acd81dd62c279c7b9799ce2c617a36a9ce88e35a6b1ec92ece13d70d61fad238ee84cb8afef302cc7f68bb2e946a4c8d6aa80f7ff0a8418ec3a48310aec827188317b3c0c288818b80bd9cda92b016f5391d0f0942afd02e8a9f4a3d9ca8c26438309211d937040777bb34c6cf"),
    ("stream_third", "f786421b4e716fda93825cb9b320dc6b5aada562fd6c43e52b75d353ce20b8fe3e1cf99874afe94c96c9c237c33b726ca1fc2500c4875fb6a40b45bbad28c325f7a0bcd4c347574da0084803e677575e97b8d4df41031d45797299536f3b25b3802cc3d1f234d27567547240ebb4307665965944c427725f8dc1b81dc555b97e"),
    ("stream_confirmation", "d03f2fd9da1ffdadec576e24264ef393"),
    ("stream_data", "000000000000000116de20cb6c3a5ba52cb7121480cc383ca42d5fa27d557992ddc9e4a94458ae3e813ca917edd9997acd1420d1615474c2c9c6ba561c00c97d61baf48d088834989c74d6b84ee78574b3b08741d4dbc62a27d9ab1a50562d216372042102f8c9ce5597da458f600f6ec0a9cf3ddb8db5865104a9767f88fbd74c2d504ea2a98d71bf4418a04896465f12d4ad8638cd9033e6a32eee2946fd8d0ec1dfc7fc3ba1b31b04c79dc5f3b1377d46d9d01b86b7cceb02e66bb7ad69c89667c00fe934a08a719ec544059de7b7eeb06402f4a6c56ba092e858e48b63d98b5d4bb2cf7274e32c4c983cac4c375740315323886dd77be4b86d088cc13486d44b610c3305b97386c7c40e2a381021b59d28e9ca81e709fc5bfdc2dd8a05304d9518f82237dae0e2075dd90a1ced7b56643a51687adb0fc32ccaec1bc84207b1adf424f44148aedf1bdcc29eeb1d6f0ab26b8f393e1debcc072461eb5f9004a409c15be93b40f0100ab3d87a920e44389de7257a5721a27fabfc55cc2457efb2e93ab77d18096a51ecdacb3ce0d8ed01514ab1c9769977ff81a5bdd312605345cfe74c0ae271c8d34e0ead941e748023b2f692328394722d3fbc43c50c582356a5df262e0e3303f5b7c89e7012a9ad7f62f2f45e86c96d93fa75f72b8518fe69c68fac1154bdacd9922d4a9c6688af0060171dfc4bb3a7db72fa6bd3803a19c514e8471d04f5ecce76204e54f13cc2dd84936ef6056e9f5edbf6d73bb3034ce9f1bb592f3c4ff376925ff6bc0e3984a3001054a25a43968a70e0b72b5fe045"),
    ("stream_data", "00000000000000029371bf29c2c7b3e5f3a2c51a277a09748b1c4f7814253ba4ae22e01d74965976942d6d49f819deb7500c53caa5f03966b9bf62914d45459c4c91b6fcd010dabef031725c74709de751d2b6e7bc136ea8611b1fe414109ebcd6b9030042380cac8d36c9bf796a41750abfb4d57296a229b547628f54861e8f4455696a9bc8996ea5ec1dae4bd358110c403f03f81253ad53a7a47ed5218e439cde3c7772e0cae385fb4763873bad171414c3fe08e4ae4b51c257858abcd15e0e47d514fda5a216185f8b4633a1b950c31d1aaf94efca10e8a90e12cb9d862e42b0306fa72c4a691ed2d86ab4580f2c219caa4b76a379d747970c004cee19e92563c8ea34a44717632458b60e26b40e4af75e5ff5127585917c5aa8a4b5a50101376ffbeea2bac3ebb4a63f97884c699f50f248034b86efa81508ddfbce966420b318d64e8f6070666fe6404b96a5af48a25438584d834fffa1769db4785704d7282cb211d37aaa0b1ec33daeb731061a9c6b28b1aeddc47b5dcab53cb82ded5120a3e9774a04eb06f517af368725a5a52031b2fb0faba17da615455f213b359c19ba4929691d4a01df90bf1552758b4eab4587690d6ecb11535a1efab482d8dd98ce4f11bb7b74329116e329f206682c1b3153a56ae6cfa4d8af44c5db1a4b972993166b854da001750e0313aece0833b0997d1db01c7ac7a94bf5837dbb0a91ff1b4fb19cf6090e2013d7c848f50047a71f42442ba255151a723fb6e1fa669b2f23465a4e4bd1fc170813071082e5371ee2a2d27329df688d68c892efc423"),
    ("stream_data", "000000000000000395f5592fb92c9a68e7ff5c4ab59fa83277df3195f6d544abb942db6f4fe72fc391f4da202c2e8269950ce3866c70591e2e916b1d788853b0c318ef9213759d82c25ddbe9ef911be31d7163868a710cb604005e66da18367bea8a6efea5064a54bba345171253d5ae4e961066d6d446a85730a659a8c5e1897dd662694e63f0c0c1e8f679213abd19ff1b032abe094423a1ece438f9729fd940de6c4db19b9103718af2b610a032b608dbd12b41b229f8f1e15f6725222ee45d26779360a0d8be9f37bfa88f641b7603696ad44bd8836abeae19edff4d2d0b51cc57ca5c9b5165d07cda8a7bb95d69c74a6d20d6c83b8abec4fd5d9f5ef67c5bec8a7c35daca2d05b44d98130ac3686adad926b6620bb02eea30a5a947cf3fa975d5cdbcc505a4b7ac9fe2fb7b01a0d734e09ce7578441432eb2699e6441d1be3b9e165d90dfc4092571c4f34516fbb8516febbf7c1595b4bc210614d9fed97ee77ecbdec56487f88c5d8e1bdb5195741861e17e70e44bc22b347d4a7115988b296f8a5d545816c2c34a220573474d698b31aa3c4cb36567634ff4fe514d020a64e9a905b6b70a589e3b7492c3e65adaa346fdd262"),
    ("stream_ack", "00000000000000017d5d24e6941a10692e5051666bb45f265a95c6803d3471eec3084a229de72be6cab00432bfc81f48f657a7eecb8106e6ad58142ac87d66"),
];

#[test]
#[ignore]
fn print_stream_vectors() {
    for (name, bytes) in stream_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn stream_vectors_are_stable() {
    let produced = stream_vectors();
    assert_eq!(produced.len(), PINNED_STREAM.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_STREAM) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}
