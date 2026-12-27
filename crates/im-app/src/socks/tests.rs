use super::*;
use crate::gateway::{
    tests::{closed_port, echo_server, join, key, open_policy, pattern},
    Config as GatewayConfig, Gateway, Policy,
};
use crate::Config as NodeConfig;
use std::net::Ipv4Addr;

const TICK: Duration = Duration::from_millis(3);

struct Rig {
    client: Node,
    server: Node,
    gateway: Gateway,
    proxy: Proxy,
}

/// A program that speaks SOCKS5 to the proxy.
struct Program {
    stream: TcpStream,
    got: Vec<u8>,
    closed: bool,
}

impl Rig {
    fn new(config: GatewayConfig) -> Self {
        let mut client = Node::new(key(1), NodeConfig::default()).unwrap();
        let mut server = Node::new(key(2), NodeConfig::default()).unwrap();
        join(&mut client, &mut server);
        let mut gateway = Gateway::new(config, |_| true);
        gateway.poll(&mut server, &[]);
        let mut proxy = Proxy::bind((Ipv4Addr::LOCALHOST, 0).into(), Config::default()).unwrap();
        proxy.set_gateway(Some(server.peer_id()));
        Self {
            client,
            server,
            gateway,
            proxy,
        }
    }

    fn program(&self) -> Program {
        let stream = TcpStream::connect(self.proxy.local_addr().unwrap()).unwrap();
        stream.set_nonblocking(true).unwrap();
        Program {
            stream,
            got: Vec::new(),
            closed: false,
        }
    }

    fn step(&mut self, programs: &mut [&mut Program]) {
        let events = self.client.poll(TICK);
        self.proxy.poll(&mut self.client, &events);
        let events = self.server.poll(TICK);
        self.gateway.poll(&mut self.server, &events);
        for program in programs.iter_mut() {
            program.read();
        }
    }

    /// Steps until `program` holds `len` bytes in total.
    fn expect(&mut self, program: &mut Program, len: usize) -> bool {
        for _ in 0..3000 {
            if program.got.len() >= len {
                return true;
            }
            self.step(&mut [program]);
        }
        program.got.len() >= len
    }

    fn until_closed(&mut self, program: &mut Program) -> bool {
        for _ in 0..3000 {
            if program.closed {
                return true;
            }
            self.step(&mut [program]);
        }
        program.closed
    }
}

impl Program {
    fn read(&mut self) {
        let mut buf = [0; 8192];
        loop {
            match self.stream.read(&mut buf) {
                Ok(0) => {
                    self.closed = true;
                    return;
                }
                Ok(n) => self.got.extend_from_slice(&buf[..n]),
                Err(_) => return,
            }
        }
    }

    fn send(&mut self, bytes: &[u8]) {
        let mut sent = 0;
        while sent < bytes.len() {
            match self.stream.write(&bytes[sent..]) {
                Ok(n) => sent += n,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => thread_yield(),
                Err(e) => panic!("{e}"),
            }
        }
    }
}

fn thread_yield() {
    std::thread::sleep(Duration::from_millis(1));
}

fn connect_request(addr: SocketAddr) -> Vec<u8> {
    let mut out = vec![5, 1, 0];
    match addr {
        SocketAddr::V4(a) => {
            out.push(1);
            out.extend_from_slice(&a.ip().octets());
        }
        SocketAddr::V6(a) => {
            out.push(4);
            out.extend_from_slice(&a.ip().octets());
        }
    }
    out.extend_from_slice(&addr.port().to_be_bytes());
    out
}

fn domain_request(host: &str, port: u16) -> Vec<u8> {
    let mut out = vec![5, 1, 0, 3, host.len() as u8];
    out.extend_from_slice(host.as_bytes());
    out.extend_from_slice(&port.to_be_bytes());
    out
}

/// Greeting and request; returns the reply code of the request.
fn handshake(rig: &mut Rig, program: &mut Program, request: &[u8]) -> u8 {
    program.send(&[5, 1, 0]);
    assert!(rig.expect(program, 2));
    assert_eq!(&program.got[..2], &[5, 0]);
    program.send(request);
    assert!(rig.expect(program, 12));
    assert_eq!(program.got[2..4], [5, program.got[3]]);
    let code = program.got[3];
    program.got.drain(..12);
    code
}

