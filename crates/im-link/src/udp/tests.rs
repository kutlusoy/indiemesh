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

fn gate() -> CookieGate {
    CookieGate::from_entropy(entropy).unwrap()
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
            UdpLink::accept_open(
                &Admission::default(),
                &gate(),
                right,
                &b,
                |_| true,
                MTU,
                WAIT,
            )
            .unwrap()
        });
        let client =
            UdpLink::initiate_open(left, &a, Some(b.peer_id().unwrap()), MTU, WAIT).unwrap();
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

fn relay(input: &UdpSocket, output: &UdpSocket, count: usize) {
    input
        .set_read_timeout(Some(Duration::from_millis(300)))
        .unwrap();
    output.set_write_timeout(Some(WAIT)).unwrap();
    let mut packet = [0; MTU + 1];
    for _ in 0..count {
        let Ok(n) = input.recv(&mut packet) else {
            return;
        };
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
        let f1 = scope.spawn(|| relay(&relay1_front, &relay1_back, 12));
        let r1 = scope.spawn(|| relay(&relay1_back, &relay1_front, 12));
        let f2 = scope.spawn(|| relay(&relay2_front, &relay2_back, 12));
        let r2 = scope.spawn(|| relay(&relay2_back, &relay2_front, 12));
        let server = scope.spawn(|| {
            let mut link = UdpLink::accept_open(
                &Admission::default(),
                &gate(),
                right,
                &b,
                |_| true,
                MTU,
                WAIT,
            )
            .unwrap();
            let mut data = [0; 32];
            assert_eq!(link.receive(&mut data, WAIT).unwrap(), 4);
            assert_eq!(&data[..4], b"data");
            link.send(b"reply", WAIT).unwrap();
        });
        let mut link =
            UdpLink::initiate_open(left, &a, Some(b.peer_id().unwrap()), MTU, WAIT).unwrap();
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
        // Seven data fragments at a 200-octet MTU, plus three handshake messages.
        let f1 = scope.spawn(|| relay(&relay1_front, &relay1_back, 24));
        let r1 = scope.spawn(|| relay(&relay1_back, &relay1_front, 12));
        let f2 = scope.spawn(|| relay(&relay2_front, &relay2_back, 24));
        let r2 = scope.spawn(|| relay(&relay2_back, &relay2_front, 12));
        let server = scope.spawn(|| {
            let mut storage = [0; 1200];
            let mut link = UdpMessageLink::accept_open(
                &Admission::default(),
                &gate(),
                right,
                &b,
                |_| true,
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
        let mut link = UdpMessageLink::initiate_open(
            left,
            &a,
            Some(b.peer_id().unwrap()),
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
            UdpReliableLink::accept_open(
                &Admission::default(),
                &gate(),
                right,
                &b,
                |_| true,
                config,
                WAIT,
                &mut bt,
                &mut br,
            )
            .unwrap()
        });
        let c = UdpReliableLink::initiate_open(
            left,
            &a,
            Some(b.peer_id().unwrap()),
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

#[test]
fn a_shared_secret_is_used_renewed_and_required_over_datagrams() {
    let (a, b) = keys();
    let psk = [4u8; 32];
    let (left, right) = sockets();
    let (client, server) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            UdpLink::accept_open_psk(
                &Admission::default(),
                &gate(),
                right,
                &b,
                &[[1; 32], psk],
                |_, used| used.is_some(),
                MTU,
                WAIT,
            )
            .unwrap()
        });
        let client =
            UdpLink::initiate_open_psk(left, &a, Some(b.peer_id().unwrap()), psk, MTU, WAIT)
                .unwrap();
        (client, server.join().unwrap())
    });
    assert!(client.next_psk().is_some());
    assert_eq!(client.next_psk(), server.next_psk());
    assert_ne!(client.next_psk(), Some(psk));
    assert_eq!(server.used_psk(), Some(psk));
    let (mut client, mut server) = (client, server);
    client.send(b"hi", WAIT).unwrap();
    let mut out = [0; 2];
    assert_eq!(server.receive(&mut out, WAIT).unwrap(), 2);
    assert_eq!(&out, b"hi");

    // A plain initiator reaches the policy as not using a secret and is refused.
    let (left, right) = sockets();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            UdpLink::accept_open_psk(
                &Admission::default(),
                &gate(),
                right,
                &b,
                &[psk],
                |_, used| used.is_some(),
                MTU,
                WAIT,
            )
        });
        let plain = UdpLink::initiate_open(left, &a, Some(b.peer_id().unwrap()), MTU, WAIT);
        assert!(plain.is_err());
        assert!(server.join().unwrap().is_err());
    });
}

#[test]
fn a_shared_secret_works_on_a_reliable_udp_link_too() {
    let (a, b) = keys();
    let psk = [6u8; 32];
    let (left, right) = sockets();
    let (client, server) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            stream::UdpStreamLink::accept_open_psk(
                &Admission::default(),
                &gate(),
                right,
                &b,
                &[psk],
                |_, used| used.is_some(),
                1200,
                WAIT,
            )
            .unwrap()
        });
        let client = stream::UdpStreamLink::initiate_open_psk(
            left,
            &a,
            Some(b.peer_id().unwrap()),
            psk,
            1200,
            WAIT,
        )
        .unwrap();
        (client, server.join().unwrap())
    });
    assert!(client.next_psk().is_some());
    assert_eq!(client.next_psk(), server.next_psk());
}

#[test]
fn a_shared_secret_works_on_fragment_and_in_session_reliable_links() {
    let (a, b) = keys();
    let psk = [8u8; 32];
    // Fragments.
    let (left, right) = sockets();
    let mut bs = [0; 1200];
    let mut asr = [0; 1200];
    let (client, server) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            UdpMessageLink::accept_open_psk(
                &Admission::default(),
                &gate(),
                right,
                &b,
                &[psk],
                |_, used| used.is_some(),
                MTU,
                WAIT,
                &mut bs,
                2000,
            )
            .unwrap()
        });
        let client = UdpMessageLink::initiate_open_psk(
            left,
            &a,
            Some(b.peer_id().unwrap()),
            psk,
            MTU,
            WAIT,
            &mut asr,
            2000,
        )
        .unwrap();
        (client, server.join().unwrap())
    });
    assert!(client.next_psk().is_some());
    assert_eq!(client.next_psk(), server.next_psk());
    // In-session reliable.
    let config = ReliableConfig {
        mtu: MTU,
        window: 4,
        min_interval_ms: 1,
        retry_ms: 60,
        send_timeout_ms: 1500,
        receive_timeout_ms: 1500,
        max_attempts: 8,
    };
    let (left, right) = sockets();
    let (mut at, mut ar, mut bt, mut br) = ([0; 1024], [0; 1024], [0; 1024], [0; 1024]);
    let (client, server) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            UdpReliableLink::accept_open_psk(
                &Admission::default(),
                &gate(),
                right,
                &b,
                &[psk],
                |_, used| used.is_some(),
                config,
                WAIT,
                &mut bt,
                &mut br,
            )
            .unwrap()
        });
        let client = UdpReliableLink::initiate_open_psk(
            left,
            &a,
            Some(b.peer_id().unwrap()),
            psk,
            config,
            WAIT,
            &mut at,
            &mut ar,
        )
        .unwrap();
        (client, server.join().unwrap())
    });
    assert!(client.next_psk().is_some());
    assert_eq!(client.next_psk(), server.next_psk());
}
