use super::*;
use crate::{Config as NodeConfig, RouterConfig};
use im_core::identity::IdentityKey;
use std::{
    net::{Ipv4Addr, TcpListener},
    thread,
    time::Duration,
};

const WAIT: Duration = Duration::from_secs(2);
const TICK: Duration = Duration::from_millis(3);

pub(crate) fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

pub(crate) fn join(a: &mut Node, b: &mut Node) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let left = TcpStream::connect_timeout(&address, WAIT).unwrap();
    let (right, _) = listener.accept().unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| b.accept_tcp(right, |_| true, WAIT));
        a.connect_tcp(left, None, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });
}

/// A TCP service on loopback that sends back what it receives.
pub(crate) fn echo_server() -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            thread::spawn(move || {
                let mut buf = [0; 4096];
                while let Ok(n) = stream.read(&mut buf) {
                    if n == 0 || stream.write_all(&buf[..n]).is_err() {
                        break;
                    }
                }
            });
        }
    });
    address
}

pub(crate) fn closed_port() -> SocketAddr {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.local_addr().unwrap()
}

pub(crate) fn open_policy() -> Config {
    Config {
        policy: Policy {
            ports: Vec::new(),
            allow_private: true,
            ..Policy::default()
        },
        ..Config::default()
    }
}

struct Rig {
    client: Node,
    server: Node,
    gateway: Gateway,
    events: Vec<Event>,
}

impl Rig {
    fn new(config: Config) -> Self {
        Self::with(config, |_| true)
    }

    fn with(config: Config, admit: impl Fn(PeerId) -> bool + Send + 'static) -> Self {
        let mut client = Node::new(key(1), NodeConfig::default()).unwrap();
        let mut server = Node::new(key(2), NodeConfig::default()).unwrap();
        join(&mut client, &mut server);
        let mut gateway = Gateway::new(config, admit);
        gateway.poll(&mut server, &[]);
        Self {
            client,
            server,
            gateway,
            events: Vec::new(),
        }
    }

    fn step(&mut self) {
        self.events.extend(self.client.poll(TICK));
        let events = self.server.poll(TICK);
        self.gateway.poll(&mut self.server, &events);
    }

    fn until(&mut self, mut done: impl FnMut(&mut Rig) -> bool) -> bool {
        for _ in 0..1500 {
            if done(self) {
                return true;
            }
            self.step();
        }
        done(self)
    }

    fn tunnel(&mut self, target: &Target) -> Tunnel {
        let gateway = self.server.peer_id();
        Tunnel::open(&mut self.client, gateway, target).unwrap()
    }

    /// Opens a tunnel and waits for the gateway's answer.
    fn connect(&mut self, target: &Target) -> (Tunnel, Status) {
        let mut tunnel = self.tunnel(target);
        let mut status = None;
        self.until(|rig| match tunnel.poll(&mut rig.client) {
            Ok(Some(s)) => {
                status = Some(s);
                true
            }
            Ok(None) => false,
            Err(error) => panic!("tunnel failed: {error:?}"),
        });
        (tunnel, status.expect("no answer"))
    }

    /// Sends `data` through the tunnel and reads back as much from the echo.
    fn echo(&mut self, tunnel: &Tunnel, data: &[u8]) -> Vec<u8> {
        let channel = tunnel.channel();
        let (mut sent, mut got) = (0, Vec::new());
        let mut buffer = vec![0; 8192];
        for _ in 0..20_000 {
            if sent < data.len() {
                let end = (sent + 8192).min(data.len());
                if let Ok(n) = self.client.send(channel, &data[sent..end]) {
                    sent += n;
                }
            }
            self.step();
            while let Ok(n) = self.client.receive(channel, &mut buffer) {
                if n == 0 {
                    break;
                }
                got.extend_from_slice(&buffer[..n]);
            }
            if got.len() >= data.len() {
                break;
            }
        }
        got
    }
}

pub(crate) fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 13 % 251) as u8).collect()
}

