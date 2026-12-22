//! Handshake recovery over a relay that drops chosen datagrams.

use super::{listener, *};
use im_session::open::cookie::CookieGate;
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
};

const WAIT: Duration = Duration::from_secs(8);
const MTU: usize = 200;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Way {
    ToServer,
    ToClient,
}

/// Forwards between one client and a server, dropping the datagrams `drop`
/// selects by direction and position in that direction.
pub(crate) fn relay<'scope, 'env>(
    scope: &'scope thread::Scope<'scope, 'env>,
    stop: &'env AtomicBool,
    server: SocketAddr,
    drop: impl Fn(Way, usize) -> bool + Send + 'scope,
) -> (SocketAddr, UdpSocket) {
    let front = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let back = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    back.connect(server).unwrap();
    let front_address = front.local_addr().unwrap();
    let back_clone = back.try_clone().unwrap();
    front
        .set_read_timeout(Some(Duration::from_millis(2)))
        .unwrap();
    back.set_read_timeout(Some(Duration::from_millis(2)))
        .unwrap();
    scope.spawn(move || {
        let mut client = None;
        let (mut up, mut down) = (0, 0);
        let mut buffer = [0; 2048];
        while !stop.load(Ordering::Relaxed) {
            if let Ok((n, from)) = front.recv_from(&mut buffer) {
                client = Some(from);
                if !drop(Way::ToServer, up) {
                    back.send(&buffer[..n]).unwrap();
                }
                up += 1;
            }
            if let Ok(n) = back.recv(&mut buffer) {
                if let Some(client) = client {
                    if !drop(Way::ToClient, down) {
                        front.send_to(&buffer[..n], client).unwrap();
                    }
                }
                down += 1;
            }
        }
    });
    (front_address, back_clone)
}

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn client_socket(to: SocketAddr) -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.connect(to).unwrap();
    socket
}

/// Client to server order: first, first with cookie, third, proof.
/// Server to client order: retry, second, proof.
const LOSSES: [(Way, usize); 7] = [
    (Way::ToServer, 0),
    (Way::ToServer, 1),
    (Way::ToServer, 2),
    (Way::ToServer, 3),
    (Way::ToClient, 0),
    (Way::ToClient, 1),
    (Way::ToClient, 2),
];

#[test]
fn a_connected_server_recovers_from_each_single_loss() {
    for (way, index) in LOSSES {
        let stop = AtomicBool::new(false);
        let gate = CookieGate::from_entropy(entropy).unwrap();
        let server_socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let server_address = server_socket.local_addr().unwrap();
        thread::scope(|scope| {
            let (front, back) = relay(scope, &stop, server_address, move |w, i| {
                w == way && i == index
            });
            server_socket.connect(back.local_addr().unwrap()).unwrap();
            let server = scope.spawn(|| {
                let mut link = UdpLink::accept_open(
                    &Admission::default(),
                    &gate,
                    server_socket,
                    &key(9),
                    |_| true,
                    MTU,
                    WAIT,
                )
                .unwrap_or_else(|e| panic!("{way:?} {index}: server {e:?}"));
                let mut out = [0; 16];
                // A repeated proof arrives as an invalid record and makes the
                // server answer with the proof again.
                loop {
                    match link.receive(&mut out, WAIT) {
                        Ok(n) => return out[..n].to_vec(),
                        Err(UdpError::Datagram(_)) => continue,
                        Err(error) => panic!("{way:?} {index}: {error:?}"),
                    }
                }
            });
            let client = UdpLink::initiate_open(client_socket(front), &key(1), None, MTU, WAIT);
            let mut client = client.unwrap_or_else(|e| {
                stop.store(true, Ordering::Relaxed);
                panic!("{way:?} {index}: client {e:?}")
            });
            client.send(b"hello", WAIT).unwrap();
            assert_eq!(server.join().unwrap(), b"hello");
            stop.store(true, Ordering::Relaxed);
        });
    }
}

#[test]
fn a_listener_recovers_from_each_single_loss() {
    for (way, index) in LOSSES {
        let stop = AtomicBool::new(false);
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let gate = CookieGate::from_entropy(entropy).unwrap();
        let mut listener = listener::UdpListener::new(
            socket,
            key(9),
            gate,
            listener::Config {
                mtu: MTU,
                ..listener::Config::default()
            },
        )
        .unwrap();
        let address = listener.local_addr().unwrap();
        let accepted = AtomicUsize::new(0);
        let received = AtomicUsize::new(0);
        thread::scope(|scope| {
            let (front, _back) = relay(scope, &stop, address, move |w, i| w == way && i == index);
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    for event in listener
                        .poll(Duration::from_millis(5), |_, _| true)
                        .unwrap()
                    {
                        match event {
                            listener::Event::Accepted { .. } => {
                                accepted.fetch_add(1, Ordering::Relaxed);
                            }
                            listener::Event::Datagram { data, .. } => {
                                assert_eq!(data, b"hello");
                                received.fetch_add(1, Ordering::Relaxed);
                            }
                            listener::Event::Expired { .. } | listener::Event::Record { .. } => {}
                        }
                    }
                }
            });
            let mut client = UdpLink::initiate_open(client_socket(front), &key(1), None, MTU, WAIT)
                .unwrap_or_else(|e| {
                    stop.store(true, Ordering::Relaxed);
                    panic!("{way:?} {index}: client {e:?}")
                });
            client.send(b"hello", WAIT).unwrap();
            let end = Instant::now() + WAIT;
            while received.load(Ordering::Relaxed) == 0 && Instant::now() < end {
                thread::sleep(Duration::from_millis(10));
            }
            stop.store(true, Ordering::Relaxed);
        });
        assert_eq!(accepted.load(Ordering::Relaxed), 1, "{way:?} {index}");
        assert_eq!(received.load(Ordering::Relaxed), 1, "{way:?} {index}");
    }
}

