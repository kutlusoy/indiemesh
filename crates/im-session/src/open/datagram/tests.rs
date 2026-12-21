use super::*;
use crate::EntropyError;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn id(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

struct Flights {
    third: [u8; THIRD_LEN],
    proof: [u8; PROOF_RECORD_LEN],
    responder: Responder,
    waiting: AwaitProof,
}

fn flights(a: &IdentityKey, b: &IdentityKey, mode: Mode, expected: Option<PeerId>) -> Flights {
    let (initiator, first) = Initiator::start(a, expected, mode, entropy).unwrap();
    let (responder, second) = Responder::accept(b, mode, entropy, &first).unwrap();
    match initiator.receive_flight(a, &second) {
        Flight::Accepted((waiting, third, proof)) => Flights {
            third,
            proof,
            responder,
            waiting,
        },
        _ => panic!("handshake flight failed"),
    }
}

fn pending(f: Flights, b: &IdentityKey) -> (PendingResponder, AwaitProof) {
    let Flight::Accepted(await_proof) = f.responder.receive_flight(&f.third) else {
        panic!("message 3 rejected")
    };
    let Flight::Accepted(pending) = await_proof.receive_flight(&f.proof) else {
        panic!("proof rejected")
    };
    let _ = b;
    (pending, f.waiting)
}

fn sessions(mode: Mode) -> (Session, Session) {
    let (a, b) = (id(1), id(2));
    let (pending, waiting) = pending(flights(&a, &b, mode, None), &b);
    assert_eq!(pending.peer(), a.peer_id().unwrap());
    let (right, record) = pending.admit(&b).unwrap();
    let Flight::Accepted(left) = waiting.finish_flight(&record) else {
        panic!("responder proof rejected")
    };
    assert_eq!(left.peer(), b.peer_id().unwrap());
    (left, right)
}

#[test]
fn strangers_authenticate_and_exchange_datagrams() {
    let (mut left, mut right) = sessions(Mode::Datagram);
    let mut record = [0; 64];
    let mut out = [0; 64];
    let n = left.seal(b"hello", 64, &mut record).unwrap();
    assert_eq!(right.open(&record[..n], &mut out), Ok(5));
    let n = right.seal(b"back", 64, &mut record).unwrap();
    assert_eq!(left.open(&record[..n], &mut out), Ok(4));
}

#[test]
fn fragmented_and_reliable_modes_open_matching_sessions() {
    for mode in [Mode::Fragmented, Mode::Reliable] {
        let (mut left, right) = sessions(mode);
        // A raw datagram seal is refused on the message layers.
        assert!(left.seal(b"x", 64, &mut [0; 64]).is_err());
        drop(right);
    }
}

#[test]
fn modes_do_not_interoperate() {
    let (a, b) = (id(1), id(2));
    let (initiator, first) = Initiator::start(&a, None, Mode::Datagram, entropy).unwrap();
    let (_, second) = Responder::accept(&b, Mode::Reliable, entropy, &first).unwrap();
    assert!(matches!(
        initiator.receive_flight(&a, &second),
        Flight::Discard(..) | Flight::Fatal(_)
    ));
}

#[test]
fn forged_and_truncated_packets_can_be_discarded() {
    let (a, b) = (id(1), id(2));
    let f = flights(&a, &b, Mode::Datagram, None);
    let Flight::Discard(responder, _) = f.responder.receive_flight(&f.third[1..]) else {
        panic!("truncated message 3 must be discardable")
    };
    let mut forged = f.third;
    forged[0] ^= 1;
    let Flight::Discard(responder, _) = responder.receive_flight(&forged) else {
        panic!("forged message 3 must be discardable")
    };
    let Flight::Accepted(await_proof) = responder.receive_flight(&f.third) else {
        panic!("genuine message 3 must still be accepted")
    };
    let mut bad = f.proof;
    bad[PROOF_RECORD_LEN - 1] ^= 1;
    let Flight::Discard(await_proof, _) = await_proof.receive_flight(&bad) else {
        panic!("forged proof must be discardable")
    };
    assert!(matches!(
        await_proof.receive_flight(&f.proof),
        Flight::Accepted(_)
    ));
}

#[test]
fn proof_cannot_move_to_another_handshake() {
    let (a, b) = (id(1), id(2));
    let one = flights(&a, &b, Mode::Datagram, None);
    let two = flights(&a, &b, Mode::Datagram, None);
    let Flight::Accepted(await_proof) = two.responder.receive_flight(&two.third) else {
        panic!()
    };
    assert!(matches!(
        await_proof.receive_flight(&one.proof),
        Flight::Discard(..)
    ));
}

#[test]
fn pinned_responder_must_match() {
    let (a, b, c) = (id(1), id(2), id(3));
    let (pending, waiting) = pending(
        flights(&a, &b, Mode::Datagram, Some(c.peer_id().unwrap())),
        &b,
    );
    let (_, record) = pending.admit(&b).unwrap();
    assert!(matches!(
        waiting.finish_flight(&record),
        Flight::Fatal(SessionError::Authentication)
    ));
}

#[test]
fn replayed_initial_message_gets_a_fresh_responder_state() {
    let (a, b) = (id(1), id(2));
    let (_, first) = Initiator::start(&a, None, Mode::Datagram, entropy).unwrap();
    let (_, one) = Responder::accept(&b, Mode::Datagram, entropy, &first).unwrap();
    let (_, two) = Responder::accept(&b, Mode::Datagram, entropy, &first).unwrap();
    assert_ne!(one, two);
}

#[test]
fn cookie_retransmission_is_the_same_first_message() {
    let (a, _) = (id(1), id(2));
    let (initiator, first) = Initiator::start(&a, None, Mode::Datagram, entropy).unwrap();
    let prefix = [7; super::super::cookie::PREFIX_LEN];
    let packet = initiator.with_cookie(&prefix);
    assert_eq!(&packet[..prefix.len()], &prefix);
    assert_eq!(&packet[prefix.len()..], &first);
}
