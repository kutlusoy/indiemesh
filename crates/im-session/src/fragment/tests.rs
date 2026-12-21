use super::*;
use crate::{
    datagram::{Initiator, Responder},
    EntropyError,
};
use im_core::identity::IdentityKey;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn sessions(fragmented: bool) -> (Session, Session) {
    let a = IdentityKey::from_seed(&[1; 32]).unwrap();
    let b = IdentityKey::from_seed(&[2; 32]).unwrap();
    let ap = a.peer_id().unwrap();
    let bp = b.peer_id().unwrap();
    let (initiator, first) = if fragmented {
        Initiator::start_fragmented(&a, bp, entropy)
    } else {
        Initiator::start(&a, bp, entropy)
    }
    .unwrap();
    let (responder, second) = if fragmented {
        Responder::accept_fragmented(&b, ap, entropy, &first)
    } else {
        Responder::accept(&b, ap, entropy, &first)
    }
    .unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (right, confirmation) = responder.finish(&third).unwrap();
    (waiting.finish(&confirmation).unwrap(), right)
}

fn encode(id: u64, total: usize, chunk: usize, index: usize, data: &[u8], out: &mut [u8]) -> usize {
    Fragment {
        layout: Layout::new(id, total, chunk).unwrap(),
        index,
        data,
    }
    .encode(out)
    .unwrap()
}

#[test]
fn golden_vector_and_all_truncations() {
    let mut out = [0xff; 24];
    let n = encode(1, 5, 3, 1, b"de", &mut out);
    assert_eq!(&out[..n], b"I\x01\0\0\0\0\0\0\0\x01\0\x05\0\x03\0\x01de");
    assert_eq!(out[n], 0xff);
    let fragment = Fragment::decode(&out[..n]).unwrap();
    assert_eq!(fragment.layout, Layout::new(1, 5, 3).unwrap());
    assert_eq!(fragment.index, 1);
    assert_eq!(fragment.data, b"de");
    for i in 0..n {
        assert!(Fragment::decode(&out[..i]).is_err());
    }
    assert!(Fragment::decode(&out[..n + 1]).is_err());
}

#[test]
fn invalid_headers_and_limits() {
    for (id, total, chunk) in [
        (0, 1, 1),
        (1, 0, 1),
        (1, 1, 0),
        (1, 1, 2),
        (1, MAX_MESSAGE + 1, 300),
        (1, MAX_MESSAGE, datagram::MAX_PLAINTEXT - HEADER_LEN + 1),
    ] {
        assert_eq!(
            Layout::new(id, total, chunk),
            Err(FragmentError::InvalidHeader)
        );
    }
    assert_eq!(Layout::new(1, 257, 1), Err(FragmentError::TooManyFragments));
    assert_eq!(Layout::new(1, 256, 1).unwrap().count(), 256);
    let layout = Layout::new(1, MAX_MESSAGE, 256).unwrap();
    assert_eq!(layout.count(), MAX_FRAGMENTS);
    assert_eq!(layout.range(255).unwrap(), 65280..65535);
    assert_eq!(layout.range(256), Err(FragmentError::InvalidIndex));
    let mut out = [0; 20];
    let n = encode(1, 3, 2, 0, b"ab", &mut out);
    out[1] = 2;
    assert!(matches!(
        Fragment::decode(&out[..n]),
        Err(FragmentError::InvalidHeader)
    ));
    out[1] = 1;
    out[15] = 2;
    assert!(matches!(
        Fragment::decode(&out[..n]),
        Err(FragmentError::InvalidIndex)
    ));
}

#[test]
fn reassembly_reverse_order_across_all_bitmap_words() {
    let mut storage = [0; 256];
    let mut r = Reassembler::new(&mut storage, 1000).unwrap();
    let mut packet = [0; HEADER_LEN + 1];
    let expected = core::array::from_fn::<_, 256, _>(|i| i as u8);
    for i in (0..256).rev() {
        let n = encode(1, 256, 1, i, &expected[i..i + 1], &mut packet);
        let progress = r.accept(&packet[..n], (255 - i) as u64).unwrap();
        if i == 0 {
            assert_eq!(
                progress,
                Progress::Complete {
                    id: 1,
                    message: &expected
                }
            );
        } else {
            assert_eq!(
                progress,
                Progress::Pending {
                    received: 256 - i,
                    total: 256
                }
            );
        }
    }
    assert_eq!(r.accept(&packet, 256), Err(FragmentError::Stale));
    drop(r);
    assert_eq!(storage, [0; 256]);
}

