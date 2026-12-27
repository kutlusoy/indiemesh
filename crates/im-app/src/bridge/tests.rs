use super::*;
use crate::{
    gateway::tests::{closed_port, echo_server, join, key, pattern},
    Config as NodeConfig,
};
use std::net::Ipv4Addr;

const TICK: Duration = Duration::from_millis(3);

struct Rig {
    near: Node,
    far: Node,
    expose: Expose,
    dial: Dial,
}

impl Rig {
    fn new(target: SocketAddr, admit: impl Fn(PeerId) -> bool + Send + 'static) -> Self {
        let mut near = Node::new(key(1), NodeConfig::default()).unwrap();
        let mut far = Node::new(key(2), NodeConfig::default()).unwrap();
        join(&mut near, &mut far);
        let mut expose = Expose::new("test/echo/1", target, Config::default(), admit);
        expose.poll(&mut far, &[]);
        let dial = Dial::bind(
            (Ipv4Addr::LOCALHOST, 0).into(),
            far.peer_id(),
            "test/echo/1",
            Config::default(),
        )
        .unwrap();
        Self {
            near,
            far,
            expose,
            dial,
        }
    }

    fn step(&mut self) {
        let events = self.near.poll(TICK);
        self.dial.poll(&mut self.near, &events);
        let events = self.far.poll(TICK);
        self.expose.poll(&mut self.far, &events);
    }

    fn program(&self) -> TcpStream {
        let stream = TcpStream::connect(self.dial.local_addr().unwrap()).unwrap();
        stream.set_nonblocking(true).unwrap();
        stream
    }

    /// Writes `data` and reads until `want` bytes came back (or the end).
    fn exchange(&mut self, stream: &mut TcpStream, data: &[u8], want: usize) -> Vec<u8> {
        let (mut sent, mut got) = (0, Vec::new());
        let mut buf = [0; 8192];
        for _ in 0..20_000 {
            if sent < data.len() {
                if let Ok(n) = stream.write(&data[sent..]) {
                    sent += n;
                }
            }
            match stream.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(_) => {}
            }
            if got.len() >= want {
                break;
            }
            self.step();
        }
        got
    }
}

#[test]
fn a_local_program_reaches_a_remote_service_and_back() {
    let mut rig = Rig::new(echo_server(), |_| true);
    let mut program = rig.program();
    let data = pattern(300_000);
    let got = rig.exchange(&mut program, &data, data.len());
    assert_eq!(got.len(), data.len());
    assert!(got == data);
    assert_eq!(rig.expose.stats().accepted, 1);
    assert_eq!(rig.dial.stats().accepted, 1);
}

#[test]
fn several_connections_run_side_by_side_and_end_cleanly() {
    let mut rig = Rig::new(echo_server(), |_| true);
    let mut a = rig.program();
    let mut b = rig.program();
    assert_eq!(rig.exchange(&mut a, b"first", 5), b"first");
    assert_eq!(rig.exchange(&mut b, b"second", 6), b"second");
    assert_eq!(rig.expose.connections(), 2);
    drop(a);
    drop(b);
    for _ in 0..3000 {
        rig.step();
        if rig.expose.connections() == 0 && rig.dial.connections() == 0 {
            break;
        }
    }
    assert_eq!((rig.expose.connections(), rig.dial.connections()), (0, 0));
}

#[test]
fn an_unreachable_target_and_a_closed_door_end_the_connection() {
    let mut rig = Rig::new(closed_port(), |_| true);
    let mut program = rig.program();
    let got = rig.exchange(&mut program, b"hello", 1);
    assert!(got.is_empty());
    assert_eq!(rig.expose.stats().accepted, 0);
    assert!(rig.expose.stats().failed >= 1);

    let mut rig = Rig::new(echo_server(), |_| false);
    let mut program = rig.program();
    assert!(rig.exchange(&mut program, b"hello", 1).is_empty());
    assert_eq!(rig.expose.stats().refused, 1);
}

#[test]
fn the_local_port_must_be_loopback() {
    let peer = key(2).peer_id().unwrap();
    assert!(Dial::bind(
        (Ipv4Addr::UNSPECIFIED, 0).into(),
        peer,
        "x",
        Config::default()
    )
    .is_err());
}

#[test]
fn a_connection_ends_when_the_remote_is_no_longer_admitted_or_the_service_closes() {
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    };
    let allowed = Arc::new(AtomicBool::new(true));
    let flag = allowed.clone();
    let mut rig = Rig::new(echo_server(), move |_| flag.load(Ordering::Relaxed));
    let mut program = rig.program();
    assert_eq!(rig.exchange(&mut program, b"hi", 2), b"hi");
    rig.expose.revoke_unadmitted(&mut rig.far);
    assert_eq!(rig.expose.connections(), 1, "still admitted");
    allowed.store(false, Ordering::Relaxed);
    rig.expose.revoke_unadmitted(&mut rig.far);
    assert_eq!(rig.expose.connections(), 0);
    let mut program = rig.program();
    allowed.store(true, Ordering::Relaxed);
    assert_eq!(rig.exchange(&mut program, b"yo", 2), b"yo");
    rig.expose.close_all(&mut rig.far);
    assert_eq!(rig.expose.connections(), 0);
}
