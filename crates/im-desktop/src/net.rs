//! Network glue of the daemon (clients/desktop section 7): listens for TCP and UDP
//! peers, connects to addresses the user gives, and remembers them to
//! connect again later. Nobody is refused here: the network is open
//! (architecture/principles), contacts only decide what the user sees.

use crate::model::{App, Note};
use im_app::{
    bridge::{Config as BridgeConfig, Dial, Expose},
    Event, Node, ServiceId,
};
use im_core::{
    address::{parse_host, Address},
    identity::PeerId,
};
use im_discovery::beacon::{self, Beacons};
use std::{
    fs, io,
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

pub const DEFAULT_PORT: u16 = 47474;
const CONF: &str = "net.conf";
const KNOWN: &str = "known.txt";
/// A dial blocks the loop until it ends, so beacon dials are short and rare:
/// one per 8 seconds, each at most a second, so forged beacons cannot hold the node.
const BEACON_DIAL_EVERY: Duration = Duration::from_secs(8);
const BEACON_DIAL_TIMEOUT: Duration = Duration::from_secs(1);
const BEACON_RETRY: Duration = Duration::from_secs(120);
/// The node with the higher nonce lets the other dial first, so two nodes that
/// start together do not block each other's handshake.
const BEACON_YIELD: Duration = Duration::from_secs(20);
/// Neighbours the node makes by itself from beacons; more come by hand or by the mesh.
const MAX_AUTO_PEERS: usize = 8;
const QUIET_AT: usize = 4;
const MAX_KNOWN: usize = 16;
const MTU: usize = 1200;
const MAX_UDP_SESSIONS: usize = 64;
const DIAL_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REDIAL_EVERY: Duration = Duration::from_secs(30);
const BRIDGE_REDIAL: Duration = Duration::from_secs(5);
const MAX_SERVICE_NAME: usize = 64;
const MAX_EXPOSED: usize = 4;

pub use im_simple::command::{Dialer, NoNet};

pub struct Net {
    dir: PathBuf,
    tcp: TcpListener,
    tcp_port: u16,
    udp_port: u16,
    known: Vec<String>,
    next_known: usize,
    last_redial: Instant,
    beacons: Option<Beacons>,
    /// Endpoint, last attempt, first heard, and whether this node dials first.
    heard: Vec<(SocketAddr, Instant, Instant, bool)>,
    last_beacon_dial: Instant,
    exposed: Vec<Expose>,
    dialed: Vec<(Dial, Instant)>,
}

fn read_conf(dir: &Path) -> (Option<u16>, Option<u16>) {
    let text = fs::read_to_string(dir.join(CONF)).unwrap_or_default();
    let get = |name: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
            .and_then(|v| v.trim().parse().ok())
    };
    (get("tcp"), get("udp"))
}

impl Net {
    /// Binds the listeners. The ports are chosen once (saved ones, then
    /// `preferred`, then any free port) and written to `net.conf`.
    pub fn start(
        dir: &Path,
        app: &mut App,
        host: IpAddr,
        preferred: Option<u16>,
    ) -> io::Result<Self> {
        Self::start_with(dir, app, host, preferred, beacon::Config::default())
    }

    /// Like `start`, with the beacon settings given (tests use their own port).
    pub fn start_with(
        dir: &Path,
        app: &mut App,
        host: IpAddr,
        preferred: Option<u16>,
        beacon: beacon::Config,
    ) -> io::Result<Self> {
        let (saved_tcp, saved_udp) = read_conf(dir);
        let bind_tcp = |port: u16| TcpListener::bind(SocketAddr::new(host, port));
        let bind_udp = |port: u16| UdpSocket::bind(SocketAddr::new(host, port));
        let tcp = [saved_tcp, preferred, Some(0)]
            .into_iter()
            .flatten()
            .find_map(|p| bind_tcp(p).ok())
            .ok_or_else(|| io::Error::other("no TCP port available"))?;
        let tcp_port = tcp.local_addr()?.port();
        let udp = [saved_udp, Some(tcp_port), Some(0)]
            .into_iter()
            .flatten()
            .find_map(|p| bind_udp(p).ok())
            .ok_or_else(|| io::Error::other("no UDP port available"))?;
        tcp.set_nonblocking(true)?;
        let udp_addr = app
            .easy_mut()
            .node_mut()
            .serve_udp(udp, MTU, MAX_UDP_SESSIONS, |_| true)
            .map_err(|e| io::Error::other(format!("{e:?}")))?;
        let udp_port = udp_addr.port();
        fs::write(dir.join(CONF), format!("tcp={tcp_port}\nudp={udp_port}\n"))?;
        let known = fs::read_to_string(dir.join(KNOWN))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(MAX_KNOWN)
            .map(str::to_owned)
            .collect();
        let mut nonce = [0u8; 4];
        getrandom::fill(&mut nonce).map_err(io::Error::other)?;
        // A taken beacon port (a second node on this host) only means no beacons here.
        let beacons = Beacons::start(beacon, beacon::RELAY, tcp_port, udp_port, nonce).ok();
        let net = Self {
            dir: dir.to_owned(),
            tcp,
            tcp_port,
            udp_port,
            known,
            next_known: 0,
            last_redial: Instant::now(),
            beacons,
            heard: Vec::new(),
            last_beacon_dial: Instant::now() - BEACON_DIAL_EVERY,
            exposed: Vec::new(),
            dialed: Vec::new(),
        };
        Ok(net)
    }