#[test]
fn duplicates_conflicts_and_retired_ids() {
    let mut storage = [0; 8];
    let mut r = Reassembler::new(&mut storage, 10).unwrap();
    let mut packet = [0; 24];
    let n = encode(4, 4, 2, 0, b"ab", &mut packet);
    assert_eq!(
        r.accept(&packet[..n], 0),
        Ok(Progress::Pending {
            received: 1,
            total: 2
        })
    );
    assert_eq!(r.accept(&packet[..n], 1), Ok(Progress::Duplicate));
    let n = encode(4, 4, 2, 0, b"xx", &mut packet);
    assert_eq!(r.accept(&packet[..n], 2), Err(FragmentError::Conflict));
    let n = encode(4, 4, 2, 1, b"cd", &mut packet);
    assert_eq!(r.accept(&packet[..n], 3), Err(FragmentError::Stale));
    let n = encode(5, 4, 2, 0, b"ab", &mut packet);
    r.accept(&packet[..n], 4).unwrap();
    let n = encode(5, 6, 2, 1, b"cd", &mut packet);
    assert_eq!(r.accept(&packet[..n], 5), Err(FragmentError::Conflict));
    assert_eq!(r.buffer[..6], [0; 6]);
}

#[test]
fn timeout_is_absolute_and_busy_does_not_replace_active() {
    let mut storage = [0; 8];
    let mut r = Reassembler::new(&mut storage, 10).unwrap();
    let mut packet = [0; 24];
    let n = encode(1, 4, 2, 0, b"ab", &mut packet);
    r.accept(&packet[..n], 100).unwrap();
    assert_eq!(r.accept(&packet[..n], 109), Ok(Progress::Duplicate));
    let n = encode(2, 4, 2, 1, b"cd", &mut packet);
    assert_eq!(r.accept(&packet[..n], 109), Err(FragmentError::Busy));
    assert_eq!(r.expire(108), Err(FragmentError::InvalidTime));
    assert_eq!(r.expire(110), Ok(true));
    assert_eq!(r.buffer[..4], [0; 4]);
    let n = encode(1, 4, 2, 1, b"cd", &mut packet);
    assert_eq!(r.accept(&packet[..n], 110), Err(FragmentError::Stale));
    let n = encode(2, 4, 2, 1, b"cd", &mut packet);
    r.accept(&packet[..n], 111).unwrap();
    let n = encode(2, 4, 2, 0, b"ab", &mut packet);
    assert_eq!(
        r.accept(&packet[..n], 112),
        Ok(Progress::Complete {
            id: 2,
            message: b"abcd"
        })
    );
}

#[test]
fn capacity_and_time_failures_do_not_consume_id() {
    let mut storage = [0; 4];
    let mut r = Reassembler::new(&mut storage, 10).unwrap();
    let mut packet = [0; 24];
    let n = encode(99, 5, 2, 0, b"ab", &mut packet);
    assert_eq!(
        r.accept(&packet[..n], 0),
        Err(FragmentError::BufferTooSmall)
    );
    assert_eq!(r.highest, 0);
    let n = encode(1, 2, 2, 0, b"ab", &mut packet);
    assert_eq!(
        r.accept(&packet[..n], u64::MAX),
        Err(FragmentError::InvalidTime)
    );
    assert_eq!(r.highest, 0);
}

#[test]
fn encrypted_reordering_loss_retry_and_duplicate() {
    let (a, b) = sessions(true);
    let mut rx_a = [0; 256];
    let mut rx_b = [0; 256];
    let mut a = MessageSession::new(a, &mut rx_a, 100).unwrap();
    let mut b = MessageSession::new(b, &mut rx_b, 100).unwrap();
    let mut scratch = [0; 128];
    let mut wire = [[0; 64]; 5];
    let message = [42; 70];
    let mut outbound = a.start(&message, 64).unwrap();
    assert_eq!(outbound.id(), 1);
    assert_eq!(outbound.count(), 3);
    let n0 = outbound.seal(0, &mut scratch, &mut wire[0]).unwrap();
    let _lost = outbound.seal(1, &mut scratch, &mut wire[1]).unwrap();
    let n2 = outbound.seal(2, &mut scratch, &mut wire[2]).unwrap();
    let ndup = outbound.seal(0, &mut scratch, &mut wire[3]).unwrap();
    let nretry = outbound.seal(1, &mut scratch, &mut wire[4]).unwrap();
    assert_eq!(scratch, [0; 128]);
    assert_eq!(
        b.receive(&wire[2][..n2], &mut scratch, 0),
        Ok(Progress::Pending {
            received: 1,
            total: 3
        })
    );
    assert_eq!(
        b.receive(&wire[0][..n0], &mut scratch, 1),
        Ok(Progress::Pending {
            received: 2,
            total: 3
        })
    );
    assert_eq!(
        b.receive(&wire[3][..ndup], &mut scratch, 2),
        Ok(Progress::Duplicate)
    );
    assert_eq!(
        b.receive(&wire[4][..nretry], &mut scratch, 3),
        Ok(Progress::Complete {
            id: 1,
            message: &message
        })
    );
    assert_eq!(scratch, [0; 128]);
    assert!(matches!(
        b.receive(&wire[4][..nretry], &mut scratch, 4),
        Err(FragmentError::Datagram(DatagramError::Replay(_)))
    ));
    let n = outbound.seal(2, &mut scratch, &mut wire[0]).unwrap();
    assert_eq!(
        b.receive(&wire[0][..n], &mut scratch, 5),
        Err(FragmentError::Stale)
    );
    let mut next = a.start(b"next", 64).unwrap();
    assert_eq!(next.id(), 2);
    let n = next.seal(0, &mut scratch, &mut wire[0]).unwrap();
    assert_eq!(
        b.receive(&wire[0][..n], &mut scratch, 6),
        Ok(Progress::Complete {
            id: 2,
            message: b"next"
        })
    );
}

