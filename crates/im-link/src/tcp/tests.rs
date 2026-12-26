use super::*;
use std::{
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener},
    thread,
};

const WAIT: Duration = Duration::from_secs(2);

fn keys() -> (IdentityKey, IdentityKey) {
    (
        IdentityKey::from_seed(&[1; 32]).unwrap(),
        IdentityKey::from_seed(&[2; 32]).unwrap(),
    )
}

fn sockets() -> (TcpStream, TcpStream, SocketAddrV4) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let addr = match listener.local_addr().unwrap() {
        SocketAddr::V4(addr) => addr,
        _ => panic!("expected IPv4"),
    };
    let a = TcpStream::connect_timeout(&SocketAddr::V4(addr), WAIT).unwrap();
    let (b, _) = listener.accept().unwrap();
    (a, b, addr)
}

fn links() -> (TcpLink, TcpLink) {
    let (a, b) = keys();
    let (left, right, _) = sockets();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            TcpLink::accept_open(&Admission::default(), right, &b, |_| true, WAIT).unwrap()
        });
        let client = TcpLink::initiate_open(left, &a, Some(b.peer_id().unwrap()), WAIT).unwrap();
        (client, server.join().unwrap())
    })
}

#[test]
fn pin_mismatch_and_handshake_timeout() {
    let (a, b) = keys();
    let other = IdentityKey::from_seed(&[3; 32]).unwrap();
    let (left, right, _) = sockets();
    thread::scope(|scope| {
        let server =
            scope.spawn(|| TcpLink::accept_open(&Admission::default(), right, &b, |_| true, WAIT));
        assert!(TcpLink::initiate_open(left, &a, Some(other.peer_id().unwrap()), WAIT).is_err());
        let _ = server.join().unwrap();
    });
    let (left, _right, _) = sockets();
    assert!(matches!(
        TcpLink::initiate_open(
            left,
            &a,
            Some(b.peer_id().unwrap()),
            Duration::from_millis(100)
        ),
        Err(LinkError::Timeout)
    ));
}

#[test]
fn malformed_record_and_eof_close_link() {
    let (mut a, mut b) = links();
    a.stream.write_all(&[0, 1]).unwrap();
    let mut output = [0; 32];
    assert!(matches!(
        b.receive(&mut output, WAIT),
        Err(LinkError::InvalidLength)
    ));
    assert!(!b.is_open());
    assert!(matches!(b.send(b"x", WAIT), Err(LinkError::Closed)));

    let (mut a, mut b) = links();
    b.close();
    assert!(a.receive(&mut output, WAIT).is_err());
    assert!(!a.is_open());
}

#[test]
fn shared_admission_rejects_tcp_before_handshake() {
    let (_, b) = keys();
    let admission = Admission::new(crate::admission::Config {
        concurrent: 1,
        ..crate::admission::Config::default()
    })
    .unwrap();
    let (left, right, _) = sockets();
    let permit = admission
        .acquire(right.peer_addr().unwrap().ip(), WAIT)
        .unwrap();
    assert!(matches!(
        TcpLink::accept_open(&admission, right, &b, |_| true, WAIT),
        Err(LinkError::Admission(AdmissionError::Concurrent))
    ));
    drop(left);
    drop(permit);
    let (_left, right, _) = sockets();
    assert!(matches!(
        TcpLink::accept_open(&admission, right, &b, |_| true, Duration::from_millis(30)),
        Err(LinkError::Timeout)
    ));
    assert!(admission.acquire(Ipv4Addr::LOCALHOST.into(), WAIT).is_ok());
}

#[test]
fn partial_header_and_partial_ciphertext_timeout_close_connection() {
    for partial in [&[0][..], &[0, 17, 0][..], &[0, 17][..]] {
        let (mut client, mut server) = links();
        client.stream.write_all(partial).unwrap();
        let mut output = [0; 32];
        assert!(matches!(
            server.receive(&mut output, Duration::from_millis(30)),
            Err(LinkError::Timeout)
        ));
        assert!(!server.is_open());
    }
}

fn open_links(
    a: &IdentityKey,
    b: &IdentityKey,
    expected: Option<PeerId>,
    policy: impl FnOnce(PeerId) -> bool + Send,
) -> (Result<TcpLink, LinkError>, Result<TcpLink, LinkError>) {
    let (left, right, _) = sockets();
    thread::scope(|scope| {
        let server =
            scope.spawn(|| TcpLink::accept_open(&Admission::default(), right, b, policy, WAIT));
        let client = TcpLink::initiate_open(left, a, expected, WAIT);
        (client, server.join().unwrap())
    })
}