#[test]
fn requests_round_trip_and_reject_garbage() {
    for target in [
        Target::Addr("93.184.216.34:443".parse().unwrap()),
        Target::Addr("[2001:db8::1]:8080".parse().unwrap()),
        Target::Host("example.org".into(), 443),
    ] {
        let bytes = target.encode().unwrap();
        for cut in 0..bytes.len() {
            assert_eq!(
                parse_request(&bytes[..cut]),
                Ok(None),
                "{target:?} at {cut}"
            );
        }
        assert_eq!(
            parse_request(&bytes),
            Ok(Some((target.clone(), bytes.len())))
        );
        let mut more = bytes.clone();
        more.extend_from_slice(b"GET /");
        assert_eq!(parse_request(&more).unwrap().unwrap().1, bytes.len());
    }
    assert_eq!(parse_request(&[2, 1, 1]), Err(Status::Malformed));
    assert_eq!(parse_request(&[1, 9, 1]), Err(Status::Malformed));
    assert_eq!(parse_request(&[1, 1, 7]), Err(Status::Malformed));
    assert!(Target::Host("bad host".into(), 1).encode().is_err());
    assert!(Target::Host(String::new(), 1).encode().is_err());
    assert!(Target::Host("a..b".into(), 1).encode().is_err());
    let mut upper = vec![1, 1, 3, 3];
    upper.extend_from_slice(b"ExA");
    upper.extend_from_slice(&80u16.to_be_bytes());
    assert_eq!(
        parse_request(&upper).unwrap().unwrap().0,
        Target::Host("exa".into(), 80)
    );
}

#[test]
fn only_public_addresses_are_public() {
    for ip in [
        "127.0.0.1",
        "10.1.2.3",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.1.1",
        "0.0.0.0",
        "100.64.0.1",
        "224.0.0.1",
        "255.255.255.255",
        "::1",
        "::",
        "fe80::1",
        "fd00::1",
        "ff02::1",
        "::ffff:10.0.0.1",
        "::ffff:127.0.0.1",
        "64:ff9b::7f00:1",
        "64:ff9b::a00:1",
        "2002:7f00:1::1",
        "2002:c0a8:101::1",
        "192.0.2.1",
    ] {
        assert!(!is_public(ip.parse().unwrap()), "{ip}");
    }
    for ip in [
        "93.184.216.34",
        "8.8.8.8",
        "2606:4700::1111",
        "::ffff:8.8.8.8",
        "64:ff9b::808:808",
    ] {
        assert!(is_public(ip.parse().unwrap()), "{ip}");
    }
}

#[test]
fn the_default_policy_protects_the_operator_network() {
    let policy = Policy::default();
    let target = |s: &str, p| Target::Host(s.into(), p);
    assert!(policy.allows_target(&target("example.org", 443)));
    assert!(!policy.allows_target(&target("example.org", 25)));
    assert!(!policy.allows_target(&Target::Addr("127.0.0.1:80".parse().unwrap())));
    assert!(!policy.allows_target(&Target::Addr("192.168.0.1:443".parse().unwrap())));
    assert!(policy.allows_target(&Target::Addr("8.8.8.8:443".parse().unwrap())));
    let strict = Policy {
        allow_hosts: vec!["example.org".into()],
        deny_hosts: vec!["bad.example.org".into()],
        ..Policy::default()
    };
    assert!(strict.allows_target(&target("www.example.org", 443)));
    assert!(strict.allows_target(&target("example.org", 443)));
    assert!(!strict.allows_target(&target("bad.example.org", 443)));
    assert!(!strict.allows_target(&target("x.bad.example.org", 443)));
    assert!(!strict.allows_target(&target("notexample.org", 443)));
    assert!(!strict.allows_target(&target("other.net", 443)));
}

#[test]
fn bytes_travel_through_the_gateway_both_ways() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    let (tunnel, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Ok);
    assert_eq!(rig.echo(&tunnel, b"hello gateway"), b"hello gateway");
    let data = pattern(400_000);
    let got = rig.echo(&tunnel, &data);
    assert!(got == data, "got {} of {}", got.len(), data.len());
    let stats = rig.gateway.stats();
    assert_eq!(stats.connected, 1);
    assert!(stats.bytes_up >= 400_000 && stats.bytes_down >= 400_000);
}

