use super::*;
use std::{
    net::{Ipv4Addr, SocketAddrV4, TcpListener},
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
            TcpLink::accept(&Admission::default(), right, &b, a.peer_id().unwrap(), WAIT).unwrap()
        });
        let client = TcpLink::initiate(left, &a, b.peer_id().unwrap(), WAIT).unwrap();
        (client, server.join().unwrap())
    })
}

#[test]
fn discovered_peer_and_bidirectional_tcp_records() {
    let (a, b) = keys();
    let expected = b.peer_id().unwrap();
    let (left, right, address) = sockets();
    let endpoint = Endpoint {
        interface_index: 1,
        local_address: Ipv4Addr::LOCALHOST,
        remote: address,
    };
    let trusted = [expected];
    let mut discovery = Discovery::<Endpoint, 2>::new(a.peer_id().unwrap(), &trusted, 2, 1000);
    discovery
        .observe(expected.as_bytes(), endpoint, 0, 1000)
        .unwrap();
    let (mut client, mut server) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            TcpLink::accept(&Admission::default(), right, &b, a.peer_id().unwrap(), WAIT).unwrap()
        });
        let client =
            TcpLink::initiate_discovered(left, &a, &discovery, expected, endpoint, 1, WAIT)
                .unwrap();
        (client, server.join().unwrap())
    });
    let mut output = [0; MAX_PLAINTEXT];
    client.send(b"hello", WAIT).unwrap();
    assert_eq!(server.receive(&mut output, WAIT).unwrap(), 5);
    assert_eq!(&output[..5], b"hello");
    let maximum = [0x42; MAX_PLAINTEXT];
    server.send(&maximum, WAIT).unwrap();
    assert_eq!(client.receive(&mut output, WAIT).unwrap(), MAX_PLAINTEXT);
    assert_eq!(output, maximum);
    client.send(b"", WAIT).unwrap();
    assert_eq!(server.receive(&mut output, WAIT).unwrap(), 0);
}

#[test]
fn stale_and_mismatched_hint_rejected_before_handshake() {
    let (a, b) = keys();
    let expected = b.peer_id().unwrap();
    let trusted = [expected];
    let mut discovery = Discovery::<Endpoint, 2>::new(a.peer_id().unwrap(), &trusted, 2, 100);
    let (left, _right, address) = sockets();
    let endpoint = Endpoint {
        interface_index: 1,
        local_address: Ipv4Addr::LOCALHOST,
        remote: address,
    };
    discovery
        .observe(expected.as_bytes(), endpoint, 0, 10)
        .unwrap();
    assert!(matches!(
        TcpLink::initiate_discovered(left, &a, &discovery, expected, endpoint, 10, WAIT),
        Err(LinkError::CandidateMismatch)
    ));
    let (left, _right, address) = sockets();
    let other = Endpoint {
        remote: SocketAddrV4::new(Ipv4Addr::LOCALHOST, if address.port() == 1 { 2 } else { 1 }),
        ..endpoint
    };
    discovery
        .observe(expected.as_bytes(), other, 11, 100)
        .unwrap();
    assert!(matches!(
        TcpLink::initiate_discovered(left, &a, &discovery, expected, other, 12, WAIT),
        Err(LinkError::CandidateMismatch)
    ));
}