#[test]
fn open_link_connects_strangers_and_exchanges_records() {
    let (a, b) = keys();
    let (client, server) = open_links(&a, &b, None, |_| true);
    let (mut client, mut server) = (client.unwrap(), server.unwrap());
    assert_eq!(client.peer(), b.peer_id().unwrap());
    assert_eq!(server.peer(), a.peer_id().unwrap());
    let mut out = [0; 16];
    client.send(b"hi", WAIT).unwrap();
    assert_eq!(server.receive(&mut out, WAIT).unwrap(), 2);
    server.send(b"yo", WAIT).unwrap();
    assert_eq!(client.receive(&mut out, WAIT).unwrap(), 2);
    assert_eq!(&out[..2], b"yo");
}

#[test]
fn open_policy_sees_the_authenticated_initiator() {
    let (a, b) = keys();
    let seen = std::sync::Mutex::new(None);
    let (client, server) = open_links(&a, &b, None, |peer| {
        *seen.lock().unwrap() = Some(peer);
        true
    });
    assert!(client.is_ok() && server.is_ok());
    assert_eq!(*seen.lock().unwrap(), Some(a.peer_id().unwrap()));
}

#[test]
fn open_policy_refusal_ends_without_a_responder_proof() {
    let (a, b) = keys();
    let (client, server) = open_links(&a, &b, None, |_| false);
    assert!(matches!(server, Err(LinkError::Rejected)));
    assert!(client.is_err());
}

#[test]
fn open_initiator_can_pin_the_responder() {
    let (a, b) = keys();
    let c = IdentityKey::from_seed(&[3; 32]).unwrap();
    let (client, _) = open_links(&a, &b, Some(c.peer_id().unwrap()), |_| true);
    assert!(client.is_err());
    let (client, server) = open_links(&a, &b, Some(b.peer_id().unwrap()), |_| true);
    assert!(client.is_ok() && server.is_ok());
}

#[test]
fn open_accept_times_out_on_a_silent_peer() {
    let (_, b) = keys();
    let (_silent, right, _) = sockets();
    let result = TcpLink::accept_open(
        &Admission::default(),
        right,
        &b,
        |_| true,
        Duration::from_millis(200),
    );
    assert!(matches!(result, Err(LinkError::Timeout)));
}

#[test]
fn wait_readable_reports_data_without_consuming_it() {
    let (mut client, mut server) = links();
    assert!(!server.wait_readable(Duration::from_millis(30)).unwrap());
    client.send(b"hi", WAIT).unwrap();
    assert!(server.wait_readable(WAIT).unwrap());
    // Waiting twice does not consume the record.
    assert!(server.wait_readable(Duration::from_millis(1)).unwrap());
    let mut out = [0; 8];
    assert_eq!(server.receive(&mut out, WAIT).unwrap(), 2);
    assert!(!server.wait_readable(Duration::from_millis(30)).unwrap());
}

#[test]
fn wait_readable_reports_the_end_of_the_stream_as_readable() {
    let (mut client, mut server) = links();
    client.close();
    assert!(server.wait_readable(WAIT).unwrap());
    let mut out = [0; 8];
    assert!(server.receive(&mut out, WAIT).is_err());
    assert!(!server.is_open());
    assert!(matches!(server.wait_readable(WAIT), Err(LinkError::Closed)));
}

#[test]
fn a_shared_secret_is_used_renewed_and_required() {
    let (a, b) = keys();
    let psk = [4u8; 32];
    let (left, right, _) = sockets();
    let (client, server) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            TcpLink::accept_open_psk(
                &Admission::default(),
                right,
                &b,
                &[[1; 32], psk],
                |_, used| used.is_some(),
                WAIT,
            )
            .unwrap()
        });
        let client =
            TcpLink::initiate_open_psk(left, &a, Some(b.peer_id().unwrap()), psk, WAIT).unwrap();
        (client, server.join().unwrap())
    });
    assert!(client.next_psk().is_some());
    assert_eq!(client.next_psk(), server.next_psk());
    assert_ne!(client.next_psk(), Some(psk));

    // A plain initiator is told to the policy as not using a secret.
    let (left, right, _) = sockets();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            TcpLink::accept_open_psk(
                &Admission::default(),
                right,
                &b,
                &[psk],
                |_, used| used.is_some(),
                WAIT,
            )
        });
        let plain = TcpLink::initiate_open(left, &a, Some(b.peer_id().unwrap()), WAIT);
        assert!(plain.is_err());
        assert!(server.join().unwrap().is_err());
    });

    // An unknown secret is refused.
    let (left, right, _) = sockets();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            TcpLink::accept_open_psk(
                &Admission::default(),
                right,
                &b,
                &[[7; 32]],
                |_, _| true,
                WAIT,
            )
        });
        assert!(TcpLink::initiate_open_psk(left, &a, None, psk, WAIT).is_err());
        assert!(server.join().unwrap().is_err());
    });
}
