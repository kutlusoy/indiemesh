use super::*;
use crate::udp::UdpLink;
use im_session::open::{cookie::parse_retry, datagram as open_datagram};
use std::{
    net::Ipv4Addr,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex,
    },
    thread,
};

const WAIT: Duration = Duration::from_secs(3);
const MTU: usize = 200;

enum Command {
    Send(PeerId, Vec<u8>),
}

struct Harness {
    address: SocketAddr,
    events: Mutex<mpsc::Receiver<Event>>,
    commands: mpsc::Sender<Command>,
    counts: Mutex<mpsc::Receiver<(usize, usize)>>,
}

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn config() -> Config {
    Config {
        mtu: MTU,
        ..Config::default()
    }
}

fn listener(config: Config) -> UdpListener {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let gate = CookieGate::from_entropy(entropy).unwrap();
    UdpListener::new(socket, gate, config).unwrap()
}

fn run<R>(
    mut listener: UdpListener,
    policy: impl Fn(PeerId) -> bool + Send + Sync,
    body: impl FnOnce(&Harness) -> R,
) -> R {
    let stop = AtomicBool::new(false);
    let stop = &stop;
    let policy = &policy;
    let (event_tx, event_rx) = mpsc::channel();
    let (command_tx, command_rx) = mpsc::channel();
    let (count_tx, count_rx) = mpsc::channel();
    let harness = Harness {
        address: listener.local_addr().unwrap(),
        events: Mutex::new(event_rx),
        commands: command_tx,
        counts: Mutex::new(count_rx),
    };
    thread::scope(|scope| {
        scope.spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                while let Ok(Command::Send(peer, data)) = command_rx.try_recv() {
                    listener.send(peer, &data).unwrap();
                }
                for event in listener
                    .poll(&key(9), Duration::from_millis(10), |peer, _| policy(peer))
                    .unwrap()
                {
                    event_tx.send(event).unwrap();
                }
                let _ = count_tx.send((listener.sessions(), listener.handshakes()));
            }
        });
        struct Stop<'a>(&'a AtomicBool);
        impl Drop for Stop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let _stop = Stop(stop);
        body(&harness)
    })
}

impl Harness {
    fn event(&self) -> Event {
        self.events.lock().unwrap().recv_timeout(WAIT).unwrap()
    }

    fn no_event(&self) {
        assert!(self
            .events
            .lock()
            .unwrap()
            .recv_timeout(Duration::from_millis(300))
            .is_err());
    }

    fn counts(&self) -> (usize, usize) {
        let counts = self.counts.lock().unwrap();
        thread::sleep(Duration::from_millis(100));
        let mut last = counts.recv_timeout(WAIT).unwrap();
        while let Ok(next) = counts.try_recv() {
            last = next;
        }
        last
    }

    fn client(&self, identity: &IdentityKey) -> Result<UdpLink, UdpError> {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.connect(self.address).unwrap();
        UdpLink::initiate_open(socket, identity, None, MTU, WAIT)
    }
}

fn peer(seed: u8) -> PeerId {
    key(seed).peer_id().unwrap()
}

#[test]
fn a_stranger_connects_and_exchanges_datagrams() {
    run(
        listener(config()),
        |_| true,
        |h| {
            let mut client = h.client(&key(1)).unwrap();
            assert_eq!(client.peer(), peer(9));
            assert!(matches!(h.event(), Event::Accepted { peer: p, .. } if p == peer(1)));
            client.send(b"ping", WAIT).unwrap();
            assert_eq!(
                h.event(),
                Event::Datagram {
                    peer: peer(1),
                    data: b"ping".to_vec()
                }
            );
            h.commands
                .send(Command::Send(peer(1), b"pong".to_vec()))
                .unwrap();
            let mut out = [0; 16];
            assert_eq!(client.receive(&mut out, WAIT).unwrap(), 4);
            assert_eq!(&out[..4], b"pong");
        },
    );
}

#[test]
fn many_clients_share_one_socket() {
    run(
        listener(config()),
        |_| true,
        |h| {
            let clients: Vec<_> = (1..=5u8).map(|s| (s, h.client(&key(s)).unwrap())).collect();
            let mut accepted = Vec::new();
            for _ in 0..5 {
                let Event::Accepted { peer, .. } = h.event() else {
                    panic!("expected accept");
                };
                accepted.push(peer);
            }
            assert!((1..=5u8).all(|s| accepted.contains(&peer(s))));
            for (seed, mut client) in clients {
                client.send(&[seed], WAIT).unwrap();
                assert_eq!(
                    h.event(),
                    Event::Datagram {
                        peer: peer(seed),
                        data: vec![seed]
                    }
                );
            }
            assert_eq!(h.counts(), (5, 0));
        },
    );
}

