use super::*;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn keys() -> (IdentityKey, IdentityKey) {
    (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    )
}

fn handshake() -> (Session, Session) {
    let (a, b) = keys();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (responder, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (right, ack) = responder.finish(&third).unwrap();
    let left = waiting.finish(&ack).unwrap();
    assert_eq!(left.peer(), b.peer_id().unwrap());
    assert_eq!(right.peer(), a.peer_id().unwrap());
    (left, right)
}

#[test]
fn mutual_authentication_and_bidirectional_records() {
    let (mut a, mut b) = handshake();
    let mut ciphertext = [0; 128];
    let mut out = [0; 128];
    for message in [b"hello".as_slice(), b"".as_slice(), b"test".as_slice()] {
        let n = a.seal(message, &mut ciphertext).unwrap();
        assert_eq!(n, message.len() + TAG_LEN);
        assert_eq!(b.open(&ciphertext[..n], &mut out), Ok(message.len()));
        assert_eq!(&out[..message.len()], message);
        let n = b.seal(message, &mut ciphertext).unwrap();
        assert_eq!(a.open(&ciphertext[..n], &mut out), Ok(message.len()));
        assert_eq!(&out[..message.len()], message);
    }
}

#[test]
fn wrong_expected_peer_fails() {
    let (a, b) = keys();
    let c = IdentityKey::from_seed(&[3; 32]).unwrap();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) = Responder::accept(&c, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(initiator.receive(&second).is_err());
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) = Responder::accept(&b, c.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(initiator.receive(&second).is_err());
}

#[test]
fn rejects_bad_signature_even_when_noise_valid() {
    let (a, b) = keys();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (mut noise, mut proof) =
        create_handshake(&b, a.peer_id().unwrap(), entropy, false, Profile::Ordered).unwrap();
    noise.read_message(&first, &mut []).unwrap();
    proof[0] ^= 1;
    let mut second = [0; SECOND_LEN];
    noise.write_message(&proof, &mut second).unwrap();
    assert!(matches!(
        initiator.receive(&second),
        Err(SessionError::Authentication)
    ));
}

#[test]
fn rejects_bad_initiator_signature() {
    let (a, b) = keys();
    let (mut initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (responder, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    initiator.proof[0] ^= 1;
    let (_, third) = initiator.receive(&second).unwrap();
    assert!(matches!(
        responder.finish(&third),
        Err(SessionError::Authentication)
    ));
}

#[test]
fn rejects_tampered_handshake_and_confirmation() {
    let (a, b) = keys();
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, mut second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    second[SECOND_LEN - 1] ^= 1;
    assert!(initiator.receive(&second).is_err());

    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (responder, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (_, mut ack) = responder.finish(&third).unwrap();
    ack[0] ^= 1;
    assert!(waiting.finish(&ack).is_err());
}

#[test]
fn low_order_dh_rejected() {
    let (a, b) = keys();
    assert!(Responder::accept(&b, a.peer_id().unwrap(), entropy, &[0; FIRST_LEN]).is_err());
    let mut low_order = [0; FIRST_LEN];
    low_order[0] = 1;
    assert!(Responder::accept(&b, a.peer_id().unwrap(), entropy, &low_order).is_err());
}

#[test]
fn replay_closes_transport() {
    let (mut a, mut b) = handshake();
    let mut ciphertext = [0; 64];
    let mut out = [0; 64];
    let n = a.seal(b"one", &mut ciphertext).unwrap();
    assert_eq!(b.open(&ciphertext[..n], &mut out), Ok(3));
    assert!(b.open(&ciphertext[..n], &mut out).is_err());
    assert_eq!(&out[..3], &[0; 3]);
    assert_eq!(
        b.seal(b"closed", &mut ciphertext),
        Err(SessionError::Closed)
    );
}

#[test]
fn records_are_session_specific_and_tamper_evident() {
    let (mut a, mut b) = handshake();
    let (_, mut other_b) = handshake();
    let mut ciphertext = [0; 64];
    let mut out = [0; 64];
    let n = a.seal(b"one", &mut ciphertext).unwrap();
    assert!(other_b.open(&ciphertext[..n], &mut out).is_err());
    ciphertext[0] ^= 1;
    assert!(b.open(&ciphertext[..n], &mut out).is_err());
    assert_eq!(&out[..3], &[0; 3]);
}

#[test]
fn record_size_limits_and_buffer_errors() {
    let (mut a, mut b) = handshake();
    let mut ciphertext = [0; MAX_PLAINTEXT + TAG_LEN];
    let plaintext = [42; MAX_PLAINTEXT];
    let mut output = [0; MAX_PLAINTEXT];
    assert_eq!(a.seal(&plaintext, &mut ciphertext), Ok(ciphertext.len()));
    assert_eq!(b.open(&ciphertext, &mut output), Ok(MAX_PLAINTEXT));
    assert_eq!(output, plaintext);
    assert_eq!(
        a.seal(b"x", &mut [0; TAG_LEN]),
        Err(SessionError::BufferTooSmall)
    );
    assert_eq!(a.seal(b"", &mut ciphertext), Err(SessionError::Closed));
    assert_eq!(
        b.open(&[0; TAG_LEN - 1], &mut output),
        Err(SessionError::InvalidLength)
    );
}

#[test]
fn malformed_handshake_lengths_and_entropy_failure() {
    let (a, b) = keys();
    let expected = b.peer_id().unwrap();
    fn unavailable(_: &mut [u8]) -> Result<(), EntropyError> {
        Err(EntropyError)
    }
    assert!(Initiator::start(&a, expected, unavailable).is_err());
    assert!(matches!(
        Initiator::start(&a, a.peer_id().unwrap(), entropy),
        Err(SessionError::SameIdentity)
    ));
    let (initiator, first) = Initiator::start(&a, expected, entropy).unwrap();
    assert!(matches!(
        Responder::accept(&b, a.peer_id().unwrap(), entropy, &first[..FIRST_LEN - 1]),
        Err(SessionError::InvalidLength)
    ));
    assert!(matches!(
        initiator.receive(&[0; SECOND_LEN + 1]),
        Err(SessionError::InvalidLength)
    ));
}

#[test]
fn ordered_record_budget_exhaustion_closes_both_directions() {
    let (mut a, mut b) = handshake();
    a.sent = MAX_ORDERED_RECORDS - 1;
    b.received = MAX_ORDERED_RECORDS - 1;
    let mut ciphertext = [0; 32];
    let mut output = [0; 16];
    let n = a.seal(b"last", &mut ciphertext).unwrap();
    assert_eq!(b.open(&ciphertext[..n], &mut output), Ok(4));
    assert_eq!(
        a.seal(b"next", &mut ciphertext),
        Err(SessionError::SequenceExhausted)
    );
    assert_eq!(
        a.open(&ciphertext[..n], &mut output),
        Err(SessionError::Closed)
    );
    assert_eq!(
        b.open(&ciphertext[..n], &mut output),
        Err(SessionError::SequenceExhausted)
    );
    assert_eq!(b.seal(b"next", &mut ciphertext), Err(SessionError::Closed));
}