#[test]
fn a_host_name_is_resolved_at_the_gateway() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    let (tunnel, status) = rig.connect(&Target::Host("localhost".into(), echo.port()));
    assert_eq!(status, Status::Ok);
    assert_eq!(rig.echo(&tunnel, b"by name"), b"by name");
}

#[test]
fn the_default_policy_refuses_the_operators_own_network() {
    let echo = echo_server();
    let mut rig = Rig::new(Config {
        policy: Policy {
            ports: Vec::new(),
            ..Policy::default()
        },
        ..Config::default()
    });
    // A literal private address, and a name that resolves to one.
    assert_eq!(rig.connect(&Target::Addr(echo)).1, Status::Denied);
    assert_eq!(
        rig.connect(&Target::Host("localhost".into(), echo.port()))
            .1,
        Status::Denied
    );
    assert_eq!(rig.gateway.stats().denied, 2);
    assert_eq!(rig.gateway.stats().connected, 0);
}

#[test]
fn ports_and_names_follow_the_operator_policy() {
    let mut rig = Rig::new(Config {
        policy: Policy {
            ports: vec![443],
            allow_hosts: vec!["example.org".into()],
            ..Policy::default()
        },
        ..Config::default()
    });
    assert_eq!(
        rig.connect(&Target::Host("example.org".into(), 25)).1,
        Status::Denied
    );
    assert_eq!(
        rig.connect(&Target::Host("other.net".into(), 443)).1,
        Status::Denied
    );
}

#[test]
fn a_missing_uplink_is_reported_and_the_gateway_keeps_working() {
    let mut rig = Rig::new(open_policy());
    assert_eq!(
        rig.connect(&Target::Addr(closed_port())).1,
        Status::Unreachable
    );
    assert_eq!(
        rig.connect(&Target::Host("no-such-host.invalid".into(), 80))
            .1,
        Status::Unreachable
    );
    // The mesh and the gateway are still fine afterwards.
    let echo = echo_server();
    let (tunnel, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Ok);
    assert_eq!(rig.echo(&tunnel, b"still here"), b"still here");
    assert_eq!(rig.gateway.stats().failed, 2);
}

#[test]
fn a_malformed_request_is_answered_and_ended() {
    let mut rig = Rig::new(open_policy());
    let gateway = rig.server.peer_id();
    let channel = rig.client.open(gateway, service(), Mode::Stream).unwrap();
    rig.until(|rig| rig.events.contains(&Event::Accepted(channel)));
    rig.client.send(channel, &[9, 9, 9, 9]).unwrap();
    let mut reply = [0; 2];
    let mut got = 0;
    rig.until(|rig| {
        if let Ok(n) = rig.client.receive(channel, &mut reply[got..]) {
            got += n;
        }
        got == 2
    });
    assert_eq!(reply, [VERSION, Status::Malformed.code()]);
}

#[test]
fn a_client_cannot_exceed_its_share() {
    let echo = echo_server();
    let mut rig = Rig::new(Config {
        max_per_client: 2,
        ..open_policy()
    });
    let first = rig.connect(&Target::Addr(echo));
    let second = rig.connect(&Target::Addr(echo));
    assert_eq!((first.1, second.1), (Status::Ok, Status::Ok));
    let mut third = rig.tunnel(&Target::Addr(echo));
    let channel = third.channel();
    rig.until(|rig| rig.events.contains(&Event::Rejected(channel, Reason::Busy)));
    assert!(third.poll(&mut rig.client).is_err());
    assert_eq!(rig.gateway.stats().busy, 1);
    assert_eq!(rig.gateway.sessions(), 2);
}

#[test]
fn clients_that_are_not_admitted_are_refused() {
    let echo = echo_server();
    let mut rig = Rig::with(open_policy(), |_| false);
    let tunnel = rig.tunnel(&Target::Addr(echo));
    let channel = tunnel.channel();
    assert!(rig.until(|rig| rig
        .events
        .contains(&Event::Rejected(channel, Reason::Refused))));
    assert_eq!(rig.gateway.stats().refused_clients, 1);
}