#[test]
fn a_program_reaches_a_service_through_the_proxy() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    let mut program = rig.program();
    assert_eq!(handshake(&mut rig, &mut program, &connect_request(echo)), 0);
    program.send(b"through socks");
    assert!(rig.expect(&mut program, 13));
    assert_eq!(program.got, b"through socks");
    assert_eq!(rig.proxy.stats().connected, 1);
}

#[test]
fn host_names_go_to_the_gateway_to_be_resolved() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    let mut program = rig.program();
    let code = handshake(
        &mut rig,
        &mut program,
        &domain_request("localhost", echo.port()),
    );
    assert_eq!(code, 0);
    program.send(b"named");
    assert!(rig.expect(&mut program, 5));
    assert_eq!(program.got, b"named");
}

#[test]
fn a_large_transfer_arrives_intact_and_the_end_is_passed_on() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    let mut program = rig.program();
    assert_eq!(handshake(&mut rig, &mut program, &connect_request(echo)), 0);
    let data = pattern(300_000);
    let mut sent = 0;
    for _ in 0..20_000 {
        if sent < data.len() {
            let end = (sent + 16_384).min(data.len());
            if let Ok(n) = program.stream.write(&data[sent..end]) {
                sent += n;
            }
        }
        rig.step(&mut [&mut program]);
        if program.got.len() >= data.len() {
            break;
        }
    }
    assert!(program.got == data, "got {}", program.got.len());
    program.stream.shutdown(Shutdown::Write).unwrap();
    assert!(rig.until_closed(&mut program));
}

#[test]
fn gateway_answers_become_socks_replies() {
    let mut rig = Rig::new(GatewayConfig {
        policy: Policy {
            ports: vec![443],
            ..Policy::default()
        },
        ..GatewayConfig::default()
    });
    // Denied by the operator's policy.
    let mut program = rig.program();
    let code = handshake(&mut rig, &mut program, &domain_request("example.org", 25));
    assert_eq!(code, 2);
    assert!(rig.until_closed(&mut program));
    // Unreachable: a policy that allows the port but nothing answers.
    let mut rig = Rig::new(open_policy());
    let mut program = rig.program();
    assert_eq!(
        handshake(&mut rig, &mut program, &connect_request(closed_port())),
        4
    );
    assert!(rig.until_closed(&mut program));
    assert_eq!(rig.proxy.stats().failed, 1);
}

#[test]
fn unsupported_requests_are_refused_without_a_tunnel() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    // BIND and UDP ASSOCIATE.
    for command in [2u8, 3] {
        let mut program = rig.program();
        let mut request = connect_request(echo);
        request[1] = command;
        assert_eq!(handshake(&mut rig, &mut program, &request), 7);
        assert!(rig.until_closed(&mut program));
    }
    // An unknown address type.
    let mut program = rig.program();
    program.send(&[5, 1, 0]);
    assert!(rig.expect(&mut program, 2));
    program.send(&[5, 1, 0, 9, 0, 0]);
    assert!(rig.expect(&mut program, 12));
    assert_eq!(program.got[3], 8);
    assert_eq!(rig.gateway.stats().connected, 0);
}

#[test]
fn authentication_is_not_offered() {
    let mut rig = Rig::new(open_policy());
    let mut program = rig.program();
    // Username and password only.
    program.send(&[5, 1, 2]);
    assert!(rig.expect(&mut program, 2));
    assert_eq!(&program.got[..2], &[5, 0xFF]);
    assert!(rig.until_closed(&mut program));
}

#[test]
fn other_protocols_are_dropped() {
    let mut rig = Rig::new(open_policy());
    let mut program = rig.program();
    program.send(b"GET / HTTP/1.1\r\n\r\n");
    assert!(rig.until_closed(&mut program));
    assert!(program.got.is_empty());
    let mut program = rig.program();
    program.send(&[4, 1, 0, 80, 1, 2, 3, 4, 0]);
    assert!(rig.until_closed(&mut program));
}

#[test]
fn without_a_gateway_the_network_is_unreachable() {
    let mut rig = Rig::new(open_policy());
    rig.proxy.set_gateway(None);
    let mut program = rig.program();
    let code = handshake(&mut rig, &mut program, &connect_request(echo_server()));
    assert_eq!(code, 3);
}

