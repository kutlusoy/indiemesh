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
