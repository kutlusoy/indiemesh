use super::*;
use im_core::replay::ReplayError;
use im_session::{
    datagram::OVERHEAD,
    open::{cookie::CookieGate, datagram as open_datagram},
};
use std::{net::Ipv4Addr, thread};

const WAIT: Duration = Duration::from_secs(2);
const MTU: usize = 200;

fn sockets() -> (UdpSocket, UdpSocket) {
    let a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    a.connect(b.local_addr().unwrap()).unwrap();
    b.connect(a.local_addr().unwrap()).unwrap();
    (a, b)
}

fn keys() -> (IdentityKey, IdentityKey) {
    (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    )
}

fn links() -> (UdpLink, UdpLink) {
    let (a, b) = keys();
    let (left, right) = sockets();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            UdpLink::accept(
                &Admission::default(),
                right,
                &b,
                a.peer_id().unwrap(),
                MTU,
                WAIT,
            )
            .unwrap()
        });
        let client = UdpLink::initiate(left, &a, b.peer_id().unwrap(), MTU, WAIT).unwrap();
        (client, server.join().unwrap())
    })
}

#[test]
fn encrypted_udp_and_loss_reordering_replay() {
    let (mut a, mut b) = links();
    let mut packets = [[0; MTU]; 4];
    for (i, packet) in packets.iter_mut().enumerate() {
        a.session.seal(&[i as u8], MTU, packet).unwrap();
    }
    for i in [2, 0, 2, 3] {
        a.socket.send(&packets[i][..OVERHEAD + 1]).unwrap();
    }
    let mut out = [0; 1];
    assert_eq!(b.receive(&mut out, WAIT).unwrap(), 1);
    assert_eq!(out, [2]);
    assert_eq!(b.receive(&mut out, WAIT).unwrap(), 1);
    assert_eq!(out, [0]);
    assert!(matches!(
        b.receive(&mut out, WAIT),
        Err(UdpError::Datagram(DatagramError::Replay(
            ReplayError::Duplicate
        )))
    ));
    assert_eq!(b.receive(&mut out, WAIT).unwrap(), 1);
    assert_eq!(out, [3]);
    b.send(b"x", WAIT).unwrap();
    assert_eq!(a.receive(&mut out, WAIT).unwrap(), 1);
    assert_eq!(out, *b"x");
}

#[test]
fn oversized_datagram_and_timeout_do_not_break_session() {
    let (mut a, mut b) = links();
    a.socket.send(&[0; MTU + 100]).unwrap();
    let mut output = [0; MTU];
    assert!(b.receive(&mut output, WAIT).is_err());
    assert!(matches!(
        b.receive(&mut output, Duration::from_millis(100)),
        Err(UdpError::Timeout)
    ));
    a.send(b"valid", WAIT).unwrap();
    assert_eq!(b.receive(&mut output, WAIT).unwrap(), 5);
    assert_eq!(&output[..5], b"valid");
}

#[test]
fn invalid_mtu_and_oversized_handshake_are_rejected() {
    let (a, b) = keys();
    let (left, _right) = sockets();
    assert!(matches!(
        UdpLink::initiate(left, &a, b.peer_id().unwrap(), SECOND_LEN - 1, WAIT),
        Err(UdpError::InvalidMtu)
    ));
    let (left, right) = sockets();
    left.send(&[0; FIRST_LEN + 100]).unwrap();
    assert!(matches!(
        UdpLink::accept(
            &Admission::default(),
            right,
            &b,
            a.peer_id().unwrap(),
            MTU,
            Duration::from_millis(40)
        ),
        Err(UdpError::Timeout)
    ));
}

