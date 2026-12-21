use super::*;
use crate::{
    datagram::{Initiator, Responder},
    EntropyError,
};
use im_core::identity::IdentityKey;

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn sessions() -> (Session, Session) {
    let a = IdentityKey::from_seed(&[1; 32]).unwrap();
    let b = IdentityKey::from_seed(&[2; 32]).unwrap();
    let (initiator, first) = Initiator::start_reliable(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (responder, second) =
        Responder::accept_reliable(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    let (waiting, third) = initiator.receive(&second).unwrap();
    let (right, confirmation) = responder.finish(&third).unwrap();
    (waiting.finish(&confirmation).unwrap(), right)
}

fn config() -> Config {
    Config {
        mtu: 64,
        window: 3,
        min_interval_ms: 1,
        retry_ms: 10,
        send_timeout_ms: 100,
        receive_timeout_ms: 100,
        max_attempts: 3,
    }
}

fn emit(link: &mut ReliableSession<'_>, time: u64, packet: &mut [u8]) -> usize {
    let mut scratch = [0; 64];
    link.poll(time, &mut scratch, packet).unwrap().unwrap()
}

fn recv<'a>(link: &'a mut ReliableSession<'_>, time: u64, packet: &[u8]) -> Event<'a> {
    let mut scratch = [0; 64];
    let event = link.receive(packet, &mut scratch, time).unwrap();
    assert_eq!(scratch, [0; 64]);
    event
}

#[test]
fn ack_golden_vector_and_validation() {
    let layout = Layout::new(1, 100, 24).unwrap();
    let ack = Ack {
        layout,
        base: 1,
        mask: 0b1010,
    };
    let bytes = ack.encode();
    assert_eq!(&bytes, b"I\x02\0\0\0\0\0\0\0\x01\0\x64\0\x18\0\x01\0\x0a");
    assert_eq!(Ack::decode(&bytes), Ok(ack));
    for n in 0..ACK_LEN {
        assert_eq!(Ack::decode(&bytes[..n]), Err(Error::InvalidAck));
    }
    for (base, mask) in [(6, 0), (5, 2), (0, 1), (4, 2)] {
        assert_eq!(
            Ack::decode(&Ack { layout, base, mask }.encode()),
            Err(Error::InvalidAck)
        );
    }
    assert_eq!(
        Ack::decode(&Ack::complete(layout).encode()),
        Ok(Ack::complete(layout))
    );
}

#[test]
fn selective_retry_and_lost_final_ack_deliver_once() {
    let (left, right) = sessions();
    let mut a_tx = [0; 128];
    let mut a_rx = [0; 128];
    let mut b_tx = [0; 128];
    let mut b_rx = [0; 128];
    let mut a = ReliableSession::new(left, &mut a_tx, &mut a_rx, config()).unwrap();
    let mut b = ReliableSession::new(right, &mut b_tx, &mut b_rx, config()).unwrap();
    let msg = core::array::from_fn::<_, 100, _>(|i| i as u8);
    let mut packet = [0; 64];
    let mut scratch = [0; 64];
    assert_eq!(a.start(&msg, 0), Ok(1));
    let n = emit(&mut a, 0, &mut packet);
    let lost = packet;
    assert_eq!(n, 64);
    assert_eq!(a.poll(0, &mut scratch, &mut packet), Ok(None));
    let n = emit(&mut a, 1, &mut packet);
    assert!(matches!(
        recv(&mut b, 1, &packet[..n]),
        Event::Data(Progress::Pending {
            received: 1,
            total: 5
        })
    ));
    let n = emit(&mut a, 2, &mut packet);
    assert!(matches!(
        recv(&mut b, 2, &packet[..n]),
        Event::Data(Progress::Pending {
            received: 2,
            total: 5
        })
    ));
    let n = emit(&mut b, 2, &mut packet);
    assert_eq!(recv(&mut a, 2, &packet[..n]), Event::Ack);
    assert_eq!(a.poll(3, &mut scratch, &mut packet), Ok(None));
    assert_eq!(a.flight.as_ref().unwrap().slots[1].acked, true);
    assert_eq!(a.flight.as_ref().unwrap().slots[2].acked, true);
    let n = emit(&mut a, 10, &mut packet);
    assert_ne!(&packet[..n], &lost[..n]);
    assert!(matches!(
        recv(&mut b, 10, &packet[..n]),
        Event::Data(Progress::Pending {
            received: 3,
            total: 5
        })
    ));
    let n = emit(&mut b, 10, &mut packet);
    recv(&mut a, 10, &packet[..n]);
    assert_eq!(a.flight.as_ref().unwrap().base, 3);
    let n = emit(&mut a, 11, &mut packet);
    assert!(matches!(
        recv(&mut b, 11, &packet[..n]),
        Event::Data(Progress::Pending {
            received: 4,
            total: 5
        })
    ));
    let n = emit(&mut a, 12, &mut packet);
    assert_eq!(
        recv(&mut b, 12, &packet[..n]),
        Event::Data(Progress::Complete {
            id: 1,
            message: &msg
        })
    );
    emit(&mut b, 12, &mut packet); // Complete acknowledgment is lost.
    assert_eq!(a.status(), SendStatus::Sending(1));
    let n = emit(&mut a, 21, &mut packet);
    assert_eq!(recv(&mut b, 21, &packet[..n]), Event::Retired);
    let n = emit(&mut b, 21, &mut packet);
    assert_eq!(recv(&mut a, 21, &packet[..n]), Event::Ack);
    assert_eq!(a.status(), SendStatus::Delivered(1));
    assert_eq!(a.send_buffer[..100], [0; 100]);
    assert_eq!(a.start(b"next", 22), Ok(2));
    let n = emit(&mut a, 22, &mut packet);
    assert_eq!(
        recv(&mut b, 22, &packet[..n]),
        Event::Data(Progress::Complete {
            id: 2,
            message: b"next"
        })
    );
}

#[test]
fn retry_limit_and_deadline_retire_transmit_buffer() {
    let (left, _) = sessions();
    let mut tx = [0; 128];
    let mut rx = [0; 128];
    let mut a = ReliableSession::new(left, &mut tx, &mut rx, config()).unwrap();
    let mut packet = [0; 64];
    let mut scratch = [0; 64];
    a.start(b"lost", 0).unwrap();
    for t in [0, 10, 20] {
        emit(&mut a, t, &mut packet);
    }
    assert_eq!(a.poll(30, &mut scratch, &mut packet), Ok(None));
    assert_eq!(a.status(), SendStatus::Failed(1));
    assert_eq!(&a.send_buffer[..4], &[0; 4]);
    assert_eq!(a.start(b"again", 31), Err(Error::AssociationFailed));
    drop(a);
    let (left, _) = sessions();
    let mut a = ReliableSession::new(left, &mut tx, &mut rx, config()).unwrap();
    a.start(b"late", 0).unwrap();
    a.tick(100).unwrap();
    assert_eq!(a.status(), SendStatus::Failed(1));
    assert_eq!(a.tick(99), Err(FragmentError::InvalidTime.into()));
}

#[test]
fn malicious_ack_cannot_ack_unsent_or_change_layout() {
    let (left, mut right) = sessions();
    let mut tx = [0; 128];
    let mut rx = [0; 128];
    let mut a = ReliableSession::new(left, &mut tx, &mut rx, config()).unwrap();
    a.start(&[7; 100], 0).unwrap();
    let mut record = [0; 64];
    let mut scratch = [0; 64];
    emit(&mut a, 0, &mut record);
    let layout = a.flight.as_ref().unwrap().layout;
    for ack in [
        Ack::complete(layout),
        Ack {
            layout,
            base: 0,
            mask: 2,
        },
        Ack {
            layout: Layout::new(1, 99, 24).unwrap(),
            base: 1,
            mask: 0,
        },
        Ack {
            layout: Layout::new(2, 100, 24).unwrap(),
            base: 1,
            mask: 0,
        },
    ] {
        let n = right.seal_record(&ack.encode(), 64, &mut record).unwrap();
        assert_eq!(
            a.receive(&record[..n], &mut scratch, 1),
            Err(Error::InvalidAck)
        );
        assert_eq!(a.flight.as_ref().unwrap().base, 0);
        assert_eq!(a.status(), SendStatus::Sending(1));
    }
    let ack = Ack {
        layout,
        base: 1,
        mask: 0,
    };
    let n = right.seal_record(&ack.encode(), 64, &mut record).unwrap();
    record[n - 1] ^= 1;
    assert_eq!(
        a.receive(&record[..n], &mut scratch, 1),
        Err(DatagramError::Authentication.into())
    );
    assert_eq!(a.flight.as_ref().unwrap().base, 0);
    record[n - 1] ^= 1;
    assert_eq!(recv(&mut a, 1, &record[..n]), Event::Ack);
    assert_eq!(a.flight.as_ref().unwrap().base, 1);
    assert_eq!(a.status(), SendStatus::Sending(1));
}

#[test]
fn expiry_clears_pending_partial_ack_and_stale_fragment_is_rejected() {
    let (left, right) = sessions();
    let mut at = [0; 128];
    let mut ar = [0; 128];
    let mut bt = [0; 128];
    let mut br = [0; 128];
    let mut a = ReliableSession::new(left, &mut at, &mut ar, config()).unwrap();
    let mut c = config();
    c.receive_timeout_ms = 5;
    let mut b = ReliableSession::new(right, &mut bt, &mut br, c).unwrap();
    a.start(&[3; 50], 0).unwrap();
    let mut record = [0; 64];
    let mut scratch = [0; 64];
    let n = emit(&mut a, 0, &mut record);
    recv(&mut b, 0, &record[..n]);
    assert!(b.pending_ack.is_some());
    b.tick(5).unwrap();
    assert_eq!(b.pending_ack, None);
    assert_eq!(b.poll(5, &mut scratch, &mut record), Ok(None));
    let n = emit(&mut a, 10, &mut record);
    assert_eq!(
        b.receive(&record[..n], &mut scratch, 10),
        Err(FragmentError::Stale.into())
    );
}

#[test]
fn profile_separation() {
    let (mut a, mut b) = sessions();
    let mut buf = [0; 64];
    assert_eq!(
        a.seal(b"raw", 64, &mut buf),
        Err(DatagramError::WrongProfile)
    );
    assert_eq!(b.open(b"raw", &mut buf), Err(DatagramError::WrongProfile));
    assert!(matches!(
        super::super::MessageSession::new(a, &mut buf, 10),
        Err(FragmentError::Datagram(DatagramError::WrongProfile))
    ));
    let a = IdentityKey::from_seed(&[1; 32]).unwrap();
    let b = IdentityKey::from_seed(&[2; 32]).unwrap();
    let (init, first) = Initiator::start_reliable(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) =
        Responder::accept_fragmented(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(init.receive(&second).is_err());
    let (init, first) = Initiator::start_fragmented(&a, b.peer_id().unwrap(), entropy).unwrap();
    let (_, second) =
        Responder::accept_reliable(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
    assert!(init.receive(&second).is_err());
}

#[test]
fn bounded_window_wrap_and_bidirectional_full_message() {
    let (left, right) = sessions();
    let mut at = [0; 512];
    let mut ar = [0; 512];
    let mut bt = [0; 512];
    let mut br = [0; 512];
    let mut c = config();
    c.mtu = 42; // Two data bytes per fragment.
    c.window = 16;
    c.send_timeout_ms = 5000;
    c.receive_timeout_ms = 5000;
    c.retry_ms = 80;
    let mut a = ReliableSession::new(left, &mut at, &mut ar, c).unwrap();
    let mut b = ReliableSession::new(right, &mut bt, &mut br, c).unwrap();
    let message_a = [7; 512];
    let message_b = [9; 512];
    a.start(&message_a, 0).unwrap();
    b.start(&message_b, 0).unwrap();
    let mut pa = [0; 64];
    let mut pb = [0; 64];
    let mut scratch = [0; 64];
    let mut delivered_a = 0;
    let mut delivered_b = 0;
    for t in 0..5000 {
        let na = a.poll(t, &mut scratch, &mut pa).unwrap();
        let nb = b.poll(t, &mut scratch, &mut pb).unwrap();
        if let Some(n) = na {
            if let Event::Data(Progress::Complete { message, .. }) = recv(&mut b, t, &pa[..n]) {
                assert_eq!(message, &message_a);
                delivered_b += 1;
            }
        }
        if let Some(n) = nb {
            if let Event::Data(Progress::Complete { message, .. }) = recv(&mut a, t, &pb[..n]) {
                assert_eq!(message, &message_b);
                delivered_a += 1;
            }
        }
        if a.status() == SendStatus::Delivered(1) && b.status() == SendStatus::Delivered(1) {
            break;
        }
    }
    assert_eq!((delivered_a, delivered_b), (1, 1));
    assert_eq!(a.status(), SendStatus::Delivered(1));
    assert_eq!(b.status(), SendStatus::Delivered(1));
}