    pub fn ports(&self) -> (u16, u16) {
        (self.tcp_port, self.udp_port)
    }

    pub fn known(&self) -> &[String] {
        &self.known
    }

    /// Accepts waiting TCP peers and, when nobody is connected, tries the
    /// remembered addresses now and then.
    pub fn step(&mut self, app: &mut App) {
        // The handshake runs on this thread: a slow client delays the node
        // for at most HANDSHAKE_TIMEOUT, one connection per call.
        if let Ok((stream, _)) = self.tcp.accept() {
            let _ = stream.set_nonblocking(false);
            let _ = app
                .easy_mut()
                .node_mut()
                .accept_tcp(stream, |_| true, HANDSHAKE_TIMEOUT);
        }
        self.beacon_step(app);
        let alone = app.easy().node().peers().next().is_none();
        if alone && !self.known.is_empty() && self.last_redial.elapsed() >= REDIAL_EVERY {
            self.last_redial = Instant::now();
            let target = self.known[self.next_known % self.known.len()].clone();
            self.next_known += 1;
            let _ = dial(app, &target, None, HANDSHAKE_TIMEOUT);
        }
    }

    /// Sends and reads beacons, and connects to one neighbour that was heard
    /// while the node has few. The handshake finds out who it is; a beacon
    /// proves nothing.
    fn beacon_step(&mut self, app: &mut App) {
        let Some(beacons) = self.beacons.as_mut() else {
            return;
        };
        let now = Instant::now();
        let mine = beacons.nonce();
        let peers = app.easy().node().peers().count();
        beacons.set_quiet(peers >= QUIET_AT);
        beacons.set_caps(if app.easy().settings().relaying {
            beacon::RELAY
        } else {
            0
        });
        for heard in beacons.poll(now) {
            if let Some(endpoint) = heard.udp() {
                if self.heard.len() < 256 && !self.heard.iter().any(|h| h.0 == endpoint) {
                    self.heard
                        .push((endpoint, now - BEACON_RETRY, now, mine < heard.nonce));
                }
            }
        }
        if self.last_beacon_dial.elapsed() < BEACON_DIAL_EVERY || peers >= MAX_AUTO_PEERS {
            return;
        }
        // Only endpoints that are still in the list of beacons are tried.
        let live: Vec<SocketAddr> = beacons.heard().filter_map(|h| h.udp()).collect();
        self.heard.retain(|(endpoint, ..)| live.contains(endpoint));
        if let Some((endpoint, at, ..)) =
            self.heard.iter_mut().find(|(_, at, first, first_dial)| {
                at.elapsed() >= BEACON_RETRY && (*first_dial || first.elapsed() >= BEACON_YIELD)
            })
        {
            *at = now;
            self.last_beacon_dial = now;
            let target = format!("udp:{endpoint}");
            let _ = dial(app, &target, None, BEACON_DIAL_TIMEOUT);
        }
    }

    /// Moves the bytes of the bridges (`expose` and `dial`). Call it after
    /// every `App::tick` with the events it returned.
    pub fn bridge(&mut self, app: &mut App, events: &[Event]) {
        let node = app.easy_mut().node_mut();
        for expose in &mut self.exposed {
            expose.poll(node, events);
        }
        for (dial, tried) in &mut self.dialed {
            // A person who is not a direct peer is reached over the mesh.
            let peer = dial.peer();
            if !node.peers().any(|p| p == peer) && tried.elapsed() >= BRIDGE_REDIAL {
                *tried = Instant::now();
                let _ = node.connect_routed(Node::dest_of(&peer), Some(peer));
            }
            dial.poll(node, events);
        }
    }

    fn remember(&mut self, target: &str) {
        if self.known.iter().any(|k| k == target) {
            return;
        }
        self.known.insert(0, target.to_owned());
        self.known.truncate(MAX_KNOWN);
        let _ = fs::write(self.dir.join(KNOWN), self.known.join("\n") + "\n");
    }
}

