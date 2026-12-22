//! Conformance vectors for the open handshake (IM-0036) with fixed entropy.
//! Another implementation that feeds the same ephemeral keys must produce
//! and accept exactly these octets. The entropy is a SHA-256 counter stream,
//! used in tests only.

use im_core::identity::IdentityKey;
use im_session::{
    datagram::{Initiator as DatagramInitiator, Responder as DatagramResponder},
    fragment::MessageSession,
    open, EntropyError,
};
use sha2::{Digest, Sha256};
use std::cell::Cell;

thread_local! {
    static COUNTER: Cell<u64> = const { Cell::new(0) };
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    for chunk in out.chunks_mut(32) {
        let n = COUNTER.with(|c| {
            let n = c.get();
            c.set(n + 1);
            n
        });
        let block =
            Sha256::digest([b"im-session test entropy".as_slice(), &n.to_be_bytes()].concat());
        chunk.copy_from_slice(&block[..chunk.len()]);
    }
    Ok(())
}

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let (initiator, first) = open::Initiator::start(&a, None, entropy).unwrap();
    let (responder, second) = open::Responder::accept(&b, entropy, &first).unwrap();
    let (await_proof, third, initiator_proof) = initiator.receive(&a, &second).unwrap();
    let pending = responder.receive(&b, &third, &initiator_proof).unwrap();
    let (mut responder_session, responder_proof) = pending.admit(&b).unwrap();
    let mut initiator_session = await_proof.finish(&responder_proof).unwrap();
    assert_eq!(initiator_session.peer(), b.peer_id().unwrap());
    assert_eq!(responder_session.peer(), a.peer_id().unwrap());
    let mut record = [0u8; 64];
    let n = initiator_session.seal(b"vector", &mut record).unwrap();
    let mut plain = [0u8; 64];
    let m = responder_session.open(&record[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"vector");
    vec![
        ("first", first.to_vec()),
        ("second", second.to_vec()),
        ("third", third.to_vec()),
        ("initiator_proof", initiator_proof.to_vec()),
        ("responder_proof", responder_proof.to_vec()),
        ("record", record[..n].to_vec()),
    ]
}

const PINNED: &[(&str, &str)] = &[
    ("first", "7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51"),
    ("second", "7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae2ead38b711fd5460d193605c0b12eb14bc947fc186ef57c245775e0cb2e298e4f"),
    ("third", "cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a34b49ffdcb5e0332f8a21fca111a5551416cd49ff1730af6c5982a32aa02833e3"),
    ("initiator_proof", "4ea8987bd577d9eba18c6685759ebe3ee12133b8181cc366bd02320b39c05f3414f8b56b84d8024e72f0d8bcfbc6ecef5047c42671ec5608cc4545a782d13fe76e252a56319cd6cb19a5f458186855d2cde5af4cbe82b6f0e97b704a4ad8d66ae457d7794f029b9217ae3e737e260b2359943026bb3b"),
    ("responder_proof", "99f03977f57af6676233fca3e84e676e04b92ce4aead8989b34122abb54ddb20451234707d29d40fbf5140d9176dff1b0971fb104c247972684f53f5b2e9c99f55ea4a7f19ada14037c58b4a9b0d3e8419d3c8592022f9cb20559c825f2185fd2cdbed29c938383942004fa9d9e6763f010c4196addd"),
    ("record", "c74aa801119a0a33e0a983b630c33de126fd61c52c90"),
];