#[test]
fn invalid_local_settings_do_not_send_or_consume_admission() {
    let (a, b) = keys();
    let expected = b.peer_id().unwrap();
    let (left, right) = sockets();
    let mut buffer = [0; 16];
    assert!(matches!(
        UdpMessageLink::initiate(left, &a, expected, MTU, WAIT, &mut buffer, 0),
        Err(UdpError::Fragment(FragmentError::InvalidTime))
    ));
    right.set_nonblocking(true).unwrap();
    assert_eq!(
        right.recv(&mut buffer).unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );

    let admission = Admission::new(crate::admission::Config {
        attempts_per_source: 1,
        ..crate::admission::Config::default()
    })
    .unwrap();
    let config = ReliableConfig {
        mtu: MTU,
        window: 0,
        min_interval_ms: 1,
        retry_ms: 10,
        send_timeout_ms: 100,
        receive_timeout_ms: 100,
        max_attempts: 3,
    };
    let (_left, right) = sockets();
    let source = right.peer_addr().unwrap().ip();
    let mut tx = [0; 16];
    let mut rx = [0; 16];
    assert!(matches!(
        UdpReliableLink::accept(
            &admission,
            right,
            &a,
            expected,
            config,
            WAIT,
            &mut tx,
            &mut rx,
        ),
        Err(UdpError::Reliable(ReliableError::InvalidConfig))
    ));

    let (_left, right) = sockets();
    assert!(matches!(
        UdpLink::accept(&admission, right, &a, expected, SECOND_LEN - 1, WAIT),
        Err(UdpError::InvalidMtu)
    ));

    let (_left, right) = sockets();
    let config = ReliableConfig {
        window: 1,
        ..config
    };
    assert!(matches!(
        UdpReliableLink::accept(
            &admission,
            right,
            &a,
            expected,
            config,
            WAIT,
            &mut tx,
            &mut [],
        ),
        Err(UdpError::Reliable(ReliableError::Fragment(
            FragmentError::InvalidLength
        )))
    ));
    assert!(admission.acquire(source, WAIT).is_ok());
}

fn relay(input: &UdpSocket, output: &UdpSocket, count: usize) {
    input.set_read_timeout(Some(WAIT)).unwrap();
    output.set_write_timeout(Some(WAIT)).unwrap();
    let mut packet = [0; MTU + 1];
    for _ in 0..count {
        let n = input.recv(&mut packet).unwrap();
        assert!(n <= MTU);
        assert_eq!(output.send(&packet[..n]).unwrap(), n);
    }
}

#[test]
fn end_to_end_datagrams_over_two_controlled_relays() {
    let (a, b) = keys();
    let (left, relay1_front) = sockets();
    let (relay1_back, relay2_front) = sockets();
    let (relay2_back, right) = sockets();
    thread::scope(|scope| {
        let f1 = scope.spawn(|| relay(&relay1_front, &relay1_back, 3));
        let r1 = scope.spawn(|| relay(&relay1_back, &relay1_front, 3));
        let f2 = scope.spawn(|| relay(&relay2_front, &relay2_back, 3));
        let r2 = scope.spawn(|| relay(&relay2_back, &relay2_front, 3));
        let server = scope.spawn(|| {
            let mut link = UdpLink::accept(
                &Admission::default(),
                right,
                &b,
                a.peer_id().unwrap(),
                MTU,
                WAIT,
            )
            .unwrap();
            let mut data = [0; 32];
            assert_eq!(link.receive(&mut data, WAIT).unwrap(), 4);
            assert_eq!(&data[..4], b"data");
            link.send(b"reply", WAIT).unwrap();
        });
        let mut link = UdpLink::initiate(left, &a, b.peer_id().unwrap(), MTU, WAIT).unwrap();
        link.send(b"data", WAIT).unwrap();
        let mut data = [0; 32];
        assert_eq!(link.receive(&mut data, WAIT).unwrap(), 5);
        assert_eq!(&data[..5], b"reply");
        server.join().unwrap();
        f1.join().unwrap();
        r1.join().unwrap();
        f2.join().unwrap();
        r2.join().unwrap();
    });
}

