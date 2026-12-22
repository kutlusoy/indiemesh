use super::*;
use crate::udp::lossy_tests::{relay, Way};
use crate::udp::transport;
use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    thread, vec,
    vec::Vec,
};

const WAIT: Duration = Duration::from_secs(10);
const MTU: usize = 1200;

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn record(i: u32, len: usize) -> Vec<u8> {
    let mut data = vec![(i % 251) as u8; len];
    data[..4].copy_from_slice(&i.to_be_bytes());
    data
}

fn length(i: u32) -> usize {
    16 + (i as usize * 53) % 1000
}

fn connected(to: SocketAddr) -> UdpSocket {
    let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    socket.connect(to).unwrap();
    socket
}

/// Keeps driving a link until everything it sent was acknowledged.
fn drain(link: &mut UdpStreamLink) {
    let until = Instant::now() + WAIT;
    while link.stream.transport.backlog() > 0 && Instant::now() < until {
        link.pump(Duration::from_millis(20)).unwrap();
    }
}

/// Sends `count` records one way, checking order and content at the far end.
fn one_way(sender: &mut UdpStreamLink, receiver: &mut UdpStreamLink, count: u32) {
    thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let mut out = [0; MTU];
            for i in 0..count {
                let n = receiver.receive(&mut out, WAIT).unwrap();
                assert_eq!(out[..n], record(i, length(i))[..], "record {i}");
            }
        });
        for i in 0..count {
            sender.send(&record(i, length(i)), WAIT).unwrap();
        }
        drain(sender);
        reader.join().unwrap();
    });
}

struct Stop<'a>(&'a AtomicBool);

impl Drop for Stop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Connects a client and a server through a relay that drops what `drop` selects.
fn with_pair<R>(
    drop: impl Fn(Way, usize) -> bool + Send,
    body: impl FnOnce(UdpStreamLink, UdpStreamLink) -> R,
) -> R {
    let stop = AtomicBool::new(false);
    let gate = CookieGate::from_entropy(super::super::entropy).unwrap();
    let server_socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let server_address = server_socket.local_addr().unwrap();
    thread::scope(|scope| {
        let _stop = Stop(&stop);
        let (front, back) = relay(scope, &stop, server_address, drop);
        server_socket.connect(back.local_addr().unwrap()).unwrap();
        let server = scope.spawn(|| {
            UdpStreamLink::accept_open(
                &Admission::default(),
                &gate,
                server_socket,
                &key(9),
                |_| true,
                MTU,
                WAIT,
            )
            .unwrap()
        });
        let client =
            UdpStreamLink::initiate_open(connected(front), &key(1), None, MTU, WAIT).unwrap();
        let server = server.join().unwrap();
        let result = body(client, server);
        stop.store(true, Ordering::Relaxed);
        result
    })
}

fn random_loss(permille: u64, seed: u64) -> impl Fn(Way, usize) -> bool + Send {
    let state = AtomicU64::new(seed);
    move |_, _| {
        let mut x = state.load(Ordering::Relaxed);
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        state.store(x, Ordering::Relaxed);
        x % 1000 < permille
    }
}

#[test]
fn records_arrive_in_order_over_a_clean_path() {
    with_pair(
        |_, _| false,
        |mut client, mut server| {
            assert_eq!(client.peer(), key(9).peer_id().unwrap());
            assert_eq!(server.peer(), key(1).peer_id().unwrap());
            one_way(&mut client, &mut server, 3000);
            one_way(&mut server, &mut client, 500);
        },
    );
}

#[test]
fn records_arrive_in_order_over_a_lossy_path() {
    with_pair(
        random_loss(100, 0x9E3779B97F4A7C15),
        |mut client, mut server| {
            one_way(&mut client, &mut server, 400);
            one_way(&mut server, &mut client, 200);
        },
    );
}