#[test]
fn forged_records_and_authenticated_malformed_records() {
    let (mut a, b) = sessions(true);
    let mut storage = [0; 8];
    let mut b = MessageSession::new(b, &mut storage, 20).unwrap();
    let mut packet = [0; 24];
    let mut record = [0; 64];
    let mut scratch = [0; 64];
    let n = encode(1, 4, 2, 0, b"ab", &mut packet);
    let n = a.seal_record(&packet[..n], 64, &mut record).unwrap();
    let mut forged = record;
    forged[n - 1] ^= 1;
    assert_eq!(
        b.receive(&forged[..n], &mut scratch, 0),
        Err(FragmentError::Datagram(DatagramError::Authentication))
    );
    assert_eq!(b.receiver.highest, 0);
    assert_eq!(
        b.receive(&record[..n], &mut scratch, 1),
        Ok(Progress::Pending {
            received: 1,
            total: 2
        })
    );
    let n = a.seal_record(b"invalid", 64, &mut record).unwrap();
    assert_eq!(
        b.receive(&record[..n], &mut scratch, 2),
        Err(FragmentError::InvalidLength)
    );
    assert_eq!(scratch, [0; 64]);
    let n = encode(1, 4, 2, 1, b"cd", &mut packet);
    let n = a.seal_record(&packet[..n], 64, &mut record).unwrap();
    assert_eq!(
        b.receive(&record[..n], &mut scratch, 3),
        Ok(Progress::Complete {
            id: 1,
            message: b"abcd"
        })
    );
}

#[test]
fn profile_separation() {
    let (a, _) = sessions(false);
    let mut buf = [0; 64];
    assert!(matches!(
        MessageSession::new(a, &mut buf, 10),
        Err(FragmentError::Datagram(DatagramError::WrongProfile))
    ));
    let (mut a, mut b) = sessions(true);
    assert_eq!(
        a.seal(b"raw", 64, &mut buf),
        Err(DatagramError::WrongProfile)
    );
    assert_eq!(b.open(b"raw", &mut buf), Err(DatagramError::WrongProfile));
    let a = IdentityKey::from_seed(&[1; 32]).unwrap();
    let b = IdentityKey::from_seed(&[2; 32]).unwrap();
    let (initiator, first) =
        Initiator::start_fragmented(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) = Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(initiator.receive(&second).is_err());
    let (initiator, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) =
        Responder::accept_fragmented(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(initiator.receive(&second).is_err());
}

#[test]
fn outbound_local_limits_and_id_exhaustion() {
    let (a, _) = sessions(true);
    let mut storage = [0; 8];
    let mut a = MessageSession::new(a, &mut storage, 5).unwrap();
    assert!(a.start(b"abc", 40).is_err());
    assert!(a.start(b"", 64).is_err());
    assert!(a.start(&[0; 257], 41).is_err());
    let mut outbound = a.start(b"abc", 64).unwrap();
    assert_eq!(outbound.id(), 1);
    let mut scratch = [0xff; 32];
    let mut record = [0; 64];
    assert_eq!(
        outbound.seal(1, &mut scratch, &mut record),
        Err(FragmentError::InvalidIndex)
    );
    assert_eq!(
        outbound.seal(0, &mut scratch[..1], &mut record),
        Err(FragmentError::BufferTooSmall)
    );
    assert_eq!(scratch, [0xff; 32]);
    assert_eq!(
        outbound.seal(0, &mut scratch, &mut record[..1]),
        Err(FragmentError::Datagram(DatagramError::BufferTooSmall))
    );
    assert_eq!(&scratch[..19], &[0; 19]);
    assert_eq!(outbound.seal(0, &mut scratch, &mut record), Ok(43));
    a.last_id = u64::MAX;
    assert!(matches!(a.start(b"x", 64), Err(FragmentError::IdExhausted)));
}
