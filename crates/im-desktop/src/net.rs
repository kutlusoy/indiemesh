//! Network glue of the daemon (IM-Clients: desktop): listens for TCP and UDP
//! peers, connects to addresses the user gives, and remembers them to
//! connect again later. Nobody is refused here: the network is open
//! (IM-Architecture: principles), contacts only decide what the user sees.

use crate::{
    model::{App, Note},
    radio::{self, Radio},
    services::{Entry, Services},
};
use im_app::{
    book::{self, Book, Endpoint, Payload},
    bridge::{Config as BridgeConfig, Dial},
    gateway::{client::Client as GatewayClient, Config as GatewayConfig, Gateway},
    socks::{Config as SocksConfig, Proxy},
    Event, LinkKind, Node,
};
use im_core::{
    address::{parse_host, Address},
    identity::PeerId,
};
use im_discovery::beacon::{self, Beacons};
use im_simple::command::Service;
use std::{
    fs, io,
    net::{IpAddr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket},
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

pub const DEFAULT_PORT: u16 = 47474;
const CONF: &str = "net.conf";
const KNOWN: &str = "known.txt";
/// Addresses that were typed in and did not answer yet; each stays until it does.
const WAITING: &str = "waiting.txt";
/// The remembered addresses the owner switched off: kept, not dialled.
const PAUSED: &str = "paused.txt";
const MAX_WAITING: usize = 8;
const WAIT_EVERY: Duration = Duration::from_secs(20);
const SOCKS: &str = "socks";
const GATEWAY_OFFER: &str = "gateway-offer";
const DYNDNS: &str = "dyndns";
const PUBLIC_FILE: &str = "public";
/// How often the own public address is published and the ones heard are taken into the book.
const LRIP_EVERY: Duration = Duration::from_secs(30);
/// A name of a dynamic DNS service is looked up this often.
const RESOLVE_EVERY: Duration = Duration::from_secs(300);
/// Neighbours that must name the same address before the node takes it as its own.
const SEEN_AGREE: usize = 2;
/// A report about the own address counts this long.
const SEEN_FRESH: Duration = Duration::from_secs(600);
const SEEN_KEPT: usize = 32;
/// A neighbour's port is tested at most this often; answers and reports count this long.
const PROBE_EVERY: Duration = Duration::from_secs(600);
const REPORT_FRESH: Duration = Duration::from_secs(1_800);
const PROBE_WAIT: Duration = Duration::from_secs(2);
const PROBES_AT_ONCE: usize = 4;
const BOOK_FILE: &str = "book.txt";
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
/// Radios that find neighbours at once: a USB dongle, BLE, and room for one more.
const MAX_RADIOS: usize = 3;
/// Connections of a platform carrier (BLE) at once.
const MAX_CONNECTIONS: usize = 8;
const DIRECT_HANDSHAKE: Duration = Duration::from_secs(4);
const QUIET_AT: usize = 4;
/// With fewer neighbours than this the node dials from its address book.
const WANT_PEERS: usize = 4;
/// Long links to network prefixes without a neighbour: at most this many, the
/// oldest is replaced by a new one every ten minutes, so clusters merge and
/// partitions heal.
const FAR_LINKS: usize = 2;
const FAR_ROTATE: Duration = Duration::from_secs(600);
const BOOK_DIAL_EVERY: Duration = Duration::from_secs(10);
const BOOK_DIAL_TIMEOUT: Duration = Duration::from_secs(1);
/// The book goes to every neighbour this often, or sooner (but not within
/// the gap) when an endpoint was verified that the neighbours do not know.
const BOOK_SHARE_EVERY: Duration = Duration::from_secs(180);
const BOOK_GAP: Duration = Duration::from_secs(5);
const MAX_KNOWN: usize = 16;
const MTU: usize = 1200;
const MAX_UDP_SESSIONS: usize = 64;
const DIAL_TIMEOUT: Duration = Duration::from_secs(3);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const REDIAL_EVERY: Duration = Duration::from_secs(30);
const BRIDGE_REDIAL: Duration = Duration::from_secs(5);
/// A contact that has a route but no session is asked for one this often.
const CONTACT_ROUTE_EVERY: Duration = Duration::from_secs(60);
/// The first call comes this long after the route was seen.
const CONTACT_ROUTE_FIRST: Duration = Duration::from_secs(10);
/// The contact with the higher identifier waits this long for the other side to ask first.
const CONTACT_ROUTE_YIELD: Duration = Duration::from_secs(30);
/// Sessions over the mesh asked for in one turn, and kept in the list.
const CONTACT_ROUTES_PER_STEP: usize = 2;
const CONTACT_ROUTES_KEPT: usize = 64;
const MAX_SERVICE_NAME: usize = 64;
const MAX_EXPOSED: usize = 4;

pub use im_simple::command::{Dialer, NoNet};

/// The start of a peer's address, enough to tell them apart in the log.
fn short(peer: &im_core::identity::PeerId) -> String {
    im_app::easy::host_text(&im_core::address::Address::from_peer_id(peer))
        .chars()
        .take(10)
        .collect()
}

pub struct Net {
    dir: PathBuf,
    updates: crate::update::Updates,
    /// The last things that happened, for the expert page (`log`).
    log: std::collections::VecDeque<String>,
    tcp: TcpListener,
    tcp_port: u16,
    udp_port: u16,
    known: Vec<String>,
    next_known: usize,
    waiting: Vec<String>,
    paused: Vec<String>,
    next_wait: usize,
    last_wait: Instant,
    last_redial: Instant,
    last_lrip: Instant,
    lrip_every: Duration,
    /// What each part of the public text resolved to last (names only), by position.
    resolved: Vec<Option<Endpoint>>,
    resolving: Option<mpsc::Receiver<Vec<Option<Endpoint>>>>,
    resolved_at: Option<Instant>,
    /// What neighbours on the internet said they see this node at, and when.
    seen: Vec<(PeerId, IpAddr, Instant)>,
    /// Connection tests of neighbours' ports in progress, finished, and what neighbours reported
    /// about this node's own port.
    probing: Vec<(PeerId, mpsc::Receiver<bool>)>,
    probed: Vec<(PeerId, Instant)>,
    probe_done: Vec<(PeerId, bool, Instant)>,
    reports: Vec<(PeerId, bool, Instant)>,
    /// Who answered at an endpoint last time, so a contact with a shared secret is dialled under it.
    answered: Vec<(String, PeerId)>,
    beacons: Option<Beacons>,
    /// The radios that find neighbours: the first is the USB dongle, more can be added (BLE).
    radios: Vec<Radio>,
    /// Endpoint, last attempt, first heard, and whether this node dials first.
    heard: Vec<(SocketAddr, Instant, Instant, bool)>,
    /// Contacts reached over the mesh: when a session was last asked for, and when a route to the
    /// contact was first seen without a session.
    contact_routes: Vec<(PeerId, Instant, Instant)>,
    last_beacon_dial: Instant,
    services: Services,
    socks: Option<Proxy>,
    /// Picks the gateway that the proxy sends other host names to.
    gateways: GatewayClient,
    /// Serves the internet to contacts while on (off unless the user turned it on).
    offer: Option<(Gateway, Arc<Mutex<Vec<PeerId>>>)>,
    gateway_faults: u64,
    clock: Instant,
    socks_port: u16,
    dialed: Vec<(Dial, Instant)>,
    book: Book,
    /// When each neighbour was last sent the book, and last sent one.
    sent_book: Vec<(PeerId, Instant)>,
    heard_book: Vec<(PeerId, Instant)>,
    last_book_dial: Instant,
    book_dial_every: Duration,
    book_wait: Duration,
    far: Vec<(PeerId, Instant)>,
    last_far: Instant,
    far_rotate: Duration,
    book_gap: Duration,
    book_news: bool,
    /// The listening endpoints each neighbour named.
    advertised: Vec<(PeerId, [SocketAddr; 2])>,
}

fn read_text(dir: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(dir.join(CONF)).unwrap_or_default();
    text.lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
}

fn read_conf(dir: &Path) -> (Option<u16>, Option<u16>) {
    let get = |name: &str| read_text(dir, name).and_then(|v| v.parse().ok());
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
        // The open mesh admits anybody as a neighbour, over several hops too; what a session may
        // do is decided by the contact rules, not by how it arrived.
        app.easy_mut().node_mut().accept_routed(|_| true);
        fs::write(dir.join(CONF), format!("tcp={tcp_port}\nudp={udp_port}\n"))?;
        let known = fs::read_to_string(dir.join(KNOWN))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(MAX_KNOWN)
            .map(str::to_owned)
            .collect();
        let waiting = fs::read_to_string(dir.join(WAITING))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(MAX_WAITING)
            .map(str::to_owned)
            .collect();
        let paused = fs::read_to_string(dir.join(PAUSED))
            .unwrap_or_default()
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .take(MAX_KNOWN + MAX_WAITING)
            .map(str::to_owned)
            .collect();
        let want_radio = read_text(dir, "radio");
        let mut nonce = [0u8; 4];
        getrandom::fill(&mut nonce).map_err(io::Error::other)?;
        // A taken beacon port (a second node on this host) only means no beacons here.
        let beacons = Beacons::start(beacon, beacon::RELAY, tcp_port, udp_port, nonce).ok();
        let net = Self {
            dir: dir.to_owned(),
            updates: crate::update::Updates::new(dir),
            log: std::collections::VecDeque::new(),
            tcp,
            tcp_port,
            udp_port,
            known,
            next_known: 0,
            waiting,
            paused,
            next_wait: 0,
            last_wait: Instant::now(),
            last_redial: Instant::now(),
            last_lrip: Instant::now() - LRIP_EVERY,
            lrip_every: LRIP_EVERY,
            resolved: Vec::new(),
            resolving: None,
            resolved_at: None,
            seen: Vec::new(),
            probing: Vec::new(),
            probed: Vec::new(),
            probe_done: Vec::new(),
            reports: Vec::new(),
            answered: Vec::new(),
            beacons,
            radios: vec![Radio::new(Box::new(move || {
                radio::find(want_radio.as_deref())
            }))],
            heard: Vec::new(),
            contact_routes: Vec::new(),
            last_beacon_dial: Instant::now() - BEACON_DIAL_EVERY,
            services: Services::load(dir),
            socks: None,
            gateways: GatewayClient::new(),
            offer: None,
            gateway_faults: 0,
            clock: Instant::now(),
            socks_port: 0,
            dialed: Vec::new(),
            book: Book::default(),
            sent_book: Vec::new(),
            heard_book: Vec::new(),
            last_book_dial: Instant::now() - BOOK_DIAL_EVERY,
            book_dial_every: BOOK_DIAL_EVERY,
            book_wait: BOOK_DIAL_EVERY,
            far: Vec::new(),
            last_far: Instant::now(),
            far_rotate: FAR_ROTATE,
            book_gap: BOOK_GAP,
            book_news: false,
            advertised: Vec::new(),
        };
        let mut net = net;
        net.load_book();
        if read_text(dir, GATEWAY_OFFER).is_some_and(|t| t.trim() == "1") {
            net.start_offer(app, true);
        }
        if let Some(port) = read_text(dir, SOCKS).and_then(|t| t.trim().parse::<u16>().ok()) {
            let _ = net.bind_socks(port);
        }
        Ok(net)
    }

    /// Keeps the owner secret of relay updates in a store the host gives (Android: sealed under
    /// the key of the Keystore).
    pub fn use_secret_vault(&mut self, vault: Box<dyn im_simple::vault::Vault + Send>) {
        self.updates.use_vault(vault);
    }

    pub fn ports(&self) -> (u16, u16) {
        (self.tcp_port, self.udp_port)
    }

    /// Looks at the trial of a program that an update installed (`Updates::trial_at_start`).
    pub fn trial_at_start(&mut self) -> bool {
        self.updates.trial_at_start()
    }

    /// An update replaced the program: the process has to start again.
    pub fn take_restart(&mut self) -> bool {
        self.updates.take_restart()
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
        self.contact_route_step(app);
        self.beacon_step(app);
        self.radio_step(app);
        self.book_step(app);
        self.lrip_step(app);
        let alone = app.easy().node().peers().next().is_none();
        let active = |list: &[String]| -> Vec<String> {
            list.iter()
                .filter(|t| !self.paused.contains(t))
                .cloned()
                .collect()
        };
        let (known, waiting) = (active(&self.known), active(&self.waiting));
        if alone && !known.is_empty() && self.last_redial.elapsed() >= REDIAL_EVERY {
            self.last_redial = Instant::now();
            let target = known[self.next_known % known.len()].clone();
            self.next_known += 1;
            let _ = self.dial_endpoint(app, &target, HANDSHAKE_TIMEOUT);
        }
        if !waiting.is_empty() && self.last_wait.elapsed() >= WAIT_EVERY {
            self.last_wait = Instant::now();
            let target = waiting[self.next_wait % waiting.len()].clone();
            self.next_wait += 1;
            if self.dial_endpoint(app, &target, HANDSHAKE_TIMEOUT).is_ok() {
                self.reached(&target);
            }
        }
        app.save_secrets();
    }

    /// A typed-in address answered: it is remembered and leaves the waiting list.
    fn reached(&mut self, target: &str) {
        self.note_log(format!("connected to {target}"));
        self.remember(target);
        if let Some(endpoint) = endpoint_of(target) {
            self.verified(endpoint, Instant::now());
        }
        if self.waiting.iter().any(|w| w == target) {
            self.waiting.retain(|w| w != target);
            self.save_waiting();
        }
    }

    fn save_paused(&self) {
        let _ = fs::write(self.dir.join(PAUSED), self.paused.join("\n") + "\n");
    }

    fn save_waiting(&self) {
        let _ = fs::write(self.dir.join(WAITING), self.waiting.join("\n") + "\n");
    }

    /// Replaces the way a dongle is found (tests).
    pub fn set_radio_finder(&mut self, find: Box<dyn FnMut() -> Option<radio::Port> + Send>) {
        self.radios[0] = Radio::new(find);
    }

    /// Adds a radio next to the others (a BLE adapter of the platform); links of different
    /// radios to different neighbours work at the same time, and a neighbour that has a worse
    /// link than `kind` is taken over by this one once it is up and authenticated.
    pub fn add_radio_finder(
        &mut self,
        kind: LinkKind,
        mut find: Box<dyn FnMut() -> Option<radio::Port> + Send>,
    ) {
        if self.radios.iter().filter(|r| !r.is_connection()).count() < MAX_RADIOS {
            // A small frame (BLE with the default ATT payload) is cut into pieces.
            let find = Box::new(move || find().map(im_radio::split::wrap));
            self.radios.push(Radio::new(find).of_kind(kind));
        }
    }

    /// Takes a connection of a carrier that the platform runs (a BLE GATT connection) as one more
    /// radio. The node and the neighbour exchange beacons over it, then the handshake binds the
    /// link to the neighbour that answered. `false` when too many connections are open.
    pub fn attach_connection(&mut self, kind: LinkKind, port: radio::Port) -> bool {
        let open = self.radios.iter().filter(|r| r.is_connection()).count();
        if open >= MAX_CONNECTIONS {
            return false;
        }
        self.radios
            .push(Radio::connection(im_radio::split::wrap(port), kind));
        true
    }

    /// Takes a stream of a direct IP carrier (Wi-Fi Aware) that the platform made on its own
    /// network. The handshake runs here; the neighbour is whoever answers, as for any dial.
    pub fn attach_direct(
        &mut self,
        app: &mut App,
        stream: std::net::TcpStream,
        initiator: bool,
    ) -> Result<PeerId, im_app::Error> {
        let node = app.easy_mut().node_mut();
        if initiator {
            node.connect_direct(stream, None, DIRECT_HANDSHAKE)
        } else {
            node.accept_direct(stream, |_| true, DIRECT_HANDSHAKE)
        }
    }

    /// A contact that is not connected but has a route is asked for a session over the mesh, so
    /// that it shows as online and chats reach it. The side with the lower identifier asks first,
    /// the other one after a pause, so two calls do not cross.
    fn contact_route_step(&mut self, app: &mut App) {
        let known = app.easy().known_peers();
        let node = app.easy_mut().node_mut();
        let me = node.peer_id();
        let connected: Vec<PeerId> = node.peers().collect();
        self.contact_routes
            .retain(|(p, ..)| known.contains(p) && !connected.contains(p));
        let mut asked = 0;
        for peer in known {
            if connected.contains(&peer) || !node.has_route(&Node::dest_of(&peer)) {
                self.contact_routes
                    .retain(|(p, ..)| *p != peer || connected.contains(p));
                continue;
            }
            let now = Instant::now();
            let Some(entry) = self.contact_routes.iter_mut().find(|(p, ..)| *p == peer) else {
                if self.contact_routes.len() < CONTACT_ROUTES_KEPT {
                    // A route that just appeared is asked for after a few seconds.
                    self.contact_routes.push((
                        peer,
                        now - CONTACT_ROUTE_EVERY + CONTACT_ROUTE_FIRST,
                        now,
                    ));
                }
                continue;
            };
            let waited = entry.2.elapsed() >= CONTACT_ROUTE_YIELD;
            if asked >= CONTACT_ROUTES_PER_STEP
                || entry.1.elapsed() < CONTACT_ROUTE_EVERY
                || !(me.as_bytes() < peer.as_bytes() || waited)
            {
                continue;
            }
            entry.1 = now;
            asked += 1;
            let _ = node.connect_routed(Node::dest_of(&peer), Some(peer));
        }
    }

    /// Announces this node on the radio and opens a link to a node heard there.
    fn radio_step(&mut self, app: &mut App) {
        self.radios.retain(|r| !r.spent());
        let node = app.easy_mut().node_mut();
        let me = node.peer_id();
        let kinds: Vec<(PeerId, LinkKind)> = node
            .peers()
            .filter_map(|p| node.link_kind(p).map(|k| (p, k)))
            .collect();
        for radio in &mut self.radios {
            let rank = radio.rank();
            let action = radio.step(me, |p| {
                kinds.iter().any(|(q, k)| *q == p && k.rank() <= rank)
            });
            let (result, peer) = match action {
                None => continue,
                Some(radio::Action::Connect(port, peer)) => {
                    (node.connect_radio(port, peer, radio::HANDSHAKE), peer)
                }
                Some(radio::Action::Accept(port, peer)) => {
                    (node.accept_radio(port, peer, radio::HANDSHAKE), peer)
                }
            };
            if result.is_err() {
                radio.failed(peer);
            }
        }
    }

    /// Faster timing of long range discovery, for tests.
    pub fn set_lrip_every(&mut self, every: Duration) {
        self.lrip_every = every;
    }

    /// Faster book timing, for tests.
    pub fn set_book_timing(&mut self, dial_every: Duration, gap: Duration) {
        self.book_dial_every = dial_every;
        self.book_wait = dial_every;
        self.far_rotate = dial_every * 4;
        self.book.set_retry(dial_every * 3);
        self.book_gap = gap;
    }

    /// Endpoints in the address book (for tests and the status line).
    pub fn book_len(&self) -> usize {
        self.book.len()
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
        let mut caps = if app.easy().settings().relaying {
            beacon::RELAY
        } else {
            0
        };
        if self.services.any_live() {
            caps |= beacon::SERVICES;
        }
        if self.offer.is_some() {
            caps |= beacon::GATEWAY;
        }
        beacons.set_caps(caps);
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
        let relays: Vec<SocketAddr> = beacons
            .heard()
            .filter(|h| h.caps & beacon::RELAY != 0)
            .filter_map(|h| h.udp())
            .collect();
        self.heard.retain(|(endpoint, ..)| live.contains(endpoint));
        if let Some((endpoint, at, ..)) = self
            .heard
            .iter_mut()
            .filter(|(_, at, first, first_dial)| {
                at.elapsed() >= BEACON_RETRY && (*first_dial || first.elapsed() >= BEACON_YIELD)
            })
            .min_by_key(|(endpoint, ..)| !relays.contains(endpoint))
        {
            *at = now;
            let addr = *endpoint;
            self.last_beacon_dial = now;
            if self
                .dial_endpoint(app, &format!("udp:{addr}"), BEACON_DIAL_TIMEOUT)
                .is_ok()
            {
                self.verified(Endpoint { addr, udp: true }, now);
            }
        }
    }

    /// The text of the public address this node lists in its service record, empty when none.
    pub fn public_text(&self) -> String {
        fs::read_to_string(self.dir.join(PUBLIC_FILE))
            .map(|t| t.trim().to_owned())
            .unwrap_or_default()
    }

    /// The address as it can be listed now: a fixed public IPv4 address as typed, a name as it
    /// resolved last (the name of a dynamic DNS service follows the changing address).
    pub fn public_endpoint(&self) -> Option<Endpoint> {
        self.public_endpoints().first().copied()
    }

    /// All addresses that can be listed now, without repeats, one for each part of the text.
    pub fn public_endpoints(&self) -> Vec<Endpoint> {
        let mut out = Vec::new();
        for (i, part) in public_parts(&self.public_text()).iter().enumerate() {
            let found = match parse_public(part) {
                Some(Public::Fixed(endpoint)) => Some(endpoint),
                Some(Public::Name(..)) => self.resolved.get(i).copied().flatten(),
                Some(Public::Auto) => self.auto_endpoint(),
                None => None,
            };
            if let Some(endpoint) = found {
                if !out.contains(&endpoint) {
                    out.push(endpoint);
                }
            }
        }
        out
    }

    /// Whether the listening port of this node can be reached from the internet, as the
    /// neighbours on public addresses found when they tried it: open when one of them got
    /// through, closed when at least `SEEN_AGREE` different ones did not and none did.
    pub fn port_state(&self) -> PortState {
        let fresh = || {
            self.reports
                .iter()
                .filter(|(_, _, at)| at.elapsed() < REPORT_FRESH)
        };
        if fresh().any(|(_, open, _)| *open) {
            PortState::Open
        } else if fresh().count() >= SEEN_AGREE {
            PortState::Closed
        } else {
            PortState::Unknown
        }
    }

    /// Tries a plain connection to the port a neighbour named, at the address the link comes
    /// from, and keeps the answer to tell the neighbour in the next exchange. Only the address
    /// of the link is tried, never one the neighbour names, so this cannot aim at a third party.
    fn probe_port(&mut self, peer: PeerId, addr: SocketAddr, now: Instant) {
        if addr.port() == 0
            || self.probing.len() >= PROBES_AT_ONCE
            || self.probing.iter().any(|(p, _)| *p == peer)
            || self
                .probed
                .iter()
                .any(|(p, at)| *p == peer && now.duration_since(*at) < PROBE_EVERY)
        {
            return;
        }
        self.probed.retain(|(p, _)| *p != peer);
        self.probed.push((peer, now));
        if self.probed.len() > SEEN_KEPT {
            self.probed.remove(0);
        }
        let (tx, rx) = mpsc::channel();
        self.probing.push((peer, rx));
        thread::spawn(move || {
            let _ = tx.send(probe_open(addr));
        });
    }

    /// The own public address as neighbours on the internet report it: the address that at
    /// least `SEEN_AGREE` different ones named lately, with the listening port. A single report
    /// is not enough, so one neighbour cannot name an address for this node.
    pub fn auto_address(&self) -> Option<IpAddr> {
        let mut best: Option<(IpAddr, usize)> = None;
        for (_, ip, _) in self
            .seen
            .iter()
            .filter(|(_, _, at)| at.elapsed() < SEEN_FRESH)
        {
            let n = self
                .seen
                .iter()
                .filter(|(_, other, t)| other == ip && t.elapsed() < SEEN_FRESH)
                .count();
            if n >= SEEN_AGREE && best.is_none_or(|(_, m)| n > m) {
                best = Some((*ip, n));
            }
        }
        best.map(|(ip, _)| ip)
    }

    fn auto_endpoint(&self) -> Option<Endpoint> {
        let ip = self.auto_address()?;
        im_app::lrip::encode(Endpoint {
            addr: SocketAddr::new(ip, self.tcp_port),
            udp: false,
        })
        .map(|_| Endpoint {
            addr: SocketAddr::new(ip, self.tcp_port),
            udp: false,
        })
    }

    /// Sets the public address that others can dial, which is then listed in the service
    /// record and reaches far nodes over radio: `ip:port` (TCP unless `udp:` leads), or a name
    /// such as one of a dynamic DNS service, `name.example.org` or `name.example.org:47474`,
    /// that is looked up every few minutes. `auto` takes the address that neighbours on the internet report. Empty withdraws it. Up to `MAX_PUBLIC` of them may be
    /// given, separated by blanks or commas (the record lists two of them). False when
    /// the text is none of these.
    pub fn set_public_endpoint(&mut self, text: &str) -> bool {
        let parts = public_parts(text);
        let text = parts.join(" ");
        self.resolved = Vec::new();
        self.resolving = None;
        self.resolved_at = None;
        self.last_lrip = Instant::now() - self.lrip_every;
        if text.is_empty() {
            let _ = fs::remove_file(self.dir.join(PUBLIC_FILE));
            return true;
        }
        parts.len() <= MAX_PUBLIC
            && parts.iter().all(|p| parse_public(p).is_some())
            && fs::write(self.dir.join(PUBLIC_FILE), format!("{text}\n")).is_ok()
    }

    /// Long range discovery (IM-Routing: endpoints on the air): lists the own public address
    /// in the service record and takes the addresses that far nodes listed into the book,
    /// where they are dialed like any hint.
    fn lrip_step(&mut self, app: &mut App) {
        let mut finished = Vec::new();
        self.probing.retain(|(peer, rx)| match rx.try_recv() {
            Ok(open) => {
                finished.push((*peer, open));
                false
            }
            Err(mpsc::TryRecvError::Empty) => true,
            Err(mpsc::TryRecvError::Disconnected) => false,
        });
        for (peer, open) in finished {
            self.probe_done.retain(|(p, _, _)| *p != peer);
            self.probe_done.push((peer, open, Instant::now()));
        }
        // An answer older than its use is no use; the list is bounded like the others.
        self.probe_done
            .retain(|(_, _, at)| at.elapsed() < PROBE_EVERY);
        let excess = self.probe_done.len().saturating_sub(SEEN_KEPT);
        self.probe_done.drain(..excess);
        if let Some(rx) = &self.resolving {
            match rx.try_recv() {
                Ok(found) => {
                    self.resolved = found;
                    self.resolving = None;
                    self.last_lrip = Instant::now() - self.lrip_every;
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.resolving = None,
            }
        }
        if self.last_lrip.elapsed() < self.lrip_every {
            return;
        }
        self.last_lrip = Instant::now();
        let names: Vec<Option<(String, u16)>> = public_parts(&self.public_text())
            .iter()
            .map(|p| match parse_public(p) {
                Some(Public::Name(host, port)) => Some((host, port)),
                _ => None,
            })
            .collect();
        if names.iter().any(Option::is_some) {
            let due = self
                .resolved_at
                .is_none_or(|t| t.elapsed() >= RESOLVE_EVERY);
            if due && self.resolving.is_none() {
                self.resolved_at = Some(Instant::now());
                let (tx, rx) = mpsc::channel();
                self.resolving = Some(rx);
                thread::spawn(move || {
                    let found = names
                        .iter()
                        .map(|name| {
                            let (host, port) = name.as_ref()?;
                            let addr = (host.as_str(), *port).to_socket_addrs().ok().and_then(
                                |mut it| it.find(|a| a.is_ipv4() && book::is_public(a.ip())),
                            )?;
                            Some(Endpoint { addr, udp: false })
                        })
                        .collect();
                    let _ = tx.send(found);
                });
            }
        }
        // An address that neighbours found closed is not worth a place in the record.
        let public = if self.port_state() == PortState::Closed {
            Vec::new()
        } else {
            self.public_endpoints()
        };
        let node = app.easy_mut().node_mut();
        let _ = node.offer_endpoints(&public);
        let me = node.peer_id();
        let now = Instant::now();
        let mut learned = false;
        for (peer, endpoint) in node.heard_endpoints() {
            if peer != me {
                learned |= self.book.learn_owned(peer, endpoint, false, now);
            }
        }
        self.book_news |= learned;
    }

    /// Shares the address book with neighbours and, with few neighbours,
    /// dials one endpoint from it (IM-Routing: address book).
    fn book_step(&mut self, app: &mut App) {
        let now = Instant::now();
        let node = app.easy_mut().node_mut();
        let peers: Vec<PeerId> = node.peers().collect();
        self.sent_book.retain(|(p, _)| peers.contains(p));
        self.heard_book.retain(|(p, _)| peers.contains(p));
        self.advertised.retain(|(p, _)| peers.contains(p));
        let news = std::mem::take(&mut self.book_news);
        for peer in &peers {
            let due = self
                .sent_book
                .iter()
                .find(|(p, _)| p == peer)
                .is_none_or(|(_, at)| {
                    let age = now.duration_since(*at);
                    age >= BOOK_SHARE_EVERY || (news && age >= self.book_gap)
                });
            let Some(remote) = node.remote(*peer) else {
                continue;
            };
            if !due {
                continue;
            }
            let payload = Payload {
                tcp_port: self.tcp_port,
                udp_port: self.udp_port,
                entries: self.book.share(!book::is_public(remote.ip()), now),
                seen: book::is_public(remote.ip()).then_some(remote.ip()),
                reach: self
                    .probe_done
                    .iter()
                    .find(|(p, _, at)| p == peer && at.elapsed() < PROBE_EVERY)
                    .map(|(_, open, _)| *open),
            };
            // Datagram-only links refuse it; that is fine.
            let limit = node.peers_limit(*peer).unwrap_or(usize::MAX);
            let _ = node.send_peers(*peer, &payload.encode_within(limit));
            match self.sent_book.iter_mut().find(|(p, _)| p == peer) {
                Some(entry) => entry.1 = now,
                None => self.sent_book.push((*peer, now)),
            }
        }
        self.far.retain(|(p, _)| peers.contains(p));
        let want = peers.len() < WANT_PEERS;
        let rotate =
            !want && peers.len() < MAX_AUTO_PEERS && self.last_far.elapsed() >= self.far_rotate;
        if !(want || rotate) || self.last_book_dial.elapsed() < self.book_wait {
            return;
        }
        let mut connected: Vec<SocketAddr> = peers.iter().filter_map(|p| node.remote(*p)).collect();
        connected.extend(self.advertised.iter().flat_map(|(_, a)| *a));
        let Some((endpoint, owner)) = self.book.next_target(&connected, now, !want) else {
            return;
        };
        self.last_book_dial = now;
        if rotate {
            self.last_far = now;
        }
        // Jitter: two nodes that dial each other at the same moment block each
        // other's handshake, so their next tries must not stay in step.
        let mut byte = [0u8; 1];
        let _ = getrandom::fill(&mut byte);
        self.book_wait = self.book_dial_every + self.book_dial_every * u32::from(byte[0]) / 256;
        // An endpoint that an identity announced is dialled for that identity and counts as
        // verified only if it answers; any other answer is a failure of this hint.
        let dialled = match owner {
            Some(owner) => {
                dial(app, &endpoint.text(), Some(owner), BOOK_DIAL_TIMEOUT).map(|_| owner)
            }
            None => self.dial_endpoint(app, &endpoint.text(), BOOK_DIAL_TIMEOUT),
        };
        match dialled {
            Ok(peer) => {
                self.verified_for(endpoint, owner, now);
                if rotate {
                    self.far.push((peer, now));
                    while self.far.len() > FAR_LINKS {
                        let (old, _) = self.far.remove(0);
                        let _ = app.easy_mut().node_mut().close_peer(old);
                    }
                }
            }
            Err(()) => self.book.mark_fail_for(endpoint, owner, now),
        }
    }

    /// Dials an endpoint that names no key. If a contact with a shared secret
    /// answered there before, the dial pins and uses that secret. A contact
    /// met plain is closed and dialled again under the secret.
    fn dial_endpoint(
        &mut self,
        app: &mut App,
        target: &str,
        timeout: Duration,
    ) -> Result<PeerId, ()> {
        let known = self
            .answered
            .iter()
            .find(|(t, _)| t == target)
            .map(|(_, peer)| *peer)
            .filter(|peer| app.easy().node().has_psk(*peer));
        if let Some(peer) = known {
            // A contact with a shared secret is reached under it or not at all.
            return dial(app, target, Some(peer), timeout).map(|_| peer);
        }
        let peer = dial(app, target, None, timeout)?;
        if app.easy().node().has_psk(peer) {
            // The endpoint named no key, so the first session was plain: redo it under the secret.
            let _ = app.easy_mut().node_mut().close_peer(peer);
            self.remember_answer(target, peer);
            return dial(app, target, Some(peer), timeout).map(|_| peer);
        }
        self.remember_answer(target, peer);
        Ok(peer)
    }

    fn remember_answer(&mut self, target: &str, peer: PeerId) {
        self.answered.retain(|(t, _)| t != target);
        if self.answered.len() >= 256 {
            self.answered.remove(0);
        }
        self.answered.push((target.to_owned(), peer));
    }

    fn verified(&mut self, endpoint: Endpoint, now: Instant) {
        self.verified_for(endpoint, None, now);
    }

    fn verified_for(&mut self, endpoint: Endpoint, owner: Option<PeerId>, now: Instant) {
        if self.book.mark_ok_for(endpoint, owner, now) {
            self.book_news = true;
            self.save_book();
        }
    }

    /// The endpoints that answered are kept across restarts, one per line:
    /// `tcp` or `udp`, the address and, when it answered as one identity, that identity's
    /// public key in hexadecimal.
    fn save_book(&self) {
        let text: String = self
            .book
            .kept()
            .iter()
            .map(|(e, owner)| {
                let who = owner
                    .map(|p| {
                        let hex: String =
                            p.public_key().iter().map(|b| format!("{b:02x}")).collect();
                        format!(" {hex}")
                    })
                    .unwrap_or_default();
                format!("{} {}{who}\n", if e.udp { "udp" } else { "tcp" }, e.addr)
            })
            .collect();
        let _ = fs::write(self.dir.join(BOOK_FILE), text);
    }

    fn load_book(&mut self) {
        fn peer_of_hex(hex: &str) -> Option<PeerId> {
            let bytes: Vec<u8> = (hex.len() == 64)
                .then(|| {
                    (0..32)
                        .map(|i| u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok())
                        .collect()
                })
                .flatten()?;
            PeerId::from_public_key(&bytes.try_into().ok()?).ok()
        }
        let text = fs::read_to_string(self.dir.join(BOOK_FILE)).unwrap_or_default();
        let now = Instant::now();
        for line in text.lines().take(book::MAX_ENTRIES) {
            let mut words = line.split(' ');
            let (Some(kind), Some(addr)) = (words.next(), words.next()) else {
                continue;
            };
            let owner = match words.next() {
                None => None,
                Some(hex) => match peer_of_hex(hex) {
                    Some(peer) => Some(peer),
                    None => continue,
                },
            };
            if let (Ok(addr), true) = (addr.parse(), matches!(kind, "tcp" | "udp")) {
                self.book.restore_owned(
                    Endpoint {
                        addr,
                        udp: kind == "udp",
                    },
                    owner,
                    now,
                );
            }
        }
    }

    /// Takes what a neighbour told: its own listening ports at the address
    /// it is connected from, and the endpoints it passed on. All of it is a
    /// hint that only a dial can confirm.
    fn learn_from(&mut self, app: &App, peer: PeerId, data: &[u8]) {
        let now = Instant::now();
        let Some(remote) = app.easy().node().remote(peer) else {
            return;
        };
        match self.heard_book.iter().position(|(p, _)| *p == peer) {
            Some(i) if now.duration_since(self.heard_book[i].1) < self.book_gap => return,
            Some(i) => self.heard_book[i].1 = now,
            None if self.heard_book.len() < 64 => self.heard_book.push((peer, now)),
            None => return,
        }
        let Some(payload) = Payload::decode(data) else {
            return;
        };
        let lan = !book::is_public(remote.ip());
        if let Some(ip) = payload.seen.filter(|ip| !lan && book::is_public(*ip)) {
            self.seen.retain(|(p, _, _)| *p != peer);
            self.seen.push((peer, ip, now));
            if self.seen.len() > SEEN_KEPT {
                self.seen.remove(0);
            }
        }
        if !lan {
            if let Some(open) = payload.reach {
                self.reports.retain(|(p, _, _)| *p != peer);
                self.reports.push((peer, open, now));
                if self.reports.len() > SEEN_KEPT {
                    self.reports.remove(0);
                }
            }
            self.probe_port(peer, SocketAddr::new(remote.ip(), payload.tcp_port), now);
        }
        let own = [
            SocketAddr::new(remote.ip(), payload.tcp_port),
            SocketAddr::new(remote.ip(), payload.udp_port),
        ];
        match self.advertised.iter_mut().find(|(p, _)| *p == peer) {
            Some(entry) => entry.1 = own,
            None => self.advertised.push((peer, own)),
        }
        for (addr, udp) in [(own[0], false), (own[1], true)] {
            self.book
                .learn_owned(peer, Endpoint { addr, udp }, lan, now);
        }
        for (endpoint, _age) in payload.entries {
            self.book.learn(peer, endpoint, lan, now);
        }
    }

    fn note_log(&mut self, text: String) {
        let seconds = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let line = format!(
            "{:02}:{:02}:{:02} {text}",
            seconds / 3600 % 24,
            seconds / 60 % 60,
            seconds % 60
        );
        if self.log.len() >= 100 {
            self.log.pop_front();
        }
        self.log.push_back(line);
    }

    /// Moves the bytes of the bridges (`expose` and `dial`). Call it after
    /// every `App::tick` with the events it returned.
    pub fn bridge(&mut self, app: &mut App, events: &[Event]) {
        for event in events {
            match event {
                Event::PeerClosed(peer) => self.note_log(format!("link closed {}", short(peer))),
                Event::RoutedFailed(_) => self.note_log("no route to a contact".into()),
                _ => {}
            }
        }
        let before = self.updates.state();
        for event in events {
            match event {
                Event::Connected(peer) => {
                    self.note_log(format!("session up {}", short(peer)));
                    self.sent_book.retain(|(p, _)| p != peer);
                }
                Event::Peers { peer, data } => self.learn_from(app, *peer, data),
                _ => {}
            }
        }
        self.services.poll(app, events);
        let node = app.easy_mut().node_mut();
        self.updates.poll(node, events);
        let after = self.updates.state();
        if after != before {
            self.note_log(format!("update {}", self.update_info().state));
        }
        if let Some((_, allowed)) = &self.offer {
            if let Ok(mut list) = allowed.lock() {
                *list = app
                    .easy()
                    .contacts()
                    .iter()
                    .filter(|c| !c.blocked)
                    .filter_map(|c| c.address.to_peer_id().ok())
                    .collect();
            }
        }
        let contacts = if self.socks.is_some() {
            app.easy().contacts()
        } else {
            Vec::new()
        };
        let (node, store) = app.easy_mut().parts_mut();
        if let Some((gateway, _)) = &mut self.offer {
            gateway.revoke_unadmitted(node);
            gateway.poll(node, events);
        }
        if let Some(proxy) = &mut self.socks {
            proxy.set_names(
                contacts
                    .iter()
                    .filter_map(|c| Some((c.label.as_str(), c.address.to_peer_id().ok()?))),
            );
            let now_ms = u64::try_from(self.clock.elapsed().as_millis()).unwrap_or(u64::MAX);
            self.gateways
                .drive(node, events, store, now_ms, proxy, &mut self.gateway_faults);
            proxy.poll(node, events);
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

    /// Turns the internet gateway for contacts on or off: ports 80 and 443, no private
    /// destinations, and only people in the contact list who are not blocked.
    fn start_offer(&mut self, app: &mut App, on: bool) {
        let node = app.easy_mut().node_mut();
        node.set_gateway_flag(on);
        if on {
            node.accept_routed(|_| true);
            if self.offer.is_none() {
                let allowed: Arc<Mutex<Vec<PeerId>>> = Arc::default();
                let list = allowed.clone();
                let gateway = Gateway::new(GatewayConfig::default(), move |peer| {
                    list.lock().is_ok_and(|l| l.contains(&peer))
                });
                self.offer = Some((gateway, allowed));
            }
        } else if let Some((mut gateway, _)) = self.offer.take() {
            // Running sessions end now, not when they would time out.
            let ended = app.easy_mut().node_mut();
            for peer in ended.peers().collect::<Vec<_>>() {
                gateway.revoke(ended, peer);
            }
        }
    }

    /// Starts, moves or stops the SOCKS5 proxy on a loopback port (0 stops it).
    fn bind_socks(&mut self, port: u16) -> io::Result<()> {
        self.socks = None;
        self.socks_port = 0;
        if port != 0 {
            let address = SocketAddr::from(([127, 0, 0, 1], port));
            self.socks = Some(Proxy::bind(address, SocksConfig::default()).map_err(
                |e| match e {
                    im_app::socks::BindError::Io(e) => e,
                    im_app::socks::BindError::NotLoopback => io::Error::other("not loopback"),
                },
            )?);
            self.socks_port = port;
        }
        Ok(())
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
    fn links(&self) -> Vec<String> {
        let mut all = self.waiting.clone();
        all.extend(
            self.known
                .iter()
                .filter(|k| !self.waiting.contains(k))
                .cloned(),
        );
        all
    }

    fn unlink(&mut self, target: &str) -> bool {
        let before = self.known.len() + self.waiting.len();
        self.known.retain(|k| k != target);
        self.waiting.retain(|k| k != target);
        let _ = fs::write(self.dir.join(KNOWN), self.known.join("\n") + "\n");
        self.save_waiting();
        if self.paused.iter().any(|p| p == target) {
            self.paused.retain(|p| p != target);
            self.save_paused();
        }
        self.known.len() + self.waiting.len() < before
    }

    fn link_paused(&self, target: &str) -> bool {
        self.paused.iter().any(|p| p == target)
    }

    fn link_enable(&mut self, target: &str, on: bool) -> bool {
        if !self.links().iter().any(|l| l == target) {
            return false;
        }
        let paused = self.link_paused(target);
        if on && paused {
            self.paused.retain(|p| p != target);
        } else if !on && !paused {
            self.paused.push(target.to_owned());
        } else {
            return true;
        }
        self.save_paused();
        true
    }

    fn nearby(&self, app: &App) -> Vec<(String, String)> {
        app.easy()
            .nearby()
            .into_iter()
            .map(|(address, name)| (crate::model::address_text(&address), name))
            .collect()
    }

    fn expose(&mut self, app: &mut App, name: &str, target: &str) -> Note {
        let Some(addr) = target.to_socket_addrs().ok().and_then(|mut a| a.next()) else {
            return Note::failure("simple.bridge.failed");
        };
        let old = if self.services.list().iter().any(|e| e.mesh == name) {
            name
        } else {
            ""
        };
        let entry = Entry {
            name: name.to_owned(),
            host: addr.ip().to_string(),
            port: addr.port(),
            mesh: name.to_owned(),
            everyone: true,
            enabled: true,
        };
        match self.services.save(old, entry) {
            Ok(()) => {
                self.services.poll(app, &[]);
                Note::success("simple.bridge.done")
            }
            Err(problem) => Note::failure(problem.key()),
        }
    }

    fn socks_port(&self) -> u16 {
        self.socks_port
    }

    fn dyndns(&self) -> String {
        fs::read_to_string(self.dir.join(DYNDNS))
            .map(|t| t.trim().to_owned())
            .unwrap_or_default()
    }

    /// The address a client calls now and then so that the provider learns this device's IP address.
    /// It carries a secret, so only HTTPS is taken. Empty turns the update off.
    fn set_dyndns(&mut self, _app: &mut App, url: &str) -> Note {
        if url.is_empty() {
            let _ = fs::remove_file(self.dir.join(DYNDNS));
            return Note::success("simple.service.saved");
        }
        let rest = url.strip_prefix("https://").unwrap_or_default();
        if rest.is_empty()
            || rest.starts_with('/')
            || url.len() > 400
            || url.chars().any(char::is_control)
        {
            return Note::failure("simple.dyndns.invalid");
        }
        match fs::write(self.dir.join(DYNDNS), format!("{url}\n")) {
            Ok(()) => Note::success("simple.service.saved"),
            Err(_) => Note::failure("simple.dyndns.invalid"),
        }
    }

    fn public_endpoint(&self) -> String {
        self.public_text()
    }

    fn public_state(&self) -> &'static str {
        match self.port_state() {
            PortState::Unknown => "unknown",
            PortState::Open => "open",
            PortState::Closed => "closed",
        }
    }

    fn set_public_endpoint(&mut self, _app: &mut App, text: &str) -> Note {
        if Net::set_public_endpoint(self, text) {
            Note::success("simple.service.saved")
        } else {
            Note::failure("expert.public.invalid")
        }
    }

    fn clear_log(&mut self) {
        self.log.clear();
    }

    fn recent(&self) -> Vec<String> {
        self.log.iter().cloned().collect()
    }

    fn update_info(&self) -> im_simple::command::UpdateInfo {
        use crate::update::{version_text, State};
        let (state, newer) = match self.updates.state() {
            State::Off => ("off", String::new()),
            State::Idle => ("idle", String::new()),
            State::Fetching => ("fetching", String::new()),
            State::Available(m) => ("available", version_text(m.version)),
            State::Notice(m) => ("notice", version_text(m.version)),
            State::Ready(m) => ("ready", version_text(m.version)),
            State::Installed(m) => ("installed", version_text(m.version)),
            State::Failed => ("failed", String::new()),
        };
        im_simple::command::UpdateInfo {
            auto: self.updates.auto(),
            full: self.updates.full(),
            state,
            running: version_text(self.updates.version()),
            newer,
            file: self
                .updates
                .file()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            carried: self
                .updates
                .carried()
                .iter()
                .map(|m| {
                    format!(
                        "{} {}",
                        crate::update::target_name(m.target),
                        version_text(m.version)
                    )
                })
                .collect(),
        }
    }

    fn set_auto_update(&mut self, _app: &mut App, on: bool) -> Note {
        self.updates.set_auto(on);
        Note::success("simple.service.saved")
    }

    fn install_update(&mut self, _app: &mut App) -> Note {
        if self.updates.install() {
            Note::success("simple.service.saved")
        } else {
            Note::failure("simple.bridge.failed")
        }
    }

    fn carry_update(&mut self, _app: &mut App, manifest: &str, image: &str) -> Note {
        if self
            .updates
            .carry(std::path::Path::new(manifest), std::path::Path::new(image))
        {
            Note::success("simple.service.saved")
        } else {
            Note::failure("simple.bridge.failed")
        }
    }

    fn peer_board(&self, peer: im_core::identity::PeerId) -> bool {
        self.updates.is_board(peer)
    }

    fn peer_version(&self, peer: im_core::identity::PeerId) -> Option<(String, bool)> {
        self.updates
            .version_of(peer)
            .map(|(v, behind)| (crate::update::version_text(v), behind))
    }

    fn owner_fingerprint(&self) -> Option<String> {
        self.updates.owner_fingerprint()
    }

    fn owner_reveal(&self) -> Option<String> {
        self.updates.owner_reveal()
    }

    fn owner_generate(&mut self, replace: bool) -> Note {
        if !replace && self.updates.owner_fingerprint().is_some() {
            return Note::failure("expert.owner.exists.new");
        }
        let made = if replace {
            self.updates.owner_replace()
        } else {
            self.updates.owner_generate()
        };
        if made {
            Note::success("simple.service.saved")
        } else {
            Note::failure("simple.bridge.failed")
        }
    }

    fn owner_options(&self) -> (Vec<&'static str>, String) {
        (crate::update::owner_targets(), crate::update::own_version())
    }

    fn owner_import(&mut self, hex: &str, replace: bool) -> Note {
        if !replace && self.updates.owner_fingerprint().is_some() {
            return Note::failure("expert.owner.exists");
        }
        if self.updates.owner_import(hex) {
            Note::success("simple.service.saved")
        } else {
            Note::failure("simple.bridge.failed")
        }
    }

    fn owner_authorize(&mut self, file: &str, target: &str, board: &str, version: &str) -> Note {
        let parsed = (
            crate::update::target_code(target),
            board.parse::<u16>(),
            crate::update::version_number(version),
        );
        match parsed {
            (Some(target), Ok(board), version)
                if version > 0
                    && self.updates.authorize(
                        std::path::Path::new(file),
                        target,
                        board,
                        version,
                    ) =>
            {
                Note::success("simple.service.saved")
            }
            _ => Note::failure("simple.bridge.failed"),
        }
    }

    fn approve_update(&mut self, _app: &mut App) -> Note {
        self.updates.approve();
        Note::success("simple.service.saved")
    }

    fn can_offer(&self) -> bool {
        true
    }

    fn gateway_offer(&self) -> bool {
        self.offer.is_some()
    }

    fn set_gateway_offer(&mut self, app: &mut App, on: bool) -> Note {
        self.start_offer(app, on);
        let _ = fs::write(self.dir.join(GATEWAY_OFFER), if on { "1\n" } else { "0\n" });
        Note::success("simple.service.saved")
    }

    fn set_socks(&mut self, _app: &mut App, port: u16) -> Note {
        match self.bind_socks(port) {
            Ok(()) => {
                let _ = fs::write(self.dir.join(SOCKS), format!("{port}\n"));
                Note::success("simple.service.saved")
            }
            Err(_) => Note::failure("simple.bridge.failed"),
        }
    }

    fn services(&self) -> Vec<Service> {
        self.services
            .list()
            .iter()
            .map(|e| Service {
                name: e.name.clone(),
                host: e.host.clone(),
                port: e.port,
                mesh: e.mesh.clone(),
                everyone: e.everyone,
                enabled: e.enabled,
            })
            .collect()
    }

    fn service_save(&mut self, app: &mut App, old: &str, service: Service) -> Note {
        let entry = Entry {
            name: service.name,
            host: service.host,
            port: service.port,
            mesh: service.mesh,
            everyone: service.everyone,
            enabled: self
                .services
                .list()
                .iter()
                .find(|e| e.mesh == old)
                .is_none_or(|e| e.enabled),
        };
        let up = entry
            .target()
            .is_some_and(|t| TcpStream::connect_timeout(&t, Duration::from_millis(300)).is_ok());
        match self.services.save(old, entry) {
            Ok(()) => {
                self.services.poll(app, &[]);
                Note::success(if up {
                    "simple.service.saved"
                } else {
                    "simple.service.down"
                })
            }
            Err(problem) => Note::failure(problem.key()),
        }
    }

    fn service_enable(&mut self, app: &mut App, mesh: &str, on: bool) -> Note {
        if !self.services.set_enabled(mesh, on) {
            return Note::failure("simple.service.invalid");
        }
        self.services.poll(app, &[]);
        Note::success("simple.service.saved")
    }

    fn service_remove(&mut self, app: &mut App, mesh: &str) -> Note {
        if !self.services.remove(mesh) {
            return Note::failure("simple.service.invalid");
        }
        self.services.poll(app, &[]);
        Note::success("simple.service.saved")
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

    /// Several addresses may be given, separated by blanks or commas. Those that do not answer
    /// stay on the waiting list and are tried again until they do.
    fn connect(&mut self, app: &mut App, target: &str) -> Note {
        let targets: Vec<String> = target
            .split(|c: char| c.is_whitespace() || c == ',')
            .filter(|t| !t.is_empty())
            .filter_map(full_target)
            .take(MAX_WAITING)
            .collect();
        if targets.is_empty() {
            return Note::failure("simple.error.connect");
        }
        let mut reached = false;
        for target in targets {
            // An address typed in again is wanted again.
            self.link_enable(&target, true);
            if self.dial_endpoint(app, &target, HANDSHAKE_TIMEOUT).is_ok() {
                self.reached(&target);
                reached = true;
            } else {
                self.note_log(format!("connect to {target} failed, will keep trying"));
                if !self.waiting.contains(&target) {
                    self.waiting.push(target);
                    self.waiting.truncate(MAX_WAITING);
                    self.save_waiting();
                }
            }
        }
        if reached {
            Note::success("simple.connect.done")
        } else {
            Note::success("simple.connect.waiting")
        }
    }
}

/// A bare IP address or host name gets the default port; `None` for what is no address.
fn full_target(target: &str) -> Option<String> {
    let bare = target.strip_prefix("udp:").unwrap_or(target);
    if !im_simple::command::is_endpoint(bare) {
        return None;
    }
    Some(match target.parse::<std::net::IpAddr>() {
        Ok(ip) => std::net::SocketAddr::new(ip, DEFAULT_PORT).to_string(),
        Err(_) if !target.contains(':') => format!("{target}:{DEFAULT_PORT}"),
        Err(_) => target.to_owned(),
    })
}

fn endpoint_of(target: &str) -> Option<Endpoint> {
    let (udp, text) = match target.strip_prefix("udp:") {
        Some(rest) => (true, rest),
        None => (false, target),
    };
    Some(Endpoint {
        addr: text.parse().ok()?,
        udp,
    })
}

/// `host:port` connects over TCP, `udp:host:port` over UDP.
fn dial(
    app: &mut App,
    target: &str,
    expected: Option<PeerId>,
    timeout: Duration,
) -> Result<PeerId, ()> {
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
            .map_err(|_| ())
    } else {
        let stream =
            TcpStream::connect_timeout(&remote, timeout.min(DIAL_TIMEOUT)).map_err(|_| ())?;
        node.connect_tcp(stream, expected, timeout).map_err(|_| ())
    }
}

#[cfg(test)]
mod tests;

/// Whether the listening port can be reached from the internet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PortState {
    Unknown,
    Open,
    Closed,
}

fn probe_open(addr: SocketAddr) -> bool {
    TcpStream::connect_timeout(&addr, PROBE_WAIT).is_ok()
}

/// Most public addresses that may be typed in.
const MAX_PUBLIC: usize = 3;

/// The addresses of a public text, separated by blanks or commas.
fn public_parts(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == ',')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect()
}

/// What the owner typed as public address.
enum Public {
    Fixed(Endpoint),
    Name(String, u16),
    /// The address that neighbours on the internet report.
    Auto,
}

fn parse_public(text: &str) -> Option<Public> {
    if text == "auto" {
        return Some(Public::Auto);
    }
    let (udp, rest) = match text.strip_prefix("udp:") {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let rest_addr = match rest.parse::<IpAddr>() {
        Ok(ip) => Some(SocketAddr::new(ip, DEFAULT_PORT)),
        Err(_) => rest.parse::<SocketAddr>().ok(),
    };
    if let Some(addr) = rest_addr {
        let endpoint = Endpoint { addr, udp };
        return im_app::lrip::encode(endpoint).map(|_| Public::Fixed(endpoint));
    }
    // A name, with or without a port; an IP address without a port is not taken.
    if udp || !im_simple::command::is_endpoint(text) {
        return None;
    }
    let (host, port) = match text.rsplit_once(':') {
        Some((h, p)) => (h, p.parse().ok()?),
        None => (text, DEFAULT_PORT),
    };
    Some(Public::Name(host.to_owned(), port))
}