#[test]
fn a_dead_path_ends_within_the_timeout() {
    let stop = AtomicBool::new(false);
    let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let started = Instant::now();
    thread::scope(|scope| {
        let (front, _back) = relay(scope, &stop, server.local_addr().unwrap(), |_, _| true);
        let result = UdpLink::initiate_open(
            client_socket(front),
            &key(1),
            None,
            MTU,
            Duration::from_secs(2),
        );
        assert!(matches!(result, Err(UdpError::Timeout)));
        stop.store(true, Ordering::Relaxed);
    });
    assert!(started.elapsed() < Duration::from_secs(4));
}

#[test]
fn retransmissions_are_bounded() {
    let stop = AtomicBool::new(false);
    let server = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let count = AtomicUsize::new(0);
    thread::scope(|scope| {
        let count = &count;
        let (front, _back) = relay(scope, &stop, server.local_addr().unwrap(), move |w, _| {
            if w == Way::ToServer {
                count.fetch_add(1, Ordering::Relaxed);
            }
            true
        });
        let _ = UdpLink::initiate_open(
            client_socket(front),
            &key(1),
            None,
            MTU,
            Duration::from_secs(30),
        );
        stop.store(true, Ordering::Relaxed);
    });
    assert_eq!(count.load(Ordering::Relaxed), MAX_TRANSMISSIONS);
}

fn pair() -> (UdpSocket, UdpSocket) {
    let a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    a.connect(b.local_addr().unwrap()).unwrap();
    b.connect(a.local_addr().unwrap()).unwrap();
    (a, b)
}

#[test]
fn open_message_link_carries_a_fragmented_message() {
    use im_session::fragment::Progress;
    let (left, right) = pair();
    let gate = CookieGate::from_entropy(entropy).unwrap();
    let message = core::array::from_fn::<_, 600, _>(|i| (i % 251) as u8);
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            let mut storage = [0; 1024];
            let mut link = UdpMessageLink::accept_open(
                &Admission::default(),
                &gate,
                right,
                &key(9),
                |_| true,
                MTU,
                WAIT,
                &mut storage,
                2000,
            )
            .unwrap();
            loop {
                match link.receive(WAIT) {
                    Ok(Progress::Complete { message, .. }) => return message.to_vec(),
                    Ok(_) | Err(UdpError::Datagram(_)) => continue,
                    Err(error) => panic!("{error:?}"),
                }
            }
        });
        let mut storage = [0; 1024];
        let mut link =
            UdpMessageLink::initiate_open(left, &key(1), None, MTU, WAIT, &mut storage, 2000)
                .unwrap();
        assert_eq!(link.peer(), key(9).peer_id().unwrap());
        link.send_message(&message, WAIT).unwrap();
        assert_eq!(server.join().unwrap(), message);
    });
}

#[test]
fn open_reliable_link_delivers_and_acknowledges() {
    use im_session::fragment::{
        reliable::{Config as ReliableConfig, Event, SendStatus},
        Progress,
    };
    let (left, right) = pair();
    let gate = CookieGate::from_entropy(entropy).unwrap();
    let config = ReliableConfig {
        mtu: MTU,
        window: 4,
        min_interval_ms: 1,
        retry_ms: 60,
        send_timeout_ms: 3000,
        receive_timeout_ms: 3000,
        max_attempts: 8,
    };
    let message = core::array::from_fn::<_, 500, _>(|i| (i % 251) as u8);
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            let (mut tx, mut rx) = ([0; 1024], [0; 1024]);
            let mut link = UdpReliableLink::accept_open(
                &Admission::default(),
                &gate,
                right,
                &key(9),
                |_| true,
                config,
                WAIT,
                &mut tx,
                &mut rx,
            )
            .unwrap();
            let end = Instant::now() + WAIT;
            let mut received = None;
            let mut done = None;
            while Instant::now() < end
                && done.is_none_or(|at: Instant| at.elapsed() < Duration::from_millis(500))
            {
                match link.receive(Duration::from_millis(20)) {
                    Ok(Event::Data(Progress::Complete { message, .. })) => {
                        received = Some(message.to_vec());
                        done = Some(Instant::now());
                    }
                    Ok(_) | Err(UdpError::Timeout | UdpError::Datagram(_)) => {}
                    Err(error) => panic!("{error:?}"),
                }
                while link.poll(Duration::from_millis(5)).unwrap() {}
            }
            received.expect("no message")
        });
        let (mut tx, mut rx) = ([0; 1024], [0; 1024]);
        let mut link =
            UdpReliableLink::initiate_open(left, &key(1), None, config, WAIT, &mut tx, &mut rx)
                .unwrap();
        let id = link.start(&message).unwrap();
        let end = Instant::now() + WAIT;
        while Instant::now() < end && link.status() != SendStatus::Delivered(id) {
            link.poll(Duration::from_millis(20)).unwrap();
            let _ = link.receive(Duration::from_millis(20));
        }
        assert_eq!(link.status(), SendStatus::Delivered(id));
        assert_eq!(server.join().unwrap(), message);
    });
}