#[test]
fn pin_mismatch_and_handshake_timeout() {
    let (a, b) = keys();
    let other = IdentityKey::from_seed(&[3; 32]).unwrap();
    let (left, right, _) = sockets();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            TcpLink::accept(&Admission::default(), right, &b, a.peer_id().unwrap(), WAIT)
        });
        assert!(TcpLink::initiate(left, &a, other.peer_id().unwrap(), WAIT).is_err());
        assert!(server.join().unwrap().is_err());
    });
    let (left, _right, _) = sockets();
    assert!(matches!(
        TcpLink::initiate(left, &a, b.peer_id().unwrap(), Duration::from_millis(100)),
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
fn same_peer_independent_paths_and_failover_for_next_record() {
    let (left1, mut right1) = links();
    let (left2, mut right2) = links();
    let mut pool = PeerLinks::<2>::new(left1.peer());
    let first = pool.attach(left1).unwrap();
    let second = pool.attach(left2).unwrap();
    assert_ne!(first, second);
    assert_eq!(pool.count(), 2);

    let mut output = [0; 32];
    pool.send_on(second, b"second", WAIT).unwrap();
    assert_eq!(right2.receive(&mut output, WAIT).unwrap(), 6);
    assert_eq!(&output[..6], b"second");
    assert_eq!(pool.send(b"first", WAIT).unwrap(), first);
    assert_eq!(right1.receive(&mut output, WAIT).unwrap(), 5);

    right1.close();
    assert!(pool.receive_on(first, &mut output, WAIT).is_err());
    assert_eq!(pool.count(), 1);
    assert_eq!(pool.send(b"next", WAIT).unwrap(), second);
    assert_eq!(right2.receive(&mut output, WAIT).unwrap(), 4);
    assert_eq!(&output[..4], b"next");
    assert!(matches!(pool.retire(first), Err(LinkError::NoLink)));
}

#[test]
fn failed_send_not_retried_on_other_path() {
    let (left1, _right1) = links();
    let (left2, mut right2) = links();
    let mut pool = PeerLinks::<2>::new(left1.peer());
    pool.attach(left1).unwrap();
    let second = pool.attach(left2).unwrap();
    assert!(pool.send(&[0; MAX_PLAINTEXT + 1], WAIT).is_err());
    assert_eq!(pool.count(), 1);
    assert_eq!(pool.send(b"new", WAIT).unwrap(), second);
    let mut buffer = [0; MAX_PLAINTEXT];
    assert_eq!(right2.receive(&mut buffer, WAIT).unwrap(), 3);
    assert_eq!(&buffer[..3], b"new");
}

#[test]
fn path_pool_rejects_mismatched_peer_and_overflow() {
    let (left, right) = links();
    let mut pool = PeerLinks::<1>::new(left.peer());
    assert!(matches!(pool.attach(right), Err(LinkError::PeerMismatch)));
    let id = pool.attach(left).unwrap();
    let (another, _right) = links();
    assert!(matches!(pool.attach(another), Err(LinkError::Capacity)));
    pool.retire(id).unwrap();
    let (another, _right) = links();
    assert_ne!(pool.attach(another).unwrap(), id);
}

fn copy_exact(reader: impl Read, mut writer: impl Write, bytes: usize) -> io::Result<()> {
    let count = io::copy(&mut reader.take(bytes as u64), &mut writer)?;
    if count != bytes as u64 {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
    }
    Ok(())
}

fn forward(listener: TcpListener, target: SocketAddr) -> io::Result<()> {
    let (inbound, _) = listener.accept()?;
    let outbound = TcpStream::connect_timeout(&target, WAIT)?;
    for stream in [&inbound, &outbound] {
        stream.set_read_timeout(Some(WAIT))?;
        stream.set_write_timeout(Some(WAIT))?;
    }
    let reader = inbound.try_clone()?;
    let writer = outbound.try_clone()?;
    thread::scope(|scope| {
        // Forward the complete test exchange without waiting for platform-specific EOF.
        let forward = scope
            .spawn(move || copy_exact(reader, writer, FIRST_LEN + THIRD_LEN + 2 + TAG_LEN + 10));
        let result = copy_exact(
            outbound,
            inbound,
            SECOND_LEN + CONFIRM_LEN + 2 + TAG_LEN + 9,
        );
        forward.join().unwrap()?;
        result
    })
}

#[test]
fn encrypted_end_to_end_through_two_controlled_relays() {
    let (a, b) = keys();
    let destination = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let relay_one = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let relay_two = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let destination_address = destination.local_addr().unwrap();
    let first_address = relay_one.local_addr().unwrap();
    let second_address = relay_two.local_addr().unwrap();
    thread::scope(|scope| {
        let first = scope.spawn(|| forward(relay_one, second_address).unwrap());
        let second = scope.spawn(|| forward(relay_two, destination_address).unwrap());
        let server = scope.spawn(|| {
            let (stream, _) = destination.accept().unwrap();
            let mut link = TcpLink::accept(
                &Admission::default(),
                stream,
                &b,
                a.peer_id().unwrap(),
                WAIT,
            )
            .unwrap();
            let mut output = [0; 32];
            assert_eq!(link.receive(&mut output, WAIT).unwrap(), 10);
            assert_eq!(&output[..10], b"relay test");
            link.send(b"confirmed", WAIT).unwrap();
        });
        let stream = TcpStream::connect_timeout(&first_address, WAIT).unwrap();
        let mut link = TcpLink::initiate(stream, &a, b.peer_id().unwrap(), WAIT).unwrap();
        link.send(b"relay test", WAIT).unwrap();
        let mut output = [0; 32];
        assert_eq!(link.receive(&mut output, WAIT).unwrap(), 9);
        assert_eq!(&output[..9], b"confirmed");
        link.close();
        server.join().unwrap();
        first.join().unwrap();
        second.join().unwrap();
    });
}

#[test]
fn shared_admission_rejects_tcp_before_handshake() {
    let (a, b) = keys();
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
        TcpLink::accept(&admission, right, &b, a.peer_id().unwrap(), WAIT),
        Err(LinkError::Admission(AdmissionError::Concurrent))
    ));
    drop(left);
    drop(permit);
    let (_left, right, _) = sockets();
    assert!(matches!(
        TcpLink::accept(
            &admission,
            right,
            &b,
            a.peer_id().unwrap(),
            Duration::from_millis(30)
        ),
        Err(LinkError::Timeout)
    ));
    assert!(admission.acquire(Ipv4Addr::LOCALHOST.into(), WAIT).is_ok());
}

