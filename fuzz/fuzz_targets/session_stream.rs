#![no_main]
use im_core::identity::IdentityKey;
use im_session::{
    open::{Initiator, Responder},
    EntropyError,
};
use libfuzzer_sys::fuzz_target;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

/// One of the five stream handshake messages, damaged the way the data says: a flipped bit, a cut,
/// an extra octet, or the message before it.
fn damage(message: &[u8], before: &[u8], how: u8, at: usize) -> Vec<u8> {
    let mut out = message.to_vec();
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

// The handshake of the stream sessions (TCP and the routed ones), with and without a shared
// secret, with one message damaged: a damaged message ends the handshake somewhere, an intact one
// gives two sessions that carry traffic both ways.
fuzz_target!(|data: &[u8]| {
    if data.len() < 4 {
        return;
    }
    let with_secret = data[0] & 1 == 1;
    let (which, how, at) = (data[1] % 5, data[2], usize::from(data[3]));
    let psk = [7u8; 32];
    let (a, b) = (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    );
    let (initiator, first) = if with_secret {
        let (i, m) = Initiator::start_psk(&a, None, psk, entropy).unwrap();
        (i, m.to_vec())
    } else {
        let (i, m) = Initiator::start(&a, None, entropy).unwrap();
        (i, m.to_vec())
    };
    let mut damaged = false;
    let mut pass = |index: u8, message: &[u8], before: &[u8]| {
        if which != index {
            return message.to_vec();
        }
        let out = damage(message, before, how, at);
        damaged |= out != message;
        out
    };
    let first_seen = pass(0, &first, &[]);
    let accepted = if with_secret {
        Responder::accept_psk(&b, entropy, &first_seen, &[psk])
    } else {
        Responder::accept(&b, entropy, &first_seen)
    };
    let Ok((responder, second)) = accepted else {
        assert!(damaged);
        return;
    };
    let second_seen = pass(1, &second, &first);
    let Ok((waiting, third, proof)) = initiator.receive(&a, &second_seen) else {
        assert!(damaged);
        return;
    };
    let third_seen = pass(2, &third, &second);
    let proof_seen = pass(3, &proof, &third);
    let Ok(pending) = responder.receive(&b, &third_seen, &proof_seen) else {
        assert!(damaged);
        return;
    };
    assert_eq!(pending.peer(), a.peer_id().unwrap());
    let (mut right, record) = pending.admit(&b).unwrap();
    let record_seen = pass(4, &record, &proof);
    let Ok(mut left) = waiting.finish(&record_seen) else {
        assert!(damaged);
        return;
    };
    assert!(!damaged, "a damaged message went through");
    let mut sealed = [0u8; 64];
    let mut plain = [0u8; 64];
    let n = left.seal(b"ping", &mut sealed).unwrap();
    let m = right.open(&sealed[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"ping");
    let n = right.seal(b"pong", &mut sealed).unwrap();
    let m = left.open(&sealed[..n], &mut plain).unwrap();
    assert_eq!(&plain[..m], b"pong");
});