#[test]
fn a_refused_stranger_leaves_no_session() {
    run(
        listener(config()),
        |p| p != peer(1),
        |h| {
            assert!(h.client(&key(1)).is_err());
            h.no_event();
            assert_eq!(h.counts(), (0, 0));
        },
    );
}

#[test]
fn a_bare_first_message_gets_only_a_short_retry_and_no_state() {
    run(
        listener(config()),
        |_| true,
        |h| {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            socket.send_to(&[7; FIRST_LEN], h.address).unwrap();
            let mut buffer = [0; 256];
            let (n, _) = socket.recv_from(&mut buffer).unwrap();
            assert!(n <= FIRST_LEN);
            assert_eq!(h.counts(), (0, 0));
        },
    );
}

#[test]
fn forged_cookies_and_garbage_get_no_reply_and_no_state() {
    run(
        listener(config()),
        |_| true,
        |h| {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_millis(300)))
                .unwrap();
            for len in [1, 20, 31, 33, 51, 52, 53, 64, 96, 118, 200] {
                socket.send_to(&vec![0xA5; len], h.address).unwrap();
            }
            let mut buffer = [0; 256];
            let mut replies = 0;
            while let Ok((n, _)) = socket.recv_from(&mut buffer) {
                assert!(n <= FIRST_LEN);
                replies += 1;
            }
            // Only the 32-byte message may be answered, and only with a Retry.
            assert!(replies <= 1);
            assert_eq!(h.counts(), (0, 0));
            h.no_event();
        },
    );
}

#[test]
fn the_session_limit_keeps_established_sessions() {
    let limited = Config {
        max_sessions: 1,
        ..config()
    };
    run(
        listener(limited),
        |_| true,
        |h| {
            let mut first = h.client(&key(1)).unwrap();
            assert!(matches!(h.event(), Event::Accepted { .. }));
            assert!(h.client(&key(2)).is_err());
            first.send(b"still here", WAIT).unwrap();
            assert!(matches!(h.event(), Event::Datagram { peer: p, .. } if p == peer(1)));
            assert_eq!(h.counts(), (1, 0));
        },
    );
}

#[test]
fn an_unfinished_handshake_expires() {
    let quick = Config {
        handshake_timeout: Duration::from_millis(800),
        ..config()
    };
    run(
        listener(quick),
        |_| true,
        |h| {
            let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
            socket.connect(h.address).unwrap();
            // Run only the first half of the handshake.
            let client = key(1);
            let (initiator, first) = open_datagram::Initiator::start(
                &client,
                None,
                open_datagram::Mode::Datagram,
                super::super::entropy,
            )
            .unwrap();
            socket.send(&first).unwrap();
            socket.set_read_timeout(Some(WAIT)).unwrap();
            let mut buffer = [0; 256];
            let n = socket.recv(&mut buffer).unwrap();
            let cookie = parse_retry(&buffer[..n]).unwrap();
            let retried = initiator.with_cookie(&cookie);
            socket.send(&retried).unwrap();
            socket.recv(&mut buffer).unwrap();
            assert_eq!(h.counts().1, 1);
            thread::sleep(Duration::from_millis(900));
            assert_eq!(h.counts(), (0, 0));
        },
    );
}

#[test]
fn an_idle_session_expires_with_an_event() {
    let quick = Config {
        idle_timeout: Duration::from_millis(300),
        ..config()
    };
    run(
        listener(quick),
        |_| true,
        |h| {
            let _client = h.client(&key(1)).unwrap();
            assert!(matches!(h.event(), Event::Accepted { .. }));
            assert_eq!(h.event(), Event::Expired { peer: peer(1) });
            assert_eq!(h.counts(), (0, 0));
        },
    );
}

#[test]
fn the_same_identity_from_a_new_socket_replaces_the_old_session() {
    run(
        listener(config()),
        |_| true,
        |h| {
            let mut old = h.client(&key(1)).unwrap();
            assert!(matches!(h.event(), Event::Accepted { .. }));
            let mut new = h.client(&key(1)).unwrap();
            assert!(matches!(h.event(), Event::Accepted { .. }));
            assert_eq!(h.counts(), (1, 0));
            old.send(b"old", WAIT).unwrap();
            h.no_event();
            new.send(b"new", WAIT).unwrap();
            assert_eq!(
                h.event(),
                Event::Datagram {
                    peer: peer(1),
                    data: b"new".to_vec()
                }
            );
        },
    );
}

