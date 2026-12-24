use super::*;
use crate::EntropyError;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn id(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

struct Flight {
    third: [u8; THIRD_LEN],
    initiator_proof: [u8; PROOF_RECORD_LEN],
    responder: Responder,
    waiting: AwaitProof,
}

fn flight(a: &IdentityKey, b: &IdentityKey, expected: Option<PeerId>) -> Flight {
    let (initiator, first) = Initiator::start(a, expected, entropy).unwrap();
    let (responder, second) = Responder::accept(b, entropy, &first).unwrap();
    let (waiting, third, initiator_proof) = initiator.receive(a, &second).unwrap();
    Flight {
        third,
        initiator_proof,
        responder,
        waiting,
    }
}

pub(crate) fn session(a: &IdentityKey, b: &IdentityKey) -> (Session, Session) {
    let f = flight(a, b, None);
    let pending = f
        .responder
        .receive(b, &f.third, &f.initiator_proof)
        .unwrap();
    assert_eq!(pending.peer(), a.peer_id().unwrap());
    let (right, proof) = pending.admit(b).unwrap();
    let left = f.waiting.finish(&proof).unwrap();
    assert_eq!(left.peer(), b.peer_id().unwrap());
    (left, right)
}

#[test]
fn strangers_learn_each_other_and_exchange_records() {
    let (a, b) = (id(1), id(2));
    let (mut left, mut right) = session(&a, &b);
    let mut ciphertext = [0; 64];
    let mut out = [0; 64];
    for message in [b"hello".as_slice(), b"".as_slice()] {
        let n = left.seal(message, &mut ciphertext).unwrap();
        assert_eq!(right.open(&ciphertext[..n], &mut out), Ok(message.len()));
        let n = right.seal(message, &mut ciphertext).unwrap();
        assert_eq!(left.open(&ciphertext[..n], &mut out), Ok(message.len()));
    }
}

#[test]
fn message_lengths_are_fixed() {
    let (a, b) = (id(1), id(2));
    let (initiator, first) = Initiator::start(&a, None, entropy).unwrap();
    assert_eq!(first.len(), FIRST_LEN);
    let (_, second) = Responder::accept(&b, entropy, &first).unwrap();
    assert_eq!(second.len(), SECOND_LEN);
    let (_, third, record) = initiator.receive(&a, &second).unwrap();
    assert_eq!((third.len(), record.len()), (THIRD_LEN, PROOF_RECORD_LEN));
}

#[test]
fn pinned_responder_must_match() {
    let (a, b, c) = (id(1), id(2), id(3));
    let f = flight(&a, &b, Some(c.peer_id().unwrap()));
    let pending = f
        .responder
        .receive(&b, &f.third, &f.initiator_proof)
        .unwrap();
    let (_, proof) = pending.admit(&b).unwrap();
    assert_eq!(
        f.waiting.finish(&proof).err(),
        Some(SessionError::Authentication)
    );
    let f = flight(&a, &b, Some(b.peer_id().unwrap()));
    let pending = f
        .responder
        .receive(&b, &f.third, &f.initiator_proof)
        .unwrap();
    let (_, proof) = pending.admit(&b).unwrap();
    assert!(f.waiting.finish(&proof).is_ok());
}

#[test]
fn proof_cannot_move_to_another_handshake() {
    let (a, b) = (id(1), id(2));
    let one = flight(&a, &b, None);
    let two = flight(&a, &b, None);
    assert!(two
        .responder
        .receive(&b, &two.third, &one.initiator_proof)
        .is_err());
}

#[test]
fn replayed_victim_proof_does_not_authenticate_another_initiator() {
    let (a, b, m) = (id(1), id(2), id(9));
    let victim = flight(&a, &b, None);
    let attack = flight(&m, &b, None);
    assert!(attack
        .responder
        .receive(&b, &attack.third, &victim.initiator_proof)
        .is_err());
}

#[test]
fn responder_proof_is_not_accepted_as_initiator_proof() {
    let (a, b) = (id(1), id(2));
    let f = flight(&a, &b, None);
    let pending = f
        .responder
        .receive(&b, &f.third, &f.initiator_proof)
        .unwrap();
    let (_, responder_proof) = pending.admit(&b).unwrap();
    let g = flight(&a, &b, None);
    assert!(g.responder.receive(&b, &g.third, &responder_proof).is_err());
}

#[test]
fn role_is_part_of_the_signed_input() {
    let hash = [7; HASH_LEN];
    assert_ne!(
        proof_input(INITIATOR_ROLE, &hash),
        proof_input(RESPONDER_ROLE, &hash)
    );
}

#[test]
fn reflected_initiator_proof_is_rejected_by_the_initiator() {
    let (a, b) = (id(1), id(2));
    let (initiator, first) = Initiator::start(&a, None, entropy).unwrap();
    let (responder, second) = Responder::accept(&b, entropy, &first).unwrap();
    let (waiting, third, proof) = initiator.receive(&a, &second).unwrap();
    drop((responder, third));
    assert!(waiting.finish(&proof).is_err());
}

#[test]
fn same_identity_is_rejected() {
    let a = id(1);
    let f = flight(&a, &a, None);
    assert_eq!(
        f.responder.receive(&a, &f.third, &f.initiator_proof).err(),
        Some(SessionError::SameIdentity)
    );
}

#[test]
fn wrong_local_key_is_rejected() {
    let (a, b, c) = (id(1), id(2), id(3));
    let (initiator, first) = Initiator::start(&a, None, entropy).unwrap();
    let (responder, second) = Responder::accept(&b, entropy, &first).unwrap();
    assert!(initiator.receive(&c, &second).is_err());
    let f = flight(&a, &b, None);
    assert!(f
        .responder
        .receive(&c, &f.third, &f.initiator_proof)
        .is_err());
    drop(responder);
}

#[test]
fn tampered_or_truncated_input_fails() {
    let (a, b) = (id(1), id(2));
    let f = flight(&a, &b, None);
    let mut third = f.third;
    third[0] ^= 1;
    assert!(f.responder.receive(&b, &third, &f.initiator_proof).is_err());
    let f = flight(&a, &b, None);
    assert_eq!(
        f.responder
            .receive(&b, &f.third, &f.initiator_proof[1..])
            .err(),
        Some(SessionError::InvalidLength)
    );
    let f = flight(&a, &b, None);
    let mut proof = f.initiator_proof;
    proof[PROOF_RECORD_LEN - 1] ^= 1;
    assert!(f.responder.receive(&b, &f.third, &proof).is_err());
}

#[test]
fn a_shared_secret_opens_the_session_and_is_renewed() {
    let (a, b) = (id(1), id(2));
    let (mine, other) = ([5u8; 32], [6u8; 32]);
    let (initiator, first) = Initiator::start_psk(&a, None, mine, entropy).unwrap();
    assert_eq!(first.len(), FIRST_PSK_LEN);
    let (responder, second) = Responder::accept_psk(&b, entropy, &first, &[other, mine]).unwrap();
    let (waiting, third, proof) = initiator.receive(&a, &second).unwrap();
    let pending = responder.receive(&b, &third, &proof).unwrap();
    assert!(pending.uses_psk());
    let (next_b, next_a) = (pending.next_psk(), waiting.next_psk());
    assert_eq!(next_a, next_b);
    assert_ne!(next_a, Some(mine));
    let (mut right, reply) = pending.admit(&b).unwrap();
    let mut left = waiting.finish(&reply).unwrap();
    let mut ciphertext = [0; 64];
    let mut out = [0; 64];
    let n = left.seal(b"hello", &mut ciphertext).unwrap();
    assert_eq!(right.open(&ciphertext[..n], &mut out), Ok(5));
}

#[test]
fn an_unknown_secret_is_refused_and_a_plain_session_has_none() {
    let (a, b) = (id(1), id(2));
    let (_, first) = Initiator::start_psk(&a, None, [5; 32], entropy).unwrap();
    assert!(Responder::accept_psk(&b, entropy, &first, &[[6; 32]]).is_err());
    assert!(Responder::accept_psk(&b, entropy, &first, &[]).is_err());
    let f = flight(&a, &b, None);
    let pending = f
        .responder
        .receive(&b, &f.third, &f.initiator_proof)
        .unwrap();
    assert!(!pending.uses_psk());
    assert_eq!(f.waiting.next_psk(), None);
}
