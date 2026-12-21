use super::*;
use crate::{EntropyError, Initiator as OrderedInitiator, Responder as OrderedResponder};

fn entropy(output: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(output).map_err(|_| EntropyError)
}

fn keys() -> (IdentityKey, IdentityKey) {
    (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    )
}

fn sessions() -> (Session, Session) {
    let (a, b) = keys();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (responder, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (right, confirmation) = responder.finish(&third).unwrap();
    let left = waiting.finish(&confirmation).unwrap();
    assert_eq!(left.peer(), b.peer_id().unwrap());
    assert_eq!(right.peer(), a.peer_id().unwrap());
    (left, right)
}

#[test]
fn loss_reordering_and_replay_do_not_close_session() {
    let (mut a, mut b) = sessions();
    let mut records = [[0; 32]; 4];
    for (i, record) in records.iter_mut().enumerate() {
        assert_eq!(a.seal(&[i as u8], 32, record), Ok(OVERHEAD + 1));
    }
    let mut out = [0; 1];
    // The second packet is lost, the third arrives before the first.
    assert_eq!(b.open(&records[2][..OVERHEAD + 1], &mut out), Ok(1));
    assert_eq!(out, [2]);
    assert_eq!(b.open(&records[0][..OVERHEAD + 1], &mut out), Ok(1));
    assert_eq!(out, [0]);
    assert_eq!(
        b.open(&records[2][..OVERHEAD + 1], &mut out),
        Err(DatagramError::Replay(ReplayError::Duplicate))
    );
    assert_eq!(out, [0]);
    assert_eq!(b.open(&records[3][..OVERHEAD + 1], &mut out), Ok(1));
    assert_eq!(out, [3]);
    let n = b.seal(b"x", 32, &mut records[0]).unwrap();
    assert_eq!(a.open(&records[0][..n], &mut out), Ok(1));
    assert_eq!(out, *b"x");
}

#[test]
fn forged_high_sequence_cannot_advance_replay_window() {
    let (mut a, mut b) = sessions();
    let mut record = [0; 32];
    let n = a.seal(b"one", 32, &mut record).unwrap();
    let mut forged = record;
    forged[..SEQUENCE_LEN].copy_from_slice(&1000u64.to_be_bytes());
    let mut out = [0x55; 3];
    assert_eq!(
        b.open(&forged[..n], &mut out),
        Err(DatagramError::Authentication)
    );
    assert_eq!(out, [0; 3]);
    forged = record;
    forged[SEQUENCE_LEN] ^= 1;
    assert_eq!(
        b.open(&forged[..n], &mut out),
        Err(DatagramError::Authentication)
    );
    assert_eq!(b.open(&record[..n], &mut out), Ok(3));
    assert_eq!(&out, b"one");
}

#[test]
fn old_authenticated_packets_rejected_at_window_boundary() {
    let (mut a, mut b) = sessions();
    let mut first = [0; OVERHEAD];
    let mut second = [0; OVERHEAD];
    let mut recent = [0; OVERHEAD];
    a.seal(b"", OVERHEAD, &mut first).unwrap();
    a.seal(b"", OVERHEAD, &mut second).unwrap();
    for _ in 3..=65 {
        a.seal(b"", OVERHEAD, &mut recent).unwrap();
    }
    assert_eq!(b.open(&recent, &mut []), Ok(0));
    assert_eq!(
        b.open(&first, &mut []),
        Err(DatagramError::Replay(ReplayError::TooOld))
    );
    assert_eq!(b.open(&second, &mut []), Ok(0));
    assert_eq!(
        b.open(&second, &mut []),
        Err(DatagramError::Replay(ReplayError::Duplicate))
    );
}

#[test]
fn directional_and_session_key_separation() {
    let (mut a, mut b) = sessions();
    let (_, mut unrelated) = sessions();
    let mut record = [0; 32];
    let n = a.seal(b"x", 32, &mut record).unwrap();
    let mut output = [0; 1];
    assert_eq!(
        a.open(&record[..n], &mut output),
        Err(DatagramError::Authentication)
    );
    assert_eq!(
        unrelated.open(&record[..n], &mut output),
        Err(DatagramError::Authentication)
    );
    assert_eq!(b.open(&record[..n], &mut output), Ok(1));
    let n = b.seal(b"x", 32, &mut record).unwrap();
    assert_eq!(a.open(&record[..n], &mut output), Ok(1));
}

#[test]
fn profile_mismatch_fails_before_application_data() {
    let (a, b) = keys();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) = OrderedResponder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(initiator.receive(&second).is_err());
    let (initiator, first) = OrderedInitiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(initiator.receive(&second).is_err());
}