#[test]
fn managed_tcp_replaces_with_new_authenticated_association() {
    use crate::lifecycle::{Managed, Policy, Status};
    let (client, mut old_server) = links();
    let mut managed = Managed::new(
        client,
        Policy {
            renew_records: 1,
            expire_records: 3,
            ..Policy::default()
        },
    )
    .unwrap();
    let mut out = [0; 32];
    managed.send(b"before", WAIT).unwrap();
    assert_eq!(old_server.receive(&mut out, WAIT).unwrap(), 6);
    assert_eq!(
        managed
            .maintain(false, |_| panic!("pending drain"))
            .unwrap(),
        Status::DrainRequired
    );
    let mut replacement_server = None;
    assert_eq!(
        managed
            .maintain(true, |_| {
                let (client, server) = links();
                replacement_server = Some(server);
                Ok(client)
            })
            .unwrap(),
        Status::Replaced
    );
    assert!(old_server.receive(&mut out, WAIT).is_err());
    managed.send(b"after", WAIT).unwrap();
    assert_eq!(
        replacement_server
            .as_mut()
            .unwrap()
            .receive(&mut out, WAIT)
            .unwrap(),
        5
    );
    assert_eq!(&out[..5], b"after");
}

#[test]
fn idle_receive_timeout_preserves_connection_and_pool_slot() {
    let (client, mut server) = links();
    assert!(client.stream.nodelay().unwrap());
    assert!(server.stream.nodelay().unwrap());
    let mut pool = PeerLinks::<1>::new(client.peer());
    let id = pool.attach(client).unwrap();
    let mut output = [0; 32];
    assert!(matches!(
        pool.receive_on(id, &mut output, Duration::from_millis(30)),
        Err(LinkError::Timeout)
    ));
    assert_eq!(pool.count(), 1);
    server.send(b"after", WAIT).unwrap();
    assert_eq!(pool.receive_on(id, &mut output, WAIT).unwrap(), 5);
    assert_eq!(&output[..5], b"after");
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

#[test]
fn managed_idle_timeout_preserves_connection() {
    use crate::lifecycle::{IoError, Managed, Policy};
    let (client, mut server) = links();
    let mut managed = Managed::new(client, Policy::default()).unwrap();
    let mut out = [0; 32];
    assert!(matches!(
        managed.receive(&mut out, Duration::from_millis(30)),
        Err(IoError::Transport(LinkError::Timeout))
    ));
    assert!(managed.is_open());
    assert_eq!(managed.stats().unwrap().received, 0);
    server.send(b"after", WAIT).unwrap();
    assert_eq!(managed.receive(&mut out, WAIT).unwrap(), 5);
    assert_eq!(&out[..5], b"after");
}

#[test]
fn provisioned_routes_connect_independently_and_suspend() {
    use crate::lifecycle::{
        routes::{ProvisionError, RouteError, RoutePool},
        Policy, Status,
    };

    let (a, b) = keys();
    let binding = (a.peer_id().unwrap(), b.peer_id().unwrap());
    let mut pool = RoutePool::<TcpLink, u16, 2>::new(Policy::default()).unwrap();
    let first = pool.provision(binding, 1).unwrap();
    let second = pool.provision(binding, 2).unwrap();
    assert_eq!(pool.provision(binding, 1), Err(ProvisionError::Duplicate));
    assert_eq!(pool.provision(binding, 3), Err(ProvisionError::Capacity));
    assert!(pool
        .maintain_next(|_| false, |_, _, _| panic!("suspended"))
        .is_none());
    assert!(matches!(
        pool.send_on(first, b"blocked", WAIT),
        Err(RouteError::Suspended)
    ));
    pool.resume();
    let mut servers = [None, None];
    for (id, locator) in [(first, 1), (second, 2)] {
        let result = pool
            .maintain_next(
                |_| false,
                |expected, route, _| {
                    assert_eq!(expected, binding);
                    assert_eq!(route, locator);
                    let (client, server) = links();
                    servers[usize::from(route - 1)] = Some(server);
                    Ok(client)
                },
            )
            .unwrap();
        assert_eq!(result.id, id);
        assert_eq!(result.result.unwrap(), Status::Connected);
    }
    assert_eq!(pool.snapshots().filter(|s| s.connected).count(), 2);

    let mut out = [0; 32];
    pool.send_on(first, b"left", WAIT).unwrap();
    pool.send_on(second, b"right", WAIT).unwrap();
    assert_eq!(
        servers[0]
            .as_mut()
            .unwrap()
            .receive(&mut out, WAIT)
            .unwrap(),
        4
    );
    assert_eq!(&out[..4], b"left");
    assert_eq!(
        servers[1]
            .as_mut()
            .unwrap()
            .receive(&mut out, WAIT)
            .unwrap(),
        5
    );
    assert_eq!(&out[..5], b"right");

    pool.suspend();
    assert_eq!(pool.snapshots().filter(|s| s.connected).count(), 0);
    assert_eq!(pool.snapshots().count(), 2);
    out.fill(0xff);
    assert!(matches!(
        pool.receive_on(first, &mut out, WAIT),
        Err(RouteError::Suspended)
    ));
    assert_eq!(out, [0; 32]);
    assert!(servers[0]
        .as_mut()
        .unwrap()
        .receive(&mut out, WAIT)
        .is_err());
    assert!(servers[1]
        .as_mut()
        .unwrap()
        .receive(&mut out, WAIT)
        .is_err());
    assert!(pool.remove(first));
    assert!(!pool.remove(first));
    assert_ne!(pool.provision(binding, 1).unwrap(), first);
}

#[test]
fn wrong_binding_backoff_does_not_block_other_route() {
    use crate::lifecycle::{routes::RoutePool, Policy, ReconnectError, Status};

    let (a, b) = keys();
    let binding = (a.peer_id().unwrap(), b.peer_id().unwrap());
    let mut pool = RoutePool::<TcpLink, u8, 2>::new(Policy {
        retry_initial: Duration::from_secs(30),
        ..Policy::default()
    })
    .unwrap();
    let first = pool.provision(binding, 1).unwrap();
    let second = pool.provision(binding, 2).unwrap();
    pool.resume();
    let invalid = pool
        .maintain_next(|_| false, |_, _, _| Ok(links().1))
        .unwrap();
    assert_eq!(invalid.id, first);
    assert!(matches!(invalid.result, Err(ReconnectError::Binding)));
    let mut server = None;
    let valid = pool
        .maintain_next(
            |_| false,
            |_, _, _| {
                let (client, peer) = links();
                server = Some(peer);
                Ok(client)
            },
        )
        .unwrap();
    assert_eq!(valid.id, second);
    assert_eq!(valid.result.unwrap(), Status::Connected);
    let waiting = pool
        .maintain_next(|_| false, |_, _, _| panic!("backoff"))
        .unwrap();
    assert_eq!(waiting.id, first);
    assert!(matches!(waiting.result, Ok(Status::Backoff(_))));
    pool.send_on(second, b"still open", WAIT).unwrap();
    let mut out = [0; 32];
    assert_eq!(server.unwrap().receive(&mut out, WAIT).unwrap(), 10);
    assert_eq!(&out[..10], b"still open");
}

#[test]
fn disconnected_route_reauthenticates_without_payload_replay() {
    use crate::lifecycle::{routes::RoutePool, Policy, Status};

    let (a, b) = keys();
    let binding = (a.peer_id().unwrap(), b.peer_id().unwrap());
    let mut pool = RoutePool::<TcpLink, u8, 1>::new(Policy::default()).unwrap();
    let id = pool.provision(binding, 1).unwrap();
    pool.resume();
    let mut server = None;
    assert_eq!(
        pool.maintain_next(
            |_| false,
            |_, _, _| {
                let (client, peer) = links();
                server = Some(peer);
                Ok(client)
            },
        )
        .unwrap()
        .result
        .unwrap(),
        Status::Connected
    );
    drop(server.take());
    let mut out = [0xff; 32];
    assert!(pool.receive_on(id, &mut out, WAIT).is_err());
    assert_eq!(out, [0; 32]);
    assert!(!pool.snapshots().next().unwrap().connected);
    assert_eq!(
        pool.maintain_next(
            |_| false,
            |_, _, _| {
                let (client, peer) = links();
                server = Some(peer);
                Ok(client)
            },
        )
        .unwrap()
        .result
        .unwrap(),
        Status::Connected
    );
    let mut peer = server.unwrap();
    assert!(matches!(
        peer.receive(&mut out, Duration::from_millis(30)),
        Err(LinkError::Timeout)
    ));
    pool.send_on(id, b"new", WAIT).unwrap();
    assert_eq!(peer.receive(&mut out, WAIT).unwrap(), 3);
    assert_eq!(&out[..3], b"new");
}

#[test]
fn discovery_routes_authenticate_then_retire_expired_hint() {
    use crate::lifecycle::{routes::RouteError, Policy, Status};
    use crate::tcp::discovered::{DiscoveredRoutes, Error};
    use im_discovery::DiscoveryError;

    let (a, b) = keys();
    let local = a.peer_id().unwrap();
    let expected = b.peer_id().unwrap();
    let trusted = [expected];
    let (left, right, address) = sockets();
    let endpoint = Endpoint {
        interface_index: 1,
        local_address: Ipv4Addr::LOCALHOST,
        remote: address,
    };
    let policy = Policy::default();
    let mut routes = DiscoveredRoutes::<2>::new(local, &trusted, 2, 20_000, policy).unwrap();
    assert_eq!(
        routes.observe(local.as_bytes(), endpoint, 0, 20_000),
        Err(DiscoveryError::SelfIdentity)
    );
    routes
        .observe(expected.as_bytes(), endpoint, 0, 20_000)
        .unwrap();
    routes.resume();
    assert!(routes
        .maintain(&a, 0, |_| false, |_| false, |_, _| panic!("denied"))
        .unwrap()
        .is_none());
    let mut server = thread::scope(|scope| {
        let server =
            scope.spawn(|| TcpLink::accept(&Admission::default(), right, &b, local, WAIT).unwrap());
        let result = routes
            .maintain(
                &a,
                1,
                |_| true,
                |_| false,
                |locator, _| {
                    assert_eq!(locator, endpoint);
                    Ok(left)
                },
            )
            .unwrap()
            .unwrap();
        assert_eq!(result.result.unwrap(), Status::Connected);
        server.join().unwrap()
    });
    let route = routes.snapshots().next().unwrap();
    assert!(route.connected);
    routes
        .send_on(route.id, b"authenticated", WAIT, 2, |_| true)
        .unwrap();
    let mut out = [0; 32];
    assert_eq!(server.receive(&mut out, WAIT).unwrap(), 13);
    assert_eq!(&out[..13], b"authenticated");
    assert!(matches!(
        routes.send_on(route.id, b"expired", WAIT, 20_000, |_| true),
        Err(Error::Route(RouteError::UnknownRoute))
    ));
    assert!(routes.snapshots().next().is_none());
    assert!(server.receive(&mut out, WAIT).is_err());
    out.fill(0xff);
    assert!(matches!(
        routes.receive_on(route.id, &mut out, WAIT, 19_999, |_| true),
        Err(Error::Discovery(DiscoveryError::ClockRegression))
    ));
    assert_eq!(out, [0; 32]);
}

#[test]
fn revoked_trust_retires_discovered_routes() {
    use crate::lifecycle::{routes::RouteError, Policy, Status};
    use crate::tcp::discovered::{DiscoveredRoutes, Error};
    use im_core::trust::{Caps, TrustStore};
    use im_discovery::DiscoveryError;

    let (a, b) = keys();
    let local = a.peer_id().unwrap();
    let expected = b.peer_id().unwrap();
    let (left, right, address) = sockets();
    let endpoint = Endpoint {
        interface_index: 1,
        local_address: Ipv4Addr::LOCALHOST,
        remote: address,
    };
    let mut store = TrustStore::<4>::new(local);
    let mut routes = DiscoveredRoutes::<2>::new(local, &[], 2, 20_000, Policy::default()).unwrap();
    assert_eq!(
        routes.observe_trusted(&store, expected.as_bytes(), endpoint, 0, 20_000),
        Err(DiscoveryError::UntrustedIdentity)
    );
    assert_eq!(
        routes.observe(expected.as_bytes(), endpoint, 0, 20_000),
        Err(DiscoveryError::UntrustedIdentity)
    );
    store.trust_verified(expected, Caps::MESSAGE).unwrap();
    routes
        .observe_trusted(&store, expected.as_bytes(), endpoint, 0, 20_000)
        .unwrap();
    routes.resume();
    let _server = thread::scope(|scope| {
        let server =
            scope.spawn(|| TcpLink::accept(&Admission::default(), right, &b, local, WAIT).unwrap());
        let result = routes
            .maintain(&a, 1, |_| true, |_| false, |_, _| Ok(left))
            .unwrap()
            .unwrap();
        assert_eq!(result.result.unwrap(), Status::Connected);
        server.join().unwrap()
    });
    let route = routes.snapshots().next().unwrap();
    assert!(route.connected);
    assert_eq!(routes.refresh_trust(&store), 0);
    routes
        .send_on(route.id, b"trusted", WAIT, 2, |_| true)
        .unwrap();

    store.block(expected).unwrap();
    assert_eq!(routes.refresh_trust(&store), 1);
    assert!(matches!(
        routes.send_on(route.id, b"revoked", WAIT, 3, |_| true),
        Err(Error::Route(RouteError::UnknownRoute))
    ));
    assert!(routes.snapshots().next().is_none());
    assert_eq!(
        routes.observe_trusted(&store, expected.as_bytes(), endpoint, 4, 20_000),
        Err(DiscoveryError::UntrustedIdentity)
    );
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
fn open_link_attaches_to_peer_links() {
    let (a, b) = keys();
    let (client, _server) = open_links(&a, &b, None, |_| true);
    let mut links = PeerLinks::<2>::new(b.peer_id().unwrap());
    links.attach(client.unwrap()).unwrap();
    assert_eq!(links.count(), 1);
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
fn open_accept_rejects_a_closed_profile_initiator() {
    let (a, b) = keys();
    let (left, right, _) = sockets();
    let result = thread::scope(|scope| {
        let server =
            scope.spawn(|| TcpLink::accept_open(&Admission::default(), right, &b, |_| true, WAIT));
        let _ = TcpLink::initiate(left, &a, b.peer_id().unwrap(), Duration::from_millis(500));
        server.join().unwrap()
    });
    assert!(result.is_err());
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