#[test]
fn the_listener_stays_on_loopback_unless_told_otherwise() {
    let any = SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0));
    assert!(matches!(
        Proxy::bind(any, Config::default()),
        Err(BindError::NotLoopback)
    ));
    let config = Config {
        allow_remote: true,
        ..Config::default()
    };
    assert!(Proxy::bind(any, config).is_ok());
}

#[test]
fn the_connection_limit_and_the_setup_timeout_hold() {
    let mut rig = Rig::new(open_policy());
    rig.proxy.config.max_connections = 2;
    rig.proxy.config.setup_timeout = Duration::from_millis(400);
    let mut first = rig.program();
    let mut second = rig.program();
    let mut third = rig.program();
    rig.step(&mut [&mut first, &mut second, &mut third]);
    assert_eq!(rig.proxy.connections(), 2);
    assert!(rig.until_closed(&mut third));
    assert_eq!(rig.proxy.stats().refused, 1);
    // Silent connections are closed after the setup timeout.
    assert!(rig.until_closed(&mut first));
    assert!(rig.until_closed(&mut second));
    assert_eq!(rig.proxy.connections(), 0);
}

#[test]
fn a_client_that_disappears_ends_its_tunnel() {
    let echo = echo_server();
    let mut rig = Rig::new(open_policy());
    let mut program = rig.program();
    assert_eq!(handshake(&mut rig, &mut program, &connect_request(echo)), 0);
    drop(program);
    for _ in 0..600 {
        rig.step(&mut []);
        if rig.proxy.connections() == 0 && rig.gateway.sessions() == 0 {
            break;
        }
    }
    assert_eq!(rig.proxy.connections(), 0);
    assert_eq!(rig.gateway.sessions(), 0);
}

#[test]
fn socks_parsing_survives_random_and_corrupted_input() {
    let mut rng = 0xFEED_FACE_CAFE_BEEFu64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for _ in 0..30_000 {
        let len = (next() % 40) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
        let _ = parse_greeting(&bytes);
        let _ = parse_request(&bytes);
        let mut request = vec![5, (next() % 4) as u8, 0, (next() % 6) as u8];
        request.extend_from_slice(&bytes);
        let _ = parse_request(&request);
        let _ = parse_greeting(&request);
    }
}

#[test]
fn a_mesh_host_name_names_a_person_and_a_service() {
    let identity = im_core::identity::IdentityKey::from_seed(&[7; 32]).unwrap();
    let peer = identity.peer_id().unwrap();
    let host = im_app_host(&peer);
    let (found, service) = mesh_target(&format!("db--1.{host}"), &[]).unwrap();
    assert_eq!(found, peer);
    assert_eq!(service, ServiceId::from_name("db/1"));
    assert_eq!(
        mesh_target(&format!("mysql.{host}"), &[]).unwrap().1,
        ServiceId::from_name("mysql")
    );
    // No service, no address, a bad address, an empty name.
    assert!(mesh_target(&host, &[]).is_none());
    assert!(mesh_target("mysql.nobody.indie", &[]).is_none());
    assert!(mesh_target(&format!(".{host}"), &[]).is_none());
    assert!(mesh_target("example.com", &[]).is_none());
}

#[test]
fn a_petname_stands_in_for_the_address() {
    let id = |seed: u8| {
        im_core::identity::IdentityKey::from_seed(&[seed; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    };
    let (one, two) = (id(1), id(2));
    let names = [("Berit Ö", one), ("Ali", two), ("berit-ö", two)];
    let mut proxy = Proxy::bind("127.0.0.1:0".parse().unwrap(), Config::default()).unwrap();
    proxy.set_names(names);
    // The label two contacts share is left out for both.
    assert_eq!(proxy.names, vec![("ali".to_owned(), two)]);
    assert_eq!(
        mesh_target("mysql.ali.indie", &proxy.names),
        Some((two, ServiceId::from_name("mysql")))
    );
    assert!(mesh_target("mysql.berit.indie", &proxy.names).is_none());
    assert_eq!(host_label("  Berit  Ö!"), Some("berit".to_owned()));
    assert_eq!(host_label("a b/c"), Some("a-b-c".to_owned()));
    assert_eq!(host_label("!!!"), None);
    assert_eq!(host_label(&"x".repeat(64)), None);
}

fn im_app_host(peer: &PeerId) -> String {
    crate::easy::host_text(&im_core::address::Address::from_peer_id(peer))
}