#[test]
fn fragmented_messages_over_two_controlled_relays() {
    let (a, b) = keys();
    let (left, relay1_front) = sockets();
    let (relay1_back, relay2_front) = sockets();
    let (relay2_back, right) = sockets();
    let message = core::array::from_fn::<_, 1000, _>(|i| (i % 251) as u8);
    thread::scope(|scope| {
        // Seven data fragments at a 200-octet MTU, plus two handshake messages.
        let f1 = scope.spawn(|| relay(&relay1_front, &relay1_back, 9));
        let r1 = scope.spawn(|| relay(&relay1_back, &relay1_front, 3));
        let f2 = scope.spawn(|| relay(&relay2_front, &relay2_back, 9));
        let r2 = scope.spawn(|| relay(&relay2_back, &relay2_front, 3));
        let server = scope.spawn(|| {
            let mut storage = [0; 1200];
            let mut link = UdpMessageLink::accept(
                &Admission::default(),
                right,
                &b,
                a.peer_id().unwrap(),
                MTU,
                WAIT,
                &mut storage,
                2000,
            )
            .unwrap();
            for index in 0..7 {
                let progress = link.receive(WAIT).unwrap();
                if index == 6 {
                    assert_eq!(
                        progress,
                        Progress::Complete {
                            id: 1,
                            message: &message
                        }
                    );
                } else {
                    assert_eq!(
                        progress,
                        Progress::Pending {
                            received: index + 1,
                            total: 7
                        }
                    );
                }
            }
            link.send_message(b"reply", WAIT).unwrap();
        });
        let mut storage = [0; 64];
        let mut link = UdpMessageLink::initiate(
            left,
            &a,
            b.peer_id().unwrap(),
            MTU,
            WAIT,
            &mut storage,
            2000,
        )
        .unwrap();
        assert_eq!(link.send_message(&message, WAIT).unwrap(), 1);
        assert_eq!(
            link.receive(WAIT).unwrap(),
            Progress::Complete {
                id: 1,
                message: b"reply"
            }
        );
        server.join().unwrap();
        f1.join().unwrap();
        r1.join().unwrap();
        f2.join().unwrap();
        r2.join().unwrap();
    });
}

#[test]
fn reliable_udp_recovers_dropped_packet_and_ack() {
    let (a, b) = keys();
    let (left, right) = sockets();
    let config = ReliableConfig {
        mtu: MTU,
        window: 4,
        min_interval_ms: 1,
        retry_ms: 60,
        send_timeout_ms: 1500,
        receive_timeout_ms: 1500,
        max_attempts: 8,
    };
    let mut at = [0; 1024];
    let mut ar = [0; 1024];
    let mut bt = [0; 1024];
    let mut br = [0; 1024];
    let (mut client, mut server) = thread::scope(|scope| {
        let s = scope.spawn(|| {
            UdpReliableLink::accept(
                &Admission::default(),
                right,
                &b,
                a.peer_id().unwrap(),
                config,
                WAIT,
                &mut bt,
                &mut br,
            )
            .unwrap()
        });
        let c = UdpReliableLink::initiate(
            left,
            &a,
            b.peer_id().unwrap(),
            config,
            WAIT,
            &mut at,
            &mut ar,
        )
        .unwrap();
        (c, s.join().unwrap())
    });
    let msg = core::array::from_fn::<_, 500, _>(|i| (i % 251) as u8);
    assert_eq!(client.start(&msg).unwrap(), 1);
    let mut dropped_data = false;
    let mut dropped_ack = false;
    let mut delivered = 0;
    let mut discard = [0; MTU];
    let until = Instant::now() + WAIT;
    while Instant::now() < until && client.status() != SendStatus::Delivered(1) {
        if client.poll(WAIT).unwrap() {
            if !dropped_data {
                server.socket.set_read_timeout(Some(WAIT)).unwrap();
                server.socket.recv(&mut discard).unwrap();
                dropped_data = true;
            } else if let Event::Data(Progress::Complete { id, message }) =
                server.receive(WAIT).unwrap()
            {
                assert_eq!(id, 1);
                assert_eq!(message, &msg);
                delivered += 1;
            }
        }
        if server.poll(WAIT).unwrap() {
            if delivered == 1 && !dropped_ack {
                client.socket.set_read_timeout(Some(WAIT)).unwrap();
                client.socket.recv(&mut discard).unwrap();
                dropped_ack = true;
            } else {
                assert_eq!(client.receive(WAIT).unwrap(), Event::Ack);
            }
        }
        thread::sleep(Duration::from_millis(2));
    }
    assert!(dropped_data && dropped_ack);
    assert_eq!(delivered, 1);
    assert_eq!(client.status(), SendStatus::Delivered(1));
}

