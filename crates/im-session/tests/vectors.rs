//! Conformance vectors for the open handshake (IM-0036) with fixed entropy.
//! Another implementation that feeds the same ephemeral keys must produce
//! and accept exactly these octets. The entropy is a SHA-256 counter stream,
//! used in tests only.

use im_core::identity::IdentityKey;
use im_session::{open, EntropyError};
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