#[test]
fn print_vectors() {
    for (name, bytes) in vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn vectors_are_stable() {
    let produced = vectors();
    assert_eq!(produced.len(), PINNED.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The fragmented datagram profile (IM-0009, IM-0010): handshake flights, the
/// confirmation and the sealed fragments of a ten octet message sent with a
/// payload budget that forces three fragments.
fn fragment_vectors() -> Vec<(&'static str, Vec<u8>)> {
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let (ap, bp) = (a.peer_id().unwrap(), b.peer_id().unwrap());
    let (initiator, first) = DatagramInitiator::start_fragmented(&a, bp, entropy).unwrap();
    let (responder, second) =
        DatagramResponder::accept_fragmented(&b, ap, entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (right, confirmation) = responder.finish(&third).unwrap();
    let left = waiting.finish(&confirmation).unwrap();
    let mut sender_buffer = [0u8; 64];
    let mut receiver_buffer = [0u8; 64];
    let mut sender = MessageSession::new(left, &mut sender_buffer, 1_000).unwrap();
    let mut receiver = MessageSession::new(right, &mut receiver_buffer, 1_000).unwrap();
    let message = b"0123456789";
    let mtu = 44;
    let mut outbound = sender.start(message, mtu).unwrap();
    let mut out = vec![
        ("fragment_first", first.to_vec()),
        ("fragment_second", second.to_vec()),
        ("fragment_third", third.to_vec()),
        ("fragment_confirmation", confirmation.to_vec()),
    ];
    let mut records = Vec::new();
    for index in 0..outbound.count() {
        let mut scratch = [0u8; 128];
        let mut record = [0u8; 128];
        let n = outbound.seal(index, &mut scratch, &mut record).unwrap();
        records.push(record[..n].to_vec());
    }
    let mut delivered = None;
    for record in &records {
        let mut scratch = [0u8; 128];
        if let im_session::fragment::Progress::Complete { message: data, .. } =
            receiver.receive(record, &mut scratch, 0).unwrap()
        {
            delivered = Some(data.to_vec());
        }
    }
    assert_eq!(delivered.as_deref(), Some(&message[..]));
    for record in records {
        out.push(("fragment_record", record));
    }
    out
}

const PINNED_FRAGMENTS: &[(&str, &str)] = &[
    ("fragment_first", "7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51"),
    ("fragment_second", "7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae216154326648c223779921064aa22cdbf72b5a2185d6a0e19a9207b875d7ac3f6dd5b58fffc05b9c130b8a2edb095d263ac370168575b488bbfa939b915c09b2edd21f1ad58bce39b395943ba5c6f2dfc5e4670a2d98e8b8e4685177547919154"),
    ("fragment_third", "cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a3a8ffd4fcba191d2a8f6e2310b89b6e2d5906a3ac2af3a3546d50635663bc9f7eef99152907e8147f08bd65087ca6711ecc21edde223f12e535d64490b25a057b4c088cf0cfc6f6e3e241ed4315a00d4d9f2d50fb5db76abc1b7f4379df8a9360"),
    ("fragment_confirmation", "f0aacddba3c26c356a69f01f363a2096"),
    ("fragment_record", "0000000000000001f82ecb757ee8591a4f8d1336f200a7b5ac9786faef1216f67a3c578a461cb70d9bf4b339"),
    ("fragment_record", "0000000000000002f63ebb4ec38f487c284b00a3c07064e883cbd57bef7b32b12b19197d38e75d93d4e0c9cf"),
    ("fragment_record", "00000000000000034e8c308a7a22a7513cd7669ad252dcc0cdcea1b96597e00bc983a269ed751f80ca03"),
];

#[test]
#[ignore]
fn print_fragment_vectors() {
    for (name, bytes) in fragment_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn fragment_vectors_are_stable() {
    let produced = fragment_vectors();
    assert_eq!(produced.len(), PINNED_FRAGMENTS.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_FRAGMENTS) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The open datagram handshake (IM-0036 section on UDP) in the plain datagram mode:
/// stateless Retry, the first message behind the cookie, the three flights,
/// both proofs and a sealed record.
fn datagram_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_session::datagram::Flight;
    use im_session::open::{
        cookie::{parse_retry, CookieGate},
        datagram::{Initiator, Mode, Responder},
    };
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let gate = CookieGate::new([0x11; 32]);
    let address = b"192.0.2.1:4000";
    let now = 1_000_000;
    let retry = gate.retry(address, now);
    let prefix = parse_retry(&retry).unwrap();
    assert!(gate.verify(address, now, &prefix));
    assert!(!gate.verify(b"192.0.2.2:4000", now, &prefix));
    let (initiator, first) = Initiator::start(&a, None, Mode::Datagram, entropy).unwrap();
    let with_cookie = initiator.with_cookie(&prefix);
    let (responder, second) = Responder::accept(&b, Mode::Datagram, entropy, &first).unwrap();
    let Flight::Accepted((waiting, third, initiator_proof)) = initiator.receive_flight(&a, &second)
    else {
        panic!("second flight")
    };
    let Flight::Accepted(await_proof) = responder.receive_flight(&third) else {
        panic!("third flight")
    };
    let Flight::Accepted(pending) = await_proof.receive_flight(&initiator_proof) else {
        panic!("initiator proof")
    };
    let (mut responder_session, responder_proof) = pending.admit(&b).unwrap();
    let Flight::Accepted(mut initiator_session) = waiting.finish_flight(&responder_proof) else {
        panic!("responder proof")
    };
    let mut record = [0u8; 64];
    let n = initiator_session
        .seal(b"vector", 1200, &mut record)
        .unwrap();
    let mut plain = [0u8; 64];
    let m = responder_session.open(&record[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"vector");
    vec![
        ("datagram_retry", retry.to_vec()),
        ("datagram_first_with_cookie", with_cookie.to_vec()),
        ("datagram_second", second.to_vec()),
        ("datagram_third", third.to_vec()),
        ("datagram_initiator_proof", initiator_proof.to_vec()),
        ("datagram_responder_proof", responder_proof.to_vec()),
        ("datagram_record", record[..n].to_vec()),
    ]
}

const PINNED_DATAGRAM: &[(&str, &str)] = &[
    ("datagram_retry", "0100000010ada283168a148c8505a385192c87c0ca"),
    ("datagram_first_with_cookie", "00000010ada283168a148c8505a385192c87c0ca7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51"),
    ("datagram_second", "7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae23ffc3c00566f1e6bb40ffc21d616c85e1721823f0ca882b7313e8d0003a80201"),
    ("datagram_third", "cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a351136736380d80316334acf4179385255754f119f51b31fcb0f2d1e085b68484"),
    ("datagram_initiator_proof", "4ea8987bd577d9eba18c6685759ebe3ee12133b8181cc366bd02320b39c05f3414f8b56b84d877dc9de42f2d17f756b8891297faa5f4fa3d7d93be70997a191bc2ada4c23dd31a4ba6b1fd89756cb8ec8d0b45e5b226747e1c4b763e04c7b9231b3eac17ee04969baa9d90c483015c920f8407a37522"),
    ("datagram_responder_proof", "99f03977f57af6676233fca3e84e676e04b92ce4aead8989b34122abb54ddb20451234707d29e494ee884be734fa4bbbf7c88f38d129f2fa36117b12f444fd62e78b9997a1257549e3a86288fa6a7df8c0ed109242343168aea49231a80d582473f4d0abe7367eb0e40cdbb05293a4c965641a1af9f0"),
    ("datagram_record", "0000000000000001c74aa801119a74bcc17ce52eec3c1a2708c2fb7bb683"),
];

#[test]
#[ignore]
fn print_datagram_vectors() {
    for (name, bytes) in datagram_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn datagram_vectors_are_stable() {
    let produced = datagram_vectors();
    assert_eq!(produced.len(), PINNED_DATAGRAM.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_DATAGRAM) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// Multipath groups (IM-0029, IM-0030): the four control records of a group
/// creation, then a ten octet message cut into fragments of four octets
/// (plaintext, before the carrier seals it).
fn group_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_core::identity::PeerId;
    use im_session::fragment::{
        group::{negotiate, ControlPath},
        multipath::Sender,
    };
    use std::sync::mpsc::{channel, Receiver, Sender as Tx};

    struct Path {
        local: PeerId,
        remote: PeerId,
        tx: Tx<Vec<u8>>,
        rx: Receiver<Vec<u8>>,
        sent: Vec<Vec<u8>>,
    }
    impl ControlPath for Path {
        type Error = ();
        fn binding(&self) -> (PeerId, PeerId) {
            (self.local, self.remote)
        }
        fn send_control(&mut self, data: &[u8]) -> Result<(), ()> {
            self.sent.push(data.to_vec());
            self.tx.send(data.to_vec()).map_err(|_| ())
        }
        fn receive_control(&mut self, output: &mut [u8]) -> Result<usize, ()> {
            let data = self.rx.recv().map_err(|_| ())?;
            output[..data.len()].copy_from_slice(&data);
            Ok(data.len())
        }
    }

    let (ap, bp) = (key(1).peer_id().unwrap(), key(2).peer_id().unwrap());
    let (to_b, from_a) = channel();
    let (to_a, from_b) = channel();
    let responder = std::thread::spawn(move || {
        COUNTER.with(|c| c.set(200));
        let mut path = Path {
            local: bp,
            remote: ap,
            tx: to_a,
            rx: from_a,
            sent: Vec::new(),
        };
        let group = negotiate(&mut path, true, None, entropy)
            .map_err(|_| ())
            .unwrap();
        (group, path.sent)
    });
    COUNTER.with(|c| c.set(100));
    let mut path = Path {
        local: ap,
        remote: bp,
        tx: to_b,
        rx: from_b,
        sent: Vec::new(),
    };
    let group = negotiate(&mut path, false, None, entropy)
        .map_err(|_| ())
        .unwrap();
    let (other, replies) = responder.join().unwrap();
    assert_eq!(group.outbound(), other.inbound());
    assert_eq!(group.inbound(), other.outbound());
    let mut out = vec![
        ("group_offer", path.sent[0].clone()),
        ("group_reply", replies[0].clone()),
        ("group_confirm", path.sent[1].clone()),
        ("group_ack", replies[1].clone()),
    ];
    let mut sender = Sender::new(group.outbound());
    let outbound = sender.start(b"0123456789", 4).unwrap();
    for index in 0..outbound.count() {
        let mut buffer = [0u8; 128];
        let n = outbound.encode(index, &mut buffer).unwrap();
        out.push(("group_fragment", buffer[..n].to_vec()));
    }
    out
}

const PINNED_GROUP: &[(&str, &str)] = &[
    ("group_offer", "494d473101010000fad6d55d734ec2aa9b48137f983b316c00000000000000000000000000000000a3d493922af4703d982ef0c9c88c706b00000000000000000000000000000000"),
    ("group_reply", "494d473102010000fad6d55d734ec2aa9b48137f983b316cd695bb4581fca7a4820bc8cdab5113c8a3d493922af4703d982ef0c9c88c706b39b8d4b6ef354e62fb95d7881b36875f"),
    ("group_confirm", "494d473103010000fad6d55d734ec2aa9b48137f983b316cd695bb4581fca7a4820bc8cdab5113c8a3d493922af4703d982ef0c9c88c706b39b8d4b6ef354e62fb95d7881b36875f"),
    ("group_ack", "494d473104010000fad6d55d734ec2aa9b48137f983b316cd695bb4581fca7a4820bc8cdab5113c8a3d493922af4703d982ef0c9c88c706b39b8d4b6ef354e62fb95d7881b36875f"),
    ("group_fragment", "494d5031fad6d55d734ec2aa9b48137f983b316c49010000000000000001000a0004000030313233"),
    ("group_fragment", "494d5031fad6d55d734ec2aa9b48137f983b316c49010000000000000001000a0004000134353637"),
    ("group_fragment", "494d5031fad6d55d734ec2aa9b48137f983b316c49010000000000000001000a000400023839"),
];

#[test]
#[ignore]
fn print_group_vectors() {
    for (name, bytes) in group_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn group_vectors_are_stable() {
    let produced = group_vectors();
    assert_eq!(produced.len(), PINNED_GROUP.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_GROUP) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}

/// The in-session reliable profile (IM-0011): handshake flights, then a
/// 60 octet message with MTU 64 (fragments of 24, 24 and 12 octets), the
/// sealed data records and the acknowledgments, in emission order.
fn reliable_vectors() -> Vec<(&'static str, Vec<u8>)> {
    use im_session::{
        datagram::{Initiator, Responder},
        fragment::reliable::{Config, ReliableSession, SendStatus},
    };
    COUNTER.with(|c| c.set(0));
    let (a, b) = (key(1), key(2));
    let (ap, bp) = (a.peer_id().unwrap(), b.peer_id().unwrap());
    let (initiator, first) = Initiator::start_reliable(&a, bp, entropy).unwrap();
    let (responder, second) = Responder::accept_reliable(&b, ap, entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (right, confirmation) = responder.finish(&third).unwrap();
    let left = waiting.finish(&confirmation).unwrap();
    let config = Config {
        mtu: 64,
        window: 3,
        min_interval_ms: 1,
        retry_ms: 10,
        send_timeout_ms: 100,
        receive_timeout_ms: 100,
        max_attempts: 3,
    };
    let (mut a_tx, mut a_rx, mut b_tx, mut b_rx) = ([0; 128], [0; 128], [0; 128], [0; 128]);
    let mut sender = ReliableSession::new(left, &mut a_tx, &mut a_rx, config).unwrap();
    let mut receiver = ReliableSession::new(right, &mut b_tx, &mut b_rx, config).unwrap();
    let message: Vec<u8> = (0..60u8).collect();
    sender.start(&message, 0).unwrap();
    let mut out = vec![
        ("reliable_first", first.to_vec()),
        ("reliable_second", second.to_vec()),
        ("reliable_third", third.to_vec()),
        ("reliable_confirmation", confirmation.to_vec()),
    ];
    let mut scratch = [0u8; 64];
    let mut delivered = None;
    for now in 0..40u64 {
        let mut record = [0u8; 64];
        if let Some(n) = sender.poll(now, &mut scratch, &mut record).unwrap() {
            out.push(("reliable_data", record[..n].to_vec()));
            if let im_session::fragment::reliable::Event::Data(
                im_session::fragment::Progress::Complete { message, .. },
            ) = receiver.receive(&record[..n], &mut scratch, now).unwrap()
            {
                delivered = Some(message.to_vec());
            }
        }
        let mut record = [0u8; 64];
        if let Some(n) = receiver.poll(now, &mut scratch, &mut record).unwrap() {
            out.push(("reliable_ack", record[..n].to_vec()));
            sender.receive(&record[..n], &mut scratch, now).unwrap();
        }
        if matches!(sender.status(), SendStatus::Delivered(_)) {
            break;
        }
    }
    assert_eq!(delivered.as_deref(), Some(&message[..]));
    out
}

const PINNED_RELIABLE: &[(&str, &str)] = &[
    ("reliable_first", "7494a68d2bd6c875d99598a7b92cc360a4074f683c0aff49cd77070d14803a51"),
    ("reliable_second", "7a39a727b09c2677db21fa2e59bb7e613b6898811245f3dd4bb6f15be6ae9000c56c0f9ad0c7f91bff0f956e198655876476648f63b7eac03bb04edae3ebeae27f6affde7747750b0c2d82ed299394f053c2a71d56c67acde40e3ff3a3bb586e18fa7a1e619dc7454a416c49cdadf17633efe2f303489aa97f7cb153690b9cce0aca88b565dc5fa232e3dc7e34fa03f1a586b5952a8adbbad2d7bcee9d9c872e"),
    ("reliable_third", "cbcda598cb5d5d760dd49e52e440ada21471eed8eecddb7d27dd9874afbe51a3c89d9d98f7e5a93e53e5a36c906d33499e0362b95d7f4c95404d64fda5590b62be85b972bc6d18255c28d125ae0f0323f9d0e58dc52aef7ea75a94f4721ac531b8daa94afcbedea2f2201d8dc1af944b7e63614fad087acf6eda934c7aacc348"),
    ("reliable_confirmation", "f0aacddba3c26c356a69f01f363a2096"),
    ("reliable_data", "0000000000000001f82ecb757ee8591a4f8d1300f21ca7b59ca7b6ca75670155f15993b1535003f9412b45c3e37231b36e8997444616221c8f5f463019bb9e60"),
    ("reliable_ack", "0000000000000001784eca08ae598539f81cdc55652261c014d8d47ba3af1dde8bd21dd6ca1c07fce741"),
    ("reliable_data", "0000000000000002f63ebb4ec38f487c284b0095c06c64e8afe7f957767f6f4ef0b21695face73bfacb0dfe171bef3fa2af393640cbfa7754c6a161e1475765d"),
    ("reliable_ack", "0000000000000002eb56de41b9167ea24f2442fd1265a0d1f583a4687d5d0d09d203252c4513f4030838"),
    ("reliable_data", "00000000000000034e8c308a7a22a7513cd766acd24edcc0c5c6a622c8ad8b9942199d32a6106725ceb42852773d540fca51faea"),
    ("reliable_ack", "0000000000000003ad121bbeccae1ca0ec4fdd53aa478b4f7b896f857ccb746097e047ddbd97d5d05148"),
];

#[test]
#[ignore]
fn print_reliable_vectors() {
    for (name, bytes) in reliable_vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn reliable_vectors_are_stable() {
    let produced = reliable_vectors();
    assert_eq!(produced.len(), PINNED_RELIABLE.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED_RELIABLE) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}
