use super::*;
use crate::EntropyError;
use alloc::{vec, vec::Vec};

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

pub(crate) fn sessions(mode: Mode) -> (Session, Session) {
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

fn xorshift(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

/// Every handshake message that a stranger can send, corrupted at random,
/// is discarded without ending the handshake or panicking, and the genuine
/// message still goes through afterwards (links/open-handshake section 9, item 6).
#[test]
fn corrupted_handshake_messages_are_discarded_and_the_genuine_one_still_works() {
    let (a, b) = (id(1), id(2));
    let mut rng = 0x5EED_0036_u64;
    for _ in 0..40 {
        let f = flights(&a, &b, Mode::Datagram, None);
        let mut responder = f.responder;
        for _ in 0..25 {
            let mut copy = f.third;
            let at = (xorshift(&mut rng) as usize) % copy.len();
            copy[at] ^= 1 << (xorshift(&mut rng) % 8);
            let len = if xorshift(&mut rng).is_multiple_of(4) {
                (xorshift(&mut rng) as usize) % (copy.len() + 1)
            } else {
                copy.len()
            };
            match responder.receive_flight(&copy[..len]) {
                Flight::Discard(next, _) => responder = next,
                _ => panic!("a corrupted message 3 must be discarded"),
            }
        }
        let Flight::Accepted(mut waiting) = responder.receive_flight(&f.third) else {
            panic!("genuine message 3 must be accepted")
        };
        for _ in 0..25 {
            let mut copy = f.proof;
            let at = (xorshift(&mut rng) as usize) % copy.len();
            copy[at] ^= 1 << (xorshift(&mut rng) % 8);
            match waiting.receive_flight(&copy) {
                Flight::Discard(next, _) => waiting = next,
                _ => panic!("a corrupted proof must be discarded"),
            }
            // Wrong lengths and random octets as well.
            let junk: Vec<u8> = (0..(xorshift(&mut rng) % 200))
                .map(|_| xorshift(&mut rng) as u8)
                .collect();
            if let Flight::Discard(next, _) = waiting.receive_flight(&junk) {
                waiting = next;
            } else {
                panic!("junk must be discarded");
            }
        }
        assert!(matches!(
            waiting.receive_flight(&f.proof),
            Flight::Accepted(_)
        ));
    }
}

#[test]
fn a_retry_is_never_longer_than_the_smallest_first_message() {
    use crate::open::cookie::{parse_retry, CookieGate, RETRY_LEN};
    let gate = CookieGate::new([3; 32]);
    const { assert!(RETRY_LEN < crate::FIRST_LEN) };
    for length in [0usize, 1, 4, 16, 17, 255] {
        let address = vec![0xAB; length];
        let retry = gate.retry(&address, 1_000_000);
        assert_eq!(retry.len(), RETRY_LEN);
        assert!(retry.len() <= crate::FIRST_LEN);
        let prefix = parse_retry(&retry).unwrap();
        assert!(gate.verify(&address, 1_000_000, &prefix));
        // Another address, a distant time or a flipped octet do not verify.
        assert!(!gate.verify(&[0xCD; 3], 1_000_000, &prefix));
        assert!(!gate.verify(&address, 1_000_000 + 3 * 60_000, &prefix));
        let mut wrong = prefix;
        wrong[5] ^= 1;
        assert!(!gate.verify(&address, 1_000_000, &wrong));
    }
    let mut rng = 0xC00C1E_u64;
    for _ in 0..2_000 {
        let junk: Vec<u8> = (0..(xorshift(&mut rng) % 40))
            .map(|_| xorshift(&mut rng) as u8)
            .collect();
        let _ = parse_retry(&junk);
        assert!(
            !gate.verify(&[1, 2, 3], 5, &junk) || junk.len() == crate::open::cookie::PREFIX_LEN
        );
    }
}