#[test]
fn fresh_confirmation_and_pinned_identity_required() {
    let (a, b) = keys();
    let other = IdentityKey::from_seed(&[3; 32]).unwrap();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) = Responder::accept(&other, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(initiator.receive(&second).is_err());

    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (responder, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (_, mut confirmation) = responder.finish(&third).unwrap();
    confirmation[0] ^= 1;
    assert!(waiting.finish(&confirmation).is_err());
}

#[test]
fn mtu_and_buffer_bounds_do_not_consume_nonce() {
    let (mut a, mut b) = sessions();
    assert_eq!(payload_limit(200), Some(176));
    assert_eq!(payload_limit(23), None);
    assert_eq!(payload_limit(24), Some(0));
    assert_eq!(payload_limit(usize::MAX), Some(MAX_PLAINTEXT));
    let mut record = [0; MAX_RECORD];
    assert_eq!(
        a.seal(b"x", OVERHEAD, &mut record),
        Err(DatagramError::InvalidLength)
    );
    assert_eq!(
        a.seal(b"x", OVERHEAD + 1, &mut [0; OVERHEAD]),
        Err(DatagramError::BufferTooSmall)
    );
    let payload = [0x42; MAX_PLAINTEXT];
    assert_eq!(a.seal(&payload, MAX_RECORD, &mut record), Ok(MAX_RECORD));
    assert_eq!(&record[..SEQUENCE_LEN], &1u64.to_be_bytes());
    let mut out = [0; MAX_PLAINTEXT];
    assert_eq!(b.open(&record, &mut out), Ok(MAX_PLAINTEXT));
    assert_eq!(out, payload);
    assert_eq!(
        b.open(&record[..OVERHEAD - 1], &mut out),
        Err(DatagramError::InvalidLength)
    );
}

#[test]
fn sequence_exhaustion_and_reserved_values() {
    let (mut a, mut b) = sessions();
    let mut record = [0; OVERHEAD];
    assert_eq!(
        b.open(&record, &mut []),
        Err(DatagramError::InvalidSequence)
    );
    record[..SEQUENCE_LEN].copy_from_slice(&u64::MAX.to_be_bytes());
    assert_eq!(
        b.open(&record, &mut []),
        Err(DatagramError::InvalidSequence)
    );
    a.next_sequence = MAX_SEQUENCE;
    assert_eq!(a.seal(b"", OVERHEAD, &mut record), Ok(OVERHEAD));
    assert_eq!(&record[..SEQUENCE_LEN], &MAX_SEQUENCE.to_be_bytes());
    assert_eq!(b.open(&record, &mut []), Ok(0));
    assert_eq!(
        a.seal(b"", OVERHEAD, &mut record),
        Err(DatagramError::SequenceExhausted)
    );
}

#[test]
fn corrupted_flights_are_recoverable_but_valid_noise_with_wrong_proof_is_fatal() {
    let (a, b) = keys();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (responder, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    let mut initiator = initiator;
    let mut invalid = second;
    invalid[..FIRST_LEN].fill(0);
    initiator = match initiator.receive_flight(&invalid) {
        Flight::Discard(state, _) => state,
        _ => panic!("expected low-order key discard"),
    };
    for offset in [32, 79, SECOND_LEN - 1] {
        let mut invalid = second;
        invalid[offset] ^= 1;
        initiator = match initiator.receive_flight(&invalid) {
            Flight::Discard(state, _) => state,
            _ => panic!("expected discard"),
        };
    }
    let (waiting, third) = initiator.receive(&second).unwrap();
    let mut responder = responder;
    for offset in [0, 47, THIRD_LEN - 1] {
        let mut invalid = third;
        invalid[offset] ^= 1;
        responder = match responder.finish_flight(&invalid) {
            Flight::Discard(state, _) => state,
            _ => panic!("expected discard"),
        };
    }
    let (mut server, confirmation) = responder.finish(&third).unwrap();
    let mut invalid = confirmation;
    invalid[0] ^= 1;
    let waiting = match waiting.finish_flight(&invalid) {
        Flight::Discard(state, _) => state,
        _ => panic!("expected discard"),
    };
    let mut client = waiting.finish(&confirmation).unwrap();
    let mut packet = [0; 64];
    let mut output = [0; 8];
    let n = client.seal(b"ok", 64, &mut packet).unwrap();
    assert_eq!(server.open(&packet[..n], &mut output), Ok(2));

    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (mut noise, mut proof) =
        create_handshake(&b, a.peer_id().unwrap(), entropy, false, Profile::Datagram).unwrap();
    noise.read_message(&first, &mut []).unwrap();
    proof[0] ^= 1;
    let mut invalid = [0; SECOND_LEN];
    noise.write_message(&proof, &mut invalid).unwrap();
    assert!(matches!(
        initiator.receive_flight(&invalid),
        Flight::Fatal(SessionError::Authentication)
    ));
}