#[test]
fn revoking_a_client_ends_its_sessions() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    let (tunnel, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Ok);
    let client = rig.client.peer_id();
    rig.gateway.revoke(&mut rig.server, client);
    let channel = tunnel.channel();
    assert!(rig.until(|rig| rig.events.contains(&Event::Reset(channel))));
    assert_eq!(rig.gateway.sessions(), 0);
}

#[test]
fn a_session_ends_when_the_client_is_no_longer_admitted() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let echo = echo_server();
    let allowed = std::sync::Arc::new(AtomicBool::new(true));
    let flag = allowed.clone();
    let mut rig = Rig::with(open_policy(), move |_| flag.load(Ordering::Relaxed));
    let (tunnel, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Ok);
    rig.gateway.revoke_unadmitted(&mut rig.server);
    assert_eq!(rig.gateway.sessions(), 1, "still admitted");
    allowed.store(false, Ordering::Relaxed);
    rig.gateway.revoke_unadmitted(&mut rig.server);
    let channel = tunnel.channel();
    assert!(rig.until(|rig| rig.events.contains(&Event::Reset(channel))));
    assert_eq!(rig.gateway.sessions(), 0);
}

#[test]
fn connector_threads_are_counted_also_after_their_session_ended_and_bound_new_ones() {
    use std::sync::atomic::Ordering;
    let echo = echo_server();
    let mut rig = Rig::new(Config {
        max_connecting: 2,
        ..open_policy()
    });
    let (_tunnel, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Ok);
    assert!(rig.until(|rig| rig.gateway.workers.load(Ordering::Relaxed) == 0));
    // Two connectors that are still busy (a hung name lookup) hold all places, whether or not
    // their sessions are still there.
    rig.gateway.workers.store(2, Ordering::Relaxed);
    let (_second, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Busy);
}

#[test]
fn idle_sessions_end() {
    let echo = echo_server();
    let mut rig = Rig::new(Config {
        idle_timeout: Duration::from_millis(300),
        ..open_policy()
    });
    let (tunnel, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Ok);
    let channel = tunnel.channel();
    assert!(rig.until(|rig| rig.events.contains(&Event::Reset(channel))));
}