#[test]
fn shared_admission_rejects_udp_without_response() {
    let (a, b) = keys();
    let admission = Admission::new(crate::admission::Config {
        attempts_per_source: 1,
        ..crate::admission::Config::default()
    })
    .unwrap();
    let (left, right) = sockets();
    drop(
        admission
            .acquire(right.peer_addr().unwrap().ip(), WAIT)
            .unwrap(),
    );
    left.send(&[0; FIRST_LEN]).unwrap();
    assert!(matches!(
        UdpLink::accept(&admission, right, &b, a.peer_id().unwrap(), MTU, WAIT),
        Err(UdpError::Admission(AdmissionError::SourceRate))
    ));
}

#[test]
fn handshake_discards_malformed_and_unauthenticated_flights() {
    let (a, b) = keys();
    let (left, relay_front) = sockets();
    let (relay_back, right) = sockets();
    thread::scope(|scope| {
        let proxy = scope.spawn(|| {
            relay_front.set_read_timeout(Some(WAIT)).unwrap();
            relay_back.set_read_timeout(Some(WAIT)).unwrap();
            let mut buffer = [0; MTU + 1];
            for (input, output, size) in [
                (&relay_front, &relay_back, FIRST_LEN),
                (&relay_back, &relay_front, SECOND_LEN),
                (&relay_front, &relay_back, THIRD_LEN),
                (&relay_back, &relay_front, CONFIRM_LEN),
            ] {
                let n = input.recv(&mut buffer).unwrap();
                assert_eq!(n, size);
                output.send(&[0; 1]).unwrap();
                output.send(&[0; MTU + 50]).unwrap();
                let mut bad = buffer;
                if size == FIRST_LEN {
                    bad[..size].fill(0);
                } else {
                    bad[size - 1] ^= 1;
                }
                output.send(&bad[..size]).unwrap();
                output.send(&buffer[..size]).unwrap();
            }
            relay(&relay_front, &relay_back, 1);
            relay(&relay_back, &relay_front, 1);
        });
        let server = scope.spawn(|| {
            let mut link = UdpLink::accept(
                &Admission::default(),
                right,
                &b,
                a.peer_id().unwrap(),
                MTU,
                WAIT,
            )
            .unwrap();
            let mut data = [0; 32];
            assert_eq!(link.receive(&mut data, WAIT).unwrap(), 4);
            assert_eq!(&data[..4], b"data");
            link.send(b"reply", WAIT).unwrap();
        });
        let mut client = UdpLink::initiate(left, &a, b.peer_id().unwrap(), MTU, WAIT).unwrap();
        client.send(b"data", WAIT).unwrap();
        let mut output = [0; 32];
        assert_eq!(client.receive(&mut output, WAIT).unwrap(), 5);
        assert_eq!(&output[..5], b"reply");
        server.join().unwrap();
        proxy.join().unwrap();
    });
}

#[test]
fn initial_low_order_attempts_are_bounded() {
    let (a, b) = keys();
    let (left, right) = sockets();
    for _ in 0..MAX_INITIAL_ATTEMPTS {
        left.send(&[0; FIRST_LEN]).unwrap();
    }
    assert!(matches!(
        UdpLink::accept(
            &Admission::default(),
            right,
            &b,
            a.peer_id().unwrap(),
            MTU,
            WAIT
        ),
        Err(UdpError::HandshakeBudget)
    ));
}

#[test]
fn handshake_ignores_packets_from_another_socket() {
    let (a, b) = keys();
    let (left, right) = sockets();
    let foreign = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    foreign
        .send_to(&[9; FIRST_LEN], right.local_addr().unwrap())
        .unwrap();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            UdpLink::accept(
                &Admission::default(),
                right,
                &b,
                a.peer_id().unwrap(),
                MTU,
                WAIT,
            )
            .unwrap()
        });
        let mut client = UdpLink::initiate(left, &a, b.peer_id().unwrap(), MTU, WAIT).unwrap();
        let mut server = server.join().unwrap();
        client.send(b"valid", WAIT).unwrap();
        let mut output = [0; 8];
        assert_eq!(server.receive(&mut output, WAIT).unwrap(), 5);
        assert_eq!(&output[..5], b"valid");
    });
}

