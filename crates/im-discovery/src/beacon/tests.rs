use super::*;
use std::vec;

fn sample() -> Beacon {
    Beacon {
        caps: RELAY | SERVICES,
        tcp_port: 47474,
        udp_port: 47474,
        nonce: [1, 2, 3, 4],
    }
}

#[test]
fn the_wire_form_is_pinned_and_strict() {
    let bytes = sample().encode();
    assert_eq!(
        bytes,
        [0x49, 0x42, 1, 5, 0xb9, 0x72, 0xb9, 0x72, 1, 2, 3, 4]
    );
    assert_eq!(Beacon::decode(&bytes), Some(sample()));
    for cut in 0..LEN {
        assert_eq!(Beacon::decode(&bytes[..cut]), None);
    }
    assert_eq!(Beacon::decode(&[bytes.as_slice(), &[0]].concat()), None);
    for (at, value) in [(0, 0), (1, 0), (2, 2), (3, 8), (3, 0x80)] {
        let mut bad = bytes;
        bad[at] = value;
        assert_eq!(Beacon::decode(&bad), None, "byte {at}");
    }
    let mut none = bytes;
    none[4..8].fill(0);
    assert_eq!(Beacon::decode(&none), None);
}

fn pair() -> (Beacons, Beacons) {
    // Both listen on ports of their own and send to each other.
    let a = Beacons::start(
        Config {
            port: 0,
            ..Config::default()
        },
        RELAY,
        1000,
        2000,
        [1; 4],
    )
    .unwrap();
    let b = Beacons::start(
        Config {
            port: 0,
            ..Config::default()
        },
        RELAY | GATEWAY,
        3000,
        0,
        [2; 4],
    )
    .unwrap();
    (a, b)
}

fn target(of: &Beacons) -> Vec<SocketAddr> {
    vec![SocketAddr::from(([127, 0, 0, 1], of.port().unwrap()))]
}

fn wait(b: &mut Beacons, now: Instant) -> Vec<Heard> {
    for _ in 0..200 {
        let heard = b.poll(now);
        if !heard.is_empty() {
            return heard;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    Vec::new()
}

#[test]
fn two_nodes_hear_each_other_and_not_themselves() {
    let (mut a, mut b) = pair();
    a.config.targets = target(&b);
    b.config.targets = target(&a);
    let now = Instant::now();
    let heard_by_b = {
        a.poll(now);
        wait(&mut b, now)
    };
    assert_eq!(heard_by_b.len(), 1);
    assert_eq!(heard_by_b[0].udp().unwrap().port(), 2000);
    assert_eq!(heard_by_b[0].tcp().unwrap().port(), 1000);
    assert_eq!(heard_by_b[0].caps, RELAY);
    assert_eq!(heard_by_b[0].ip, IpAddr::from([127, 0, 0, 1]));
    let heard_by_a = wait(&mut a, now);
    assert_eq!(heard_by_a.len(), 1);
    assert_eq!(heard_by_a[0].tcp_port, 3000);
    assert_eq!(heard_by_a[0].udp(), None);
    // A refresh is not new, and the list keeps one entry.
    a.poll(now + Duration::from_secs(6));
    assert!(wait(&mut b, now + Duration::from_secs(6)).is_empty());
    assert_eq!(b.heard().count(), 1);
}

#[test]
fn a_beacon_to_oneself_is_ignored() {
    let (mut a, _) = pair();
    a.config.targets = target(&a);
    let now = Instant::now();
    a.poll(now);
    std::thread::sleep(Duration::from_millis(50));
    assert!(a.poll(now).is_empty());
    assert_eq!(a.heard().count(), 0);
}

#[test]
fn entries_expire_and_a_flood_cannot_grow_the_list() {
    let (mut a, mut b) = pair();
    b.config.max_heard = 4;
    b.config.max_per_poll = 100;
    let to_b = target(&b);
    let now = Instant::now();
    let raw = UdpSocket::bind("127.0.0.1:0").unwrap();
    for i in 0..20u8 {
        let beacon = Beacon {
            nonce: [9, 9, 9, i],
            ..sample()
        };
        raw.send_to(&beacon.encode(), to_b[0]).unwrap();
    }
    raw.send_to(&[0; 5], to_b[0]).unwrap();
    std::thread::sleep(Duration::from_millis(50));
    b.poll(now);
    assert_eq!(b.heard().count(), 4);
    b.poll(now + b.config.lifetime + Duration::from_secs(1));
    assert_eq!(b.heard().count(), 0);
    // Quiet mode slows the sender.
    a.config.targets = to_b;
    a.poll(now);
    a.set_quiet(true);
    assert!(a.last_sent.is_some());
    let before = a.last_sent;
    a.poll(now + Duration::from_secs(30));
    assert_eq!(a.last_sent, before);
    a.poll(now + Duration::from_secs(61));
    assert_ne!(a.last_sent, before);
}

#[test]
fn only_link_local_sources_are_taken_over_ipv6() {
    for (text, yes) in [
        ("fe80::1", true),
        ("febf::1", true),
        ("fec0::1", false),
        ("2001:db8::1", false),
        ("::1", false),
        ("ff02::1", false),
        ("::ffff:192.0.2.1", false),
    ] {
        assert_eq!(link_local(&text.parse().unwrap()), yes, "{text}");
    }
}

#[test]
fn a_link_local_neighbour_is_dialled_on_its_interface() {
    let heard = Heard {
        ip: "fe80::1".parse().unwrap(),
        scope: 7,
        caps: RELAY | GATEWAY,
        tcp_port: 10,
        udp_port: 0,
        nonce: [0; 4],
    };
    let SocketAddr::V6(tcp) = heard.tcp().unwrap() else {
        panic!("an IPv6 address");
    };
    assert_eq!((tcp.port(), tcp.scope_id()), (10, 7));
    assert!(heard.udp().is_none() && heard.gateway());
    let plain = Heard {
        ip: "192.0.2.1".parse().unwrap(),
        scope: 0,
        caps: RELAY,
        ..heard
    };
    assert_eq!(plain.tcp(), Some("192.0.2.1:10".parse().unwrap()));
    assert!(!plain.gateway());
}

#[test]
fn the_ipv6_socket_follows_the_port_after_the_ipv4_one_and_stays_off_for_port_zero() {
    let (a, _) = pair();
    assert!(a.socket6.is_none(), "port 0 means tests: no IPv6");
}
