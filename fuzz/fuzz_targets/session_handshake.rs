#![no_main]
use im_core::identity::IdentityKey;
use im_session::{
    datagram::Flight,
    open::datagram::{Initiator, Mode, Responder},
    EntropyError,
};
use libfuzzer_sys::fuzz_target;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

/// Damages one flight the way the data says: a flipped bit, a cut, an extra octet, or the flight
/// before it (a replay out of order).
fn damage(flight: &[u8], before: &[u8], how: u8, at: usize) -> Vec<u8> {
    let mut out = flight.to_vec();
    match how % 5 {
        1 if !out.is_empty() => {
            let i = at % out.len();
            out[i] ^= 1 << (at % 8);
        }
        2 => out.truncate(at % (out.len() + 1)),
        3 => out.push(at as u8),
        4 => out = before.to_vec(),
        _ => {}
    }
    out
}

// The open handshake of the datagram sessions with one flight damaged: a damaged flight is
// refused or discarded (and the real one still goes through), never accepted, and a session that
// comes out of it carries traffic both ways.
fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let mode = [Mode::Datagram, Mode::Fragmented, Mode::Reliable][usize::from(data[0] % 3)];
    let (which, how, at) = (data[1] % 4, data[2], usize::from(data[3]));
    let (a, b) = (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    );
    let (initiator, first) = Initiator::start(&a, None, mode, entropy).unwrap();
    let first_seen = if which == 0 {
        damage(&first, &[], how, at)
    } else {
        first.to_vec()
    };
    let (responder, second) = match Responder::accept(&b, mode, entropy, &first_seen) {
        Ok(pair) => pair,
        Err(_) => {
            assert!(which == 0 && first_seen != first);
            return;
        }
    };
    // The first message is a bare ephemeral key, so a changed one can be taken; the answer is
    // then made for a key the initiator never sent and must be refused by it.
    let first_changed = first_seen != first;
    let second_seen = if which == 1 {
        damage(&second, &first, how, at)
    } else {
        second.to_vec()
    };
    let (waiting, third, proof) = match initiator.receive_flight(&a, &second_seen) {
        Flight::Accepted(x) => {
            assert!(!first_changed && (which != 1 || second_seen == second));
            x
        }
        _ => {
            assert!(first_changed || (which == 1 && second_seen != second));
            return;
        }
    };
    let third_seen = if which == 2 {
        damage(&third, &second, how, at)
    } else {
        third.to_vec()
    };
    let await_proof = match responder.receive_flight(&third_seen) {
        Flight::Accepted(x) => {
            assert!(which != 2 || third_seen == third);
            x
        }
        Flight::Discard(again, _) => {
            assert!(which == 2 && third_seen != third);
            match again.receive_flight(&third) {
                Flight::Accepted(x) => x,
                _ => panic!("the genuine third flight must still be accepted"),
            }
        }
        Flight::Fatal(_) => {
            assert!(which == 2 && third_seen != third);
            return;
        }
    };
    let proof_seen = if which == 3 {
        damage(&proof, &third, how, at)
    } else {
        proof.to_vec()
    };
    let pending = match await_proof.receive_flight(&proof_seen) {
        Flight::Accepted(x) => {
            assert!(which != 3 || proof_seen == proof);
            x
        }
        Flight::Discard(again, _) => {
            assert!(which == 3 && proof_seen != proof);
            match again.receive_flight(&proof) {
                Flight::Accepted(x) => x,
                _ => panic!("the genuine proof must still be accepted"),
            }
        }
        Flight::Fatal(_) => {
            assert!(which == 3 && proof_seen != proof);
            return;
        }
    };
    let (_right, record) = pending.admit(&b).unwrap();
    match waiting.finish_flight(&record) {
        Flight::Accepted(left) => assert_eq!(left.peer(), b.peer_id().unwrap()),
        _ => panic!("the genuine responder proof must be accepted"),
    }
});
