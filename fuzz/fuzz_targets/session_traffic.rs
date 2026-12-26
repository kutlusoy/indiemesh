#![no_main]
use im_core::identity::IdentityKey;
use im_session::{
    datagram::{Flight, Session},
    fragment::{MessageSession, Progress},
    open::datagram::{Initiator, Mode, Responder},
    EntropyError,
};
use libfuzzer_sys::fuzz_target;

const MTU: usize = 200;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn pair(mode: Mode) -> (Session, Session) {
    let (a, b) = (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    );
    let (initiator, first) = Initiator::start(&a, None, mode, entropy).unwrap();
    let (responder, second) = Responder::accept(&b, mode, entropy, &first).unwrap();
    let Flight::Accepted((waiting, third, proof)) = initiator.receive_flight(&a, &second) else {
        panic!("second flight")
    };
    let Flight::Accepted(await_proof) = responder.receive_flight(&third) else {
        panic!("third flight")
    };
    let Flight::Accepted(pending) = await_proof.receive_flight(&proof) else {
        panic!("proof")
    };
    let (right, record) = pending.admit(&b).unwrap();
    let Flight::Accepted(left) = waiting.finish_flight(&record) else {
        panic!("responder proof")
    };
    (left, right)
}

fn message(len: usize, salt: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31) ^ salt).collect()
}

/// Records of datagram sessions that are lost, doubled, damaged and out of order: a record opens
/// only once and only as what was sent.
fn datagrams(script: &[u8]) {
    let (mut left, mut right) = pair(Mode::Datagram);
    let mut sent: Vec<(Vec<u8>, Vec<u8>, bool)> = Vec::new();
    let mut out = [0u8; 1500];
    for op in script.chunks(2) {
        let (code, arg) = (op[0], usize::from(*op.get(1).unwrap_or(&0)));
        match code % 4 {
            0 if sent.len() < 64 => {
                let plain = message(arg % 150, code);
                let mut record = [0u8; 1500];
                if let Ok(n) = left.seal(&plain, MTU, &mut record) {
                    sent.push((plain, record[..n].to_vec(), false));
                }
            }
            1 if !sent.is_empty() => {
                let i = arg % sent.len();
                let result = right.open(&sent[i].1, &mut out);
                match (result, sent[i].2) {
                    (Ok(n), false) => {
                        assert_eq!(&out[..n], &sent[i].0[..]);
                        sent[i].2 = true;
                    }
                    (Ok(_), true) => panic!("a record opened twice"),
                    _ => {}
                }
            }
            2 if !sent.is_empty() => {
                let mut damaged = sent[arg % sent.len()].1.clone();
                let at = arg % damaged.len();
                damaged[at] ^= 1 << (arg % 8);
                assert!(right.open(&damaged, &mut out).is_err());
            }
            _ => {
                let cut = arg % 40;
                let _ = right.open(&out[..cut], &mut [0u8; 8]);
            }
        }
    }
}

/// Fragments in any order, doubled or missing: a message completes only as what was sent.
fn fragments(script: &[u8]) {
    let (left, right) = pair(Mode::Fragmented);
    let (mut buffer_a, mut buffer_b) = (vec![0u8; 4096], vec![0u8; 4096]);
    let mut tx = MessageSession::new(left, &mut buffer_a, 1000).unwrap();
    let mut rx = MessageSession::new(right, &mut buffer_b, 1000).unwrap();
    let mut scratch = [0u8; 1500];
    let mut now = 0u64;
    for op in script.chunks(3) {
        let len = (usize::from(op[0]) * 11 + usize::from(*op.get(1).unwrap_or(&0))) % 2500;
        let salt = *op.get(2).unwrap_or(&0);
        let plain = message(len.max(1), salt);
        let Ok(mut outbound) = tx.start(&plain, MTU) else {
            continue;
        };
        let mut records = Vec::new();
        for i in 0..outbound.count() {
            let mut record = [0u8; 1500];
            if let Ok(n) = outbound.seal(i, &mut scratch, &mut record) {
                records.push(record[..n].to_vec());
            }
        }
        // The order, the doubles and the losses come from the octets of the script.
        let mut order: Vec<usize> = (0..records.len()).collect();
        for (k, byte) in op.iter().enumerate() {
            if order.len() > 1 {
                let (x, y) = (usize::from(*byte) % order.len(), k % order.len());
                order.swap(x, y);
            }
            if byte % 7 == 0 && !order.is_empty() {
                order.push(order[usize::from(*byte) % order.len()]);
            }
            if byte % 11 == 0 && !order.is_empty() {
                order.remove(usize::from(*byte) % order.len());
            }
        }
        for i in order {
            now += 1;
            if let Ok(Progress::Complete { message, .. }) = rx.receive(&records[i], &mut scratch, now)
            {
                assert_eq!(message, &plain[..]);
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((mode, script)) = data.split_first() else {
        return;
    };
    if mode % 2 == 0 {
        datagrams(script);
    } else {
        fragments(script);
    }
});
