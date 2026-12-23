use super::*;
use im_core::identity::IdentityKey;

fn handshake() -> (Session, Session) {
    let (a, b) = (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    );
    crate::open::tests::session(&a, &b)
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