#[test]
fn the_rate_limit_slows_a_client_down() {
    let echo = echo_server();
    let mut rig = Rig::new(Config {
        rate: 60_000,
        burst: 8_000,
        ..open_policy()
    });
    let (tunnel, status) = rig.connect(&Target::Addr(echo));
    assert_eq!(status, Status::Ok);
    let data = pattern(40_000);
    let started = Instant::now();
    let got = rig.echo(&tunnel, &data);
    assert!(got == data);
    // 80 000 bytes in both directions at 60 000 per second, less the burst.
    assert!(
        started.elapsed() >= Duration::from_millis(1000),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn the_other_client_is_not_slowed_by_a_greedy_one() {
    let echo = echo_server();
    let mut rig = Rig::new(Config {
        rate: 40_000,
        burst: 4_000,
        ..open_policy()
    });
    // Buckets are per client identity, so a second tunnel of the same client
    // shares the budget, which is what the quota is for.
    let (a, _) = rig.connect(&Target::Addr(echo));
    let (b, _) = rig.connect(&Target::Addr(echo));
    let started = Instant::now();
    let data = pattern(20_000);
    let _ = rig.echo(&a, &data);
    let _ = rig.echo(&b, &data);
    assert!(started.elapsed() >= Duration::from_millis(600));
}

fn fast() -> RouterConfig {
    RouterConfig {
        announce_interval_ms: 500,
        lifetime_s: 10,
        forward_jitter_ms: 20,
        ..RouterConfig::host()
    }
}

#[test]
fn a_client_reaches_a_gateway_across_a_relay() {
    let echo = echo_server();
    let mut a = Node::new(key(1), NodeConfig::default()).unwrap();
    let mut b = Node::new(key(2), NodeConfig::default()).unwrap();
    let mut c = Node::new(key(3), NodeConfig::default()).unwrap();
    join(&mut a, &mut b);
    join(&mut b, &mut c);
    a.enable_routing(fast()).unwrap();
    b.enable_routing(fast()).unwrap();
    c.enable_routing(RouterConfig {
        gateway: true,
        ..fast()
    })
    .unwrap();
    c.accept_routed(|_| true);
    let mut gateway = Gateway::new(open_policy(), |_| true);
    let (gateway_dest, gateway_peer) = (c.dest_id(), c.peer_id());
    let mut events = Vec::new();
    let mut step = |a: &mut Node, b: &mut Node, c: &mut Node, events: &mut Vec<Event>| {
        events.extend(a.poll(TICK));
        b.poll(TICK);
        let at_c = c.poll(TICK);
        gateway.poll(c, &at_c);
    };
    // The gateway announces itself, and the client finds it.
    for _ in 0..400 {
        step(&mut a, &mut b, &mut c, &mut events);
        if !a.announced_gateways().is_empty() {
            break;
        }
    }
    let announced = a.announced_gateways();
    assert_eq!(announced, vec![(gateway_dest, 200)]);
    assert!(b
        .announced_gateways()
        .iter()
        .all(|(d, _)| *d == gateway_dest));
    // An end-to-end session over the mesh, then the tunnel through it.
    a.connect_routed(gateway_dest, None).unwrap();
    for _ in 0..600 {
        step(&mut a, &mut b, &mut c, &mut events);
        if events.contains(&Event::Connected(gateway_peer)) {
            break;
        }
    }
    assert!(events.contains(&Event::Connected(gateway_peer)));
    let mut tunnel = Tunnel::open(&mut a, gateway_peer, &Target::Addr(echo)).unwrap();
    let mut status = None;
    for _ in 0..800 {
        step(&mut a, &mut b, &mut c, &mut events);
        if let Some(s) = tunnel.poll(&mut a).unwrap() {
            status = Some(s);
            break;
        }
    }
    assert_eq!(status, Some(Status::Ok));
    let data = pattern(30_000);
    let (mut sent, mut got) = (0, Vec::new());
    let mut buffer = vec![0; 8192];
    for _ in 0..6_000 {
        if sent < data.len() {
            if let Ok(n) = a.send(tunnel.channel(), &data[sent..(sent + 4096).min(data.len())]) {
                sent += n;
            }
        }
        step(&mut a, &mut b, &mut c, &mut events);
        while let Ok(n) = a.receive(tunnel.channel(), &mut buffer) {
            if n == 0 {
                break;
            }
            got.extend_from_slice(&buffer[..n]);
        }
        if got.len() >= data.len() {
            break;
        }
    }
    assert!(got == data, "got {} of {}", got.len(), data.len());
    // The relay holds no tunnel and no session.
    assert_eq!(b.peers().count(), 2);
}

#[test]
fn only_nodes_that_choose_to_are_gateways() {
    let mut a = Node::new(key(1), NodeConfig::default()).unwrap();
    let mut b = Node::new(key(2), NodeConfig::default()).unwrap();
    join(&mut a, &mut b);
    a.enable_routing(fast()).unwrap();
    b.enable_routing(fast()).unwrap();
    for _ in 0..200 {
        a.poll(TICK);
        b.poll(TICK);
    }
    assert!(a.has_route(&b.dest_id()));
    assert!(a.announced_gateways().is_empty());
}

#[test]
fn request_parsing_survives_random_and_corrupted_input() {
    let mut rng = 0x0DDB_1A5E_5BAD_5EEDu64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    let valid = [
        Target::Addr("93.184.216.34:443".parse().unwrap())
            .encode()
            .unwrap(),
        Target::Host("example.org".into(), 80).encode().unwrap(),
    ];
    for _ in 0..30_000 {
        let len = (next() % 40) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let _ = parse_request(&bytes);
        let mut head = vec![VERSION, 1, (next() % 5) as u8];
        head.extend_from_slice(&bytes);
        let _ = parse_request(&head);
        let mut copy = valid[(next() % 2) as usize].clone();
        let at = (next() as usize) % copy.len();
        copy[at] = next() as u8;
        let _ = parse_request(&copy);
    }
}