#[test]
fn both_sides_send_at_the_same_time() {
    with_pair(random_loss(50, 77), |mut client, mut server| {
        thread::scope(|scope| {
            let a = scope.spawn(|| {
                let mut out = [0; MTU];
                for i in 0..100 {
                    client.send(&record(i, 100), WAIT).unwrap();
                }
                for i in 0..100 {
                    let n = client.receive(&mut out, WAIT).unwrap();
                    assert_eq!(out[..n], record(i, 100)[..]);
                }
                drain(&mut client);
            });
            let mut out = [0; MTU];
            for i in 0..100 {
                server.send(&record(i, 100), WAIT).unwrap();
            }
            for i in 0..100 {
                let n = server.receive(&mut out, WAIT).unwrap();
                assert_eq!(out[..n], record(i, 100)[..]);
            }
            drain(&mut server);
            a.join().unwrap();
        });
    });
}

#[test]
fn an_orderly_close_is_reported_after_the_data() {
    with_pair(
        |_, _| false,
        |mut client, mut server| {
            thread::scope(|scope| {
                let reader = scope.spawn(|| {
                    let mut out = [0; MTU];
                    for i in 0..20 {
                        let n = server.receive(&mut out, WAIT).unwrap();
                        assert_eq!(out[..n], record(i, 64)[..]);
                    }
                    assert!(matches!(
                        server.receive(&mut out, WAIT),
                        Err(UdpError::Closed)
                    ));
                });
                for i in 0..20 {
                    client.send(&record(i, 64), WAIT).unwrap();
                }
                client.close(WAIT);
                reader.join().unwrap();
            });
        },
    );
}

#[test]
fn a_vanished_peer_is_noticed() {
    with_pair(
        |_, _| false,
        |mut client, server| {
            drop(server);
            let mut quick = transport::Config::new(1000);
            quick.keepalive_ms = 300;
            quick.idle_ms = 2_000;
            quick.max_retries = 3;
            quick.initial_rto_ms = 200;
            quick.max_rto_ms = 400;
            client.stream.transport = Transport::new(quick, client.now()).unwrap();
            let started = Instant::now();
            let mut result = Ok(());
            while started.elapsed() < Duration::from_secs(5) {
                result = client.send(&record(0, 64), WAIT);
                if result.is_ok() {
                    result = client.wait_readable(Duration::from_millis(200)).map(|_| ());
                }
                if result.is_err() {
                    break;
                }
            }
            assert!(matches!(result, Err(UdpError::Closed)), "{result:?}");
        },
    );
}

#[test]
fn oversized_records_are_refused() {
    with_pair(
        |_, _| false,
        |mut client, _server| {
            let max = client.max_record();
            assert!(matches!(
                client.send(&vec![0; max + 1], WAIT),
                Err(UdpError::InvalidLength)
            ));
        },
    );
}

#[test]
fn large_records_are_split_and_arrive_whole() {
    with_pair(random_loss(60, 5), |mut client, mut server| {
        let sizes = [0, 1, 1000, 1500, 3000, im_session::MAX_PLAINTEXT];
        thread::scope(|scope| {
            let reader = scope.spawn(|| {
                let mut out = vec![0; im_session::MAX_PLAINTEXT];
                for (i, size) in sizes.iter().enumerate() {
                    let n = server.receive(&mut out, WAIT).unwrap();
                    assert_eq!(n, *size);
                    assert_eq!(out[..n], record_of(i as u32, *size)[..]);
                }
            });
            for (i, size) in sizes.iter().enumerate() {
                client
                    .send(&record_of(i as u32, *size), WAIT)
                    .unwrap_or_else(|e| panic!("{size}: {e:?}"));
            }
            drain(&mut client);
            reader.join().unwrap();
        });
    });
}

fn record_of(i: u32, len: usize) -> Vec<u8> {
    (0..len)
        .map(|k| (k as u32).wrapping_mul(31).wrapping_add(i) as u8)
        .collect()
}