#[test]
fn unauthenticated_response_attempts_are_bounded() {
    let (a, b) = keys();
    let (left, right) = sockets();
    thread::scope(|scope| {
        let peer = scope.spawn(|| {
            right.set_read_timeout(Some(WAIT)).unwrap();
            let mut first = [0; FIRST_LEN];
            assert_eq!(right.recv(&mut first).unwrap(), FIRST_LEN);
            let (_, mut response) =
                Responder::accept(&b, a.peer_id().unwrap(), entropy, &first).unwrap();
            response[SECOND_LEN - 1] ^= 1;
            for _ in 0..MAX_REJECTED_FLIGHTS {
                right.send(&response).unwrap();
            }
        });
        assert!(matches!(
            UdpLink::initiate(left, &a, b.peer_id().unwrap(), MTU, WAIT),
            Err(UdpError::HandshakeBudget)
        ));
        peer.join().unwrap();
    });
}

fn open_pair(
    a: &IdentityKey,
    b: &IdentityKey,
    expected: Option<PeerId>,
    policy: impl FnOnce(PeerId) -> bool + Send,
) -> (Result<UdpLink, UdpError>, Result<UdpLink, UdpError>) {
    let (left, right) = sockets();
    let gate = CookieGate::from_entropy(entropy).unwrap();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            UdpLink::accept_open(&Admission::default(), &gate, right, b, policy, MTU, WAIT)
        });
        let client = UdpLink::initiate_open(left, a, expected, MTU, WAIT);
        (client, server.join().unwrap())
    })
}

#[test]
fn open_udp_link_connects_strangers_through_a_retry() {
    let (a, b) = keys();
    let (client, server) = open_pair(&a, &b, None, |_| true);
    let (mut client, mut server) = (client.unwrap(), server.unwrap());
    assert_eq!(client.peer(), b.peer_id().unwrap());
    assert_eq!(server.peer(), a.peer_id().unwrap());
    let mut out = [0; 32];
    client.send(b"ping", WAIT).unwrap();
    assert_eq!(server.receive(&mut out, WAIT).unwrap(), 4);
    server.send(b"pong", WAIT).unwrap();
    assert_eq!(client.receive(&mut out, WAIT).unwrap(), 4);
}

#[test]
fn open_udp_policy_refusal_sends_no_responder_proof() {
    let (a, b) = keys();
    let (client, server) = open_pair(&a, &b, None, |_| false);
    assert!(matches!(server, Err(UdpError::Rejected)));
    assert!(client.is_err());
}

#[test]
fn open_udp_responder_does_no_work_without_a_valid_cookie() {
    let (a, b) = keys();
    let (left, right) = sockets();
    let gate = CookieGate::from_entropy(entropy).unwrap();
    let (initiator, first) =
        open_datagram::Initiator::start(&a, None, open_datagram::Mode::Datagram, entropy).unwrap();
    let server = thread::spawn(move || {
        UdpLink::accept_open(
            &Admission::default(),
            &gate,
            right,
            &b,
            |_| true,
            MTU,
            Duration::from_millis(900),
        )
    });
    left.set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    left.send(&first).unwrap();
    let mut reply = [0; 256];
    let n = left.recv(&mut reply).unwrap();
    assert_eq!(n, im_session::open::cookie::RETRY_LEN);
    assert!(n <= first.len());
    // A forged cookie gets no answer at all.
    let forged = initiator.with_cookie(&[0; im_session::open::cookie::PREFIX_LEN]);
    left.send(&forged).unwrap();
    assert!(left.recv(&mut reply).is_err());
    assert!(matches!(server.join().unwrap(), Err(UdpError::Timeout)));
}

#[test]
fn open_udp_initiator_can_pin_the_responder() {
    let (a, b) = keys();
    let c = IdentityKey::from_seed(&[3; 32]).unwrap();
    let (client, _) = open_pair(&a, &b, Some(c.peer_id().unwrap()), |_| true);
    assert!(client.is_err());
    let (client, server) = open_pair(&a, &b, Some(b.peer_id().unwrap()), |_| true);
    assert!(client.is_ok() && server.is_ok());
}