mod reliable {
    use super::*;
    use crate::udp::stream::UdpStreamLink;

    const STREAM_MTU: usize = 600;

    fn reliable() -> UdpListener {
        listener(Config {
            mtu: STREAM_MTU,
            reliable: true,
            ..Config::default()
        })
    }

    /// Serves `listener` in a thread that echoes every record, until `body` ends.
    fn echoing<R>(mut listener: UdpListener, body: impl FnOnce(SocketAddr) -> R) -> R {
        let stop = AtomicBool::new(false);
        let address = listener.local_addr().unwrap();
        thread::scope(|scope| {
            let stop = &stop;
            scope.spawn(move || {
                let mut backlog: Vec<(PeerId, Vec<u8>)> = Vec::new();
                while !stop.load(Ordering::Relaxed) {
                    for event in listener
                        .poll(&key(9), Duration::from_millis(5), |_, _| true)
                        .unwrap()
                    {
                        if let Event::Record { peer, data } = event {
                            backlog.push((peer, data));
                        }
                    }
                    backlog.retain(|(peer, data)| {
                        matches!(listener.send_record(*peer, data), Err(UdpError::Timeout))
                    });
                }
            });
            let result = body(address);
            stop.store(true, Ordering::Relaxed);
            result
        })
    }

    fn connect(address: SocketAddr, seed: u8) -> UdpStreamLink {
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        socket.connect(address).unwrap();
        UdpStreamLink::initiate_open(socket, &key(seed), None, STREAM_MTU, WAIT).unwrap()
    }

    fn record(len: usize, salt: u8) -> Vec<u8> {
        (0..len).map(|i| (i * 7) as u8 ^ salt).collect()
    }

    #[test]
    fn records_travel_in_both_directions_over_one_socket() {
        echoing(reliable(), |address| {
            let mut a = connect(address, 1);
            let mut b = connect(address, 2);
            assert_eq!(a.peer(), peer(9));
            let (ra, rb) = (record(3000, 1), record(2500, 2));
            a.send(&ra, WAIT).unwrap();
            b.send(&rb, WAIT).unwrap();
            let mut buf = vec![0; 4096];
            let n = a.receive(&mut buf, WAIT).unwrap();
            assert_eq!(&buf[..n], &ra[..]);
            let n = b.receive(&mut buf, WAIT).unwrap();
            assert_eq!(&buf[..n], &rb[..]);
        });
    }

    #[test]
    fn many_records_arrive_in_order() {
        echoing(reliable(), |address| {
            let mut client = connect(address, 3);
            let mut buf = vec![0; 4096];
            for i in 0..40u8 {
                let sent = record(900 + usize::from(i) * 13, i);
                client.send(&sent, WAIT).unwrap();
                let n = client.receive(&mut buf, WAIT).unwrap();
                assert_eq!(&buf[..n], &sent[..], "record {i}");
            }
        });
    }

    #[test]
    fn a_reliable_listener_has_no_bare_datagrams_and_a_plain_one_no_records() {
        let mut plain = listener(config());
        assert!(plain.send_record(peer(1), b"x").is_err());
        let mut stream = reliable();
        assert!(stream.send(peer(1), b"x").is_err());
        assert!(!stream.has_room(peer(1), 1));
        assert_eq!(stream.max_record(), im_session::MAX_PLAINTEXT);
    }

    #[test]
    fn a_silent_session_expires_and_a_closed_one_is_ended() {
        let mut l = listener(Config {
            mtu: STREAM_MTU,
            reliable: true,
            idle_timeout: Duration::from_millis(300),
            ..Config::default()
        });
        let address = l.local_addr().unwrap();
        thread::scope(|scope| {
            let client = scope.spawn(move || {
                let _link = connect(address, 4);
                thread::sleep(Duration::from_millis(100));
            });
            let mut expired = false;
            let mut accepted = false;
            for _ in 0..200 {
                for event in l
                    .poll(&key(9), Duration::from_millis(10), |_, _| true)
                    .unwrap()
                {
                    match event {
                        Event::Accepted { .. } => accepted = true,
                        Event::Expired { .. } => expired = true,
                        _ => {}
                    }
                }
                if expired {
                    break;
                }
            }
            client.join().unwrap();
            assert!(accepted && expired);
            assert_eq!(l.sessions(), 0);
        });
    }
}