impl Dialer for Net {
    fn nearby(&self, app: &App) -> Vec<String> {
        // Direct neighbours that are not contacts yet.
        let contacts: Vec<String> = app.home().contacts.into_iter().map(|c| c.address).collect();
        app.easy()
            .node()
            .peers()
            .map(|peer| crate::model::address_text(&Address::from_peer_id(&peer)))
            .filter(|address| !contacts.contains(address))
            .collect()
    }

    fn expose(&mut self, app: &mut App, name: &str, target: &str) -> Note {
        let bad = name.is_empty()
            || name.len() > MAX_SERVICE_NAME
            || name.contains(char::is_whitespace)
            || target.contains(char::is_whitespace);
        let Some(addr) = (!bad)
            .then(|| target.to_socket_addrs().ok()?.next())
            .flatten()
        else {
            return Note::failure("simple.bridge.failed");
        };
        // Only the own machine: this node is no proxy into the local network.
        let id = ServiceId::from_name(name);
        let known = self.exposed.iter().position(|e| e.service() == id);
        if !addr.ip().is_loopback() || (known.is_none() && self.exposed.len() >= MAX_EXPOSED) {
            return Note::failure("simple.bridge.failed");
        }
        let expose = Expose::new(name, addr, BridgeConfig::default(), |_| true);
        match known {
            Some(i) => self.exposed[i] = expose,
            None => self.exposed.push(expose),
        }
        let offered: Vec<ServiceId> = self.exposed.iter().map(Expose::service).collect();
        let node = app.easy_mut().node_mut();
        node.accept_routed(|_| true);
        let _ = node.offer_services(&offered);
        Note::success("simple.bridge.done")
    }

    fn dial(&mut self, app: &mut App, address: &str, name: &str, port: &str) -> Note {
        // A petname of a contact stands for the address they were saved with.
        let petname = app
            .home()
            .contacts
            .into_iter()
            .find(|row| !row.blocked && row.name == address.trim())
            .map(|row| row.address);
        let text = petname.as_deref().unwrap_or(address).trim().to_owned();
        let parsed = match parse_host(text.as_bytes()) {
            Ok(host) => Ok(host.address),
            Err(_) => Address::decode(text.as_bytes()),
        };
        let port: Option<u16> = port.parse().ok().filter(|p| *p != 0);
        let (Ok(peer), Some(port)) = (parsed.and_then(|a| a.to_peer_id()), port) else {
            return Note::failure("simple.bridge.failed");
        };
        if name.is_empty() || name.len() > MAX_SERVICE_NAME || self.dialed.len() >= MAX_EXPOSED {
            return Note::failure("simple.bridge.failed");
        }
        let bind = SocketAddr::from(([127, 0, 0, 1], port));
        match Dial::bind(bind, peer, name, BridgeConfig::default()) {
            Ok(dial) => {
                let _ = app
                    .easy_mut()
                    .node_mut()
                    .connect_routed(Node::dest_of(&peer), Some(peer));
                self.dialed.push((dial, Instant::now()));
                Note::success("simple.bridge.done")
            }
            Err(_) => Note::failure("simple.bridge.failed"),
        }
    }

    fn connect(&mut self, app: &mut App, target: &str) -> Note {
        match dial(app, target, None, HANDSHAKE_TIMEOUT) {
            Ok(()) => {
                self.remember(target);
                Note::success("simple.connect.done")
            }
            Err(()) => Note::failure("simple.error.connect"),
        }
    }
}

/// `host:port` connects over TCP, `udp:host:port` over UDP.
fn dial(
    app: &mut App,
    target: &str,
    expected: Option<PeerId>,
    timeout: Duration,
) -> Result<(), ()> {
    let (udp, text) = match target.strip_prefix("udp:") {
        Some(rest) => (true, rest),
        None => (false, target),
    };
    if text.len() > 255 || text.contains(char::is_whitespace) {
        return Err(());
    }
    let remote = text.to_socket_addrs().map_err(|_| ())?.next().ok_or(())?;
    let node = app.easy_mut().node_mut();
    if udp {
        let bind: SocketAddr = if remote.is_ipv4() {
            ([0, 0, 0, 0], 0).into()
        } else {
            ([0u16; 8], 0).into()
        };
        let socket = UdpSocket::bind(bind).map_err(|_| ())?;
        socket.connect(remote).map_err(|_| ())?;
        node.connect_udp(socket, expected, MTU, timeout)
            .map(|_| ())
            .map_err(|_| ())
    } else {
        let stream = TcpStream::connect_timeout(&remote, DIAL_TIMEOUT).map_err(|_| ())?;
        node.connect_tcp(stream, expected, timeout)
            .map(|_| ())
            .map_err(|_| ())
    }
}

#[cfg(test)]
mod tests;
