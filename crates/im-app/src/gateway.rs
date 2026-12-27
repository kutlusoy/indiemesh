//! Application gateway (IM-Applications: gateway): an authenticated exit from the mesh to
//! TCP services on the internet, offered by a node whose operator turned it
//! on. A client opens a stream channel to the gateway service, names a
//! destination, and then the gateway relays bytes. DNS is resolved at the
//! gateway. The gateway enforces its own destination policy and quotas; it
//! keeps counters and no per-destination log.
//!
//! The mesh provides no anonymity: the gateway sees the destination and the
//! client identity.

pub mod client;

use crate::{ChannelId, Error, Event, Mode, Node, Reason, ServiceId};
use im_core::identity::PeerId;
use std::{
    collections::HashMap,
    io::{self, Read, Write},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs},
    sync::{
        atomic::{AtomicUsize, Ordering},
        mpsc, Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub const SERVICE_NAME: &str = "indiemesh/gateway/1";
const VERSION: u8 = 1;
const COMMAND_CONNECT: u8 = 1;
const MAX_REQUEST: usize = 3 + 1 + 253 + 2;
const MAX_HOST: usize = 253;
const BUFFER: usize = 64 * 1024;
const CHUNK: usize = 16 * 1024;
const DRAIN_LIMIT: Duration = Duration::from_secs(5);

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

/// What the gateway answers to a request.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    /// Connected; raw bytes follow in both directions.
    Ok,
    /// The destination policy refuses the destination.
    Denied,
    /// Name resolution or connection failed, for example without an uplink.
    Unreachable,
    /// The gateway or the client's share of it is full.
    Busy,
    /// The request was not understood.
    Malformed,
    /// The destination did not answer in time.
    Timeout,
}

impl Status {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Ok => 0,
            Self::Denied => 1,
            Self::Unreachable => 2,
            Self::Busy => 3,
            Self::Malformed => 4,
            Self::Timeout => 5,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Ok,
            1 => Self::Denied,
            2 => Self::Unreachable,
            3 => Self::Busy,
            4 => Self::Malformed,
            5 => Self::Timeout,
            _ => return None,
        })
    }
}

/// The destination of a request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    Addr(SocketAddr),
    /// A host name the gateway resolves.
    Host(String, u16),
}

impl Target {
    pub fn encode(&self) -> Result<Vec<u8>, Status> {
        let mut out = vec![VERSION, COMMAND_CONNECT];
        match self {
            Self::Addr(SocketAddr::V4(a)) => {
                out.push(1);
                out.extend_from_slice(&a.ip().octets());
                out.extend_from_slice(&a.port().to_be_bytes());
            }
            Self::Addr(SocketAddr::V6(a)) => {
                out.push(2);
                out.extend_from_slice(&a.ip().octets());
                out.extend_from_slice(&a.port().to_be_bytes());
            }
            Self::Host(host, port) => {
                if !valid_host(host) {
                    return Err(Status::Malformed);
                }
                out.push(3);
                out.push(host.len() as u8);
                out.extend_from_slice(host.as_bytes());
                out.extend_from_slice(&port.to_be_bytes());
            }
        }
        Ok(out)
    }

    fn port(&self) -> u16 {
        match self {
            Self::Addr(a) => a.port(),
            Self::Host(_, port) => *port,
        }
    }
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= MAX_HOST
        && !host.starts_with('.')
        && !host.contains("..")
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

/// Parses a request. `Ok(None)` means more bytes are needed.
pub(crate) fn parse_request(buf: &[u8]) -> Result<Option<(Target, usize)>, Status> {
    if buf.len() < 3 {
        return Ok(None);
    }
    if buf[0] != VERSION || buf[1] != COMMAND_CONNECT {
        return Err(Status::Malformed);
    }
    let port = |at: &[u8]| u16::from_be_bytes([at[0], at[1]]);
    match buf[2] {
        1 => {
            if buf.len() < 9 {
                return Ok(None);
            }
            let ip = Ipv4Addr::new(buf[3], buf[4], buf[5], buf[6]);
            Ok(Some((Target::Addr((ip, port(&buf[7..9])).into()), 9)))
        }
        2 => {
            if buf.len() < 21 {
                return Ok(None);
            }
            let mut octets = [0; 16];
            octets.copy_from_slice(&buf[3..19]);
            let ip = Ipv6Addr::from(octets);
            Ok(Some((Target::Addr((ip, port(&buf[19..21])).into()), 21)))
        }
        3 => {
            if buf.len() < 4 {
                return Ok(None);
            }
            let len = usize::from(buf[3]);
            if buf.len() < 4 + len + 2 {
                return Ok(None);
            }
            let host = std::str::from_utf8(&buf[4..4 + len]).map_err(|_| Status::Malformed)?;
            if !valid_host(host) {
                return Err(Status::Malformed);
            }
            let target = Target::Host(host.to_ascii_lowercase(), port(&buf[4 + len..]));
            Ok(Some((target, 4 + len + 2)))
        }
        _ => Err(Status::Malformed),
    }
}

/// Whether an address is on the public internet.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let o = ip.octets();
            !(ip.is_loopback()
                || ip.is_private()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                // Shared address space (carrier grade NAT) and 0.0.0.0/8.
                || (o[0] == 100 && (64..128).contains(&o[1]))
                || o[0] == 0)
        }
        IpAddr::V6(ip) => match ip.to_ipv4_mapped() {
            Some(v4) => is_public(IpAddr::V4(v4)),
            None => {
                let s = ip.segments();
                // NAT64 (64:ff9b::/96) and 6to4 (2002::/16) carry an IPv4 address that decides.
                let embedded = |hi: u16, lo: u16| {
                    IpAddr::V4(std::net::Ipv4Addr::new(
                        (hi >> 8) as u8,
                        hi as u8,
                        (lo >> 8) as u8,
                        lo as u8,
                    ))
                };
                if s[..6] == [0x64, 0xff9b, 0, 0, 0, 0] {
                    return is_public(embedded(s[6], s[7]));
                }
                if s[0] == 0x2002 {
                    return is_public(embedded(s[1], s[2]));
                }
                !(ip.is_loopback()
                    || ip.is_unspecified()
                    || ip.is_multicast()
                    // Unique local and link local.
                    || (s[0] & 0xfe00) == 0xfc00
                    || (s[0] & 0xffc0) == 0xfe80)
            }
        },
    }
}

/// The operator's destination policy.
#[derive(Clone, Debug)]
pub struct Policy {
    /// Allowed destination ports; empty allows every port.
    pub ports: Vec<u16>,
    /// Allow loopback, private and link local destinations. Off by default:
    /// a gateway must not open the operator's own network to clients.
    pub allow_private: bool,
    /// Allowed host name suffixes; empty allows every name.
    pub allow_hosts: Vec<String>,
    /// Refused host name suffixes, checked first.
    pub deny_hosts: Vec<String>,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            ports: vec![80, 443],
            allow_private: false,
            allow_hosts: Vec::new(),
            deny_hosts: Vec::new(),
        }
    }
}

fn suffix_match(host: &str, suffix: &str) -> bool {
    let suffix = suffix.trim_start_matches('.').to_ascii_lowercase();
    host == suffix || host.ends_with(&format!(".{suffix}"))
}

impl Policy {
    fn allows_target(&self, target: &Target) -> bool {
        if !self.ports.is_empty() && !self.ports.contains(&target.port()) {
            return false;
        }
        match target {
            Target::Addr(addr) => self.allows_ip(addr.ip()),
            Target::Host(host, _) => {
                !self.deny_hosts.iter().any(|s| suffix_match(host, s))
                    && (self.allow_hosts.is_empty()
                        || self.allow_hosts.iter().any(|s| suffix_match(host, s)))
            }
        }
    }

    /// Checked again for every address a name resolves to, so a name cannot
    /// lead into the operator's network.
    fn allows_ip(&self, ip: IpAddr) -> bool {
        self.allow_private || is_public(ip)
    }
}

pub struct Config {
    pub max_sessions: usize,
    pub max_per_client: usize,
    pub max_connecting: usize,
    pub connect_timeout: Duration,
    pub idle_timeout: Duration,
    /// Bytes per second per client in both directions together; 0 is unlimited.
    pub rate: u64,
    pub burst: u64,
    pub policy: Policy,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_sessions: 64,
            max_per_client: 4,
            max_connecting: 8,
            connect_timeout: Duration::from_secs(10),
            idle_timeout: Duration::from_secs(120),
            rate: 1 << 20,
            burst: 256 * 1024,
            policy: Policy::default(),
        }
    }
}

/// Counters only. No destination, no client address is recorded.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub connected: u64,
    pub denied: u64,
    pub failed: u64,
    pub busy: u64,
    pub refused_clients: u64,
    pub bytes_up: u64,
    pub bytes_down: u64,
}

type Connected = Result<TcpStream, Status>;

enum State {
    Request(Vec<u8>),
    Connecting {
        rx: mpsc::Receiver<Connected>,
        pending: Vec<u8>,
    },
    Open(Box<Open>),
    /// A final status was sent; waiting for the client to finish.
    Draining(Instant),
}

struct Open {
    tcp: TcpStream,
    up: Vec<u8>,
    down: Vec<u8>,
    client_eof: bool,
    upstream_eof: bool,
    write_shut: bool,
    fin_sent: bool,
}

struct Session {
    peer: PeerId,
    state: State,
    last: Instant,
}

struct Bucket {
    tokens: u64,
    at: Instant,
}

pub struct Gateway {
    config: Config,
    admit: Box<dyn Fn(PeerId) -> bool + Send>,
    sessions: HashMap<ChannelId, Session>,
    buckets: HashMap<PeerId, Bucket>,
    stats: Stats,
    /// Connector threads that are still running, also those of sessions that ended meanwhile:
    /// a hung name lookup holds its place, so the number of threads stays bounded.
    workers: Arc<AtomicUsize>,
}

/// Counts a running connector thread until it ends, whatever way it ends.
struct Worker(Arc<AtomicUsize>);

impl Drop for Worker {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

enum Next {
    Keep,
    Drop,
    /// Drop and abort the channel.
    Abort,
}

impl Gateway {
    /// A gateway does nothing until the operator creates it and feeds it
    /// events. `admit` decides, per client identity, whether the client may
    /// use it; `|_| true` offers it to everybody.
    pub fn new<F>(config: Config, admit: F) -> Self
    where
        F: Fn(PeerId) -> bool + Send + 'static,
    {
        Self {
            config,
            admit: Box::new(admit),
            sessions: HashMap::new(),
            workers: Arc::new(AtomicUsize::new(0)),
            buckets: HashMap::new(),
            stats: Stats::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn sessions(&self) -> usize {
        self.sessions.len()
    }

    /// Ends every session of `peer`, for example after the operator revoked
    /// its authorization.
    pub fn revoke(&mut self, node: &mut Node, peer: PeerId) {
        let channels: Vec<ChannelId> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.peer == peer)
            .map(|(c, _)| *c)
            .collect();
        for channel in channels {
            self.sessions.remove(&channel);
            let _ = node.reset(channel);
        }
        self.buckets.remove(&peer);
    }

    /// Ends the sessions of every client that the admission rule no longer lets in (a contact
    /// that was removed or blocked), so a running session does not outlive the permission.
    pub fn revoke_unadmitted(&mut self, node: &mut Node) {
        let gone: Vec<PeerId> = self
            .sessions
            .values()
            .map(|s| s.peer)
            .filter(|p| !(self.admit)(*p))
            .collect();
        for peer in gone {
            self.revoke(node, peer);
        }
    }

    /// Handles node events and moves data. The first call makes the node
    /// listen on the gateway service. Call it after every `Node::poll` with
    /// the events that poll returned. It never blocks.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        // Listening is what makes the node reachable as a gateway.
        let _ = node.listen(service());
        for event in events {
            match event {
                Event::Incoming {
                    channel,
                    service: id,
                    mode,
                } if *id == service() => self.incoming(node, *channel, *mode),
                Event::Reset(channel) => {
                    self.sessions.remove(channel);
                }
                Event::PeerClosed(peer) => {
                    self.sessions.retain(|_, s| s.peer != *peer);
                    self.buckets.remove(peer);
                }
                _ => {}
            }
        }
        let channels: Vec<ChannelId> = self.sessions.keys().copied().collect();
        for channel in channels {
            let Some(mut session) = self.sessions.remove(&channel) else {
                continue;
            };
            match self.step(node, channel, &mut session) {
                Next::Keep => {
                    self.sessions.insert(channel, session);
                }
                Next::Drop => {}
                Next::Abort => {
                    let _ = node.reset(channel);
                }
            }
        }
        let live: Vec<PeerId> = self.sessions.values().map(|s| s.peer).collect();
        self.buckets.retain(|peer, _| live.contains(peer));
    }

    fn incoming(&mut self, node: &mut Node, channel: ChannelId, mode: Mode) {
        let peer = channel.peer();
        if mode != Mode::Stream || !(self.admit)(peer) {
            self.stats.refused_clients += 1;
            let _ = node.reject(channel, Reason::Refused);
            return;
        }
        let own = self.sessions.values().filter(|s| s.peer == peer).count();
        if self.sessions.len() >= self.config.max_sessions || own >= self.config.max_per_client {
            self.stats.busy += 1;
            let _ = node.reject(channel, Reason::Busy);
            return;
        }
        if node.accept(channel).is_ok() {
            self.sessions.insert(
                channel,
                Session {
                    peer,
                    state: State::Request(Vec::new()),
                    last: Instant::now(),
                },
            );
        }
    }

    fn take(&mut self, peer: PeerId, wanted: usize) -> usize {
        if self.config.rate == 0 {
            return wanted;
        }
        let now = Instant::now();
        let burst = self.config.burst.max(1);
        let rate = self.config.rate;
        let bucket = self.buckets.entry(peer).or_insert(Bucket {
            tokens: burst,
            at: now,
        });
        let earned =
            (now.duration_since(bucket.at).as_micros() as u64).saturating_mul(rate) / 1_000_000;
        if earned > 0 {
            bucket.tokens = bucket.tokens.saturating_add(earned).min(burst);
            bucket.at = now;
        }
        let granted = (wanted as u64).min(bucket.tokens);
        bucket.tokens -= granted;
        granted as usize
    }

    fn give_back(&mut self, peer: PeerId, unused: usize) {
        if self.config.rate != 0 {
            if let Some(bucket) = self.buckets.get_mut(&peer) {
                bucket.tokens = (bucket.tokens + unused as u64).min(self.config.burst.max(1));
            }
        }
    }

    fn conclude(&mut self, node: &mut Node, channel: ChannelId, status: Status) -> State {
        match status {
            Status::Denied => self.stats.denied += 1,
            Status::Busy => self.stats.busy += 1,
            _ => self.stats.failed += 1,
        }
        let _ = node.send(channel, &[VERSION, status.code()]);
        let _ = node.finish(channel);
        State::Draining(Instant::now())
    }

    fn step(&mut self, node: &mut Node, channel: ChannelId, session: &mut Session) -> Next {
        if session.last.elapsed() > self.config.idle_timeout {
            return Next::Abort;
        }
        let state = std::mem::replace(&mut session.state, State::Draining(Instant::now()));
        let (state, next) = match state {
            State::Request(buf) => self.step_request(node, channel, session, buf),
            State::Connecting { rx, pending } => {
                self.step_connecting(node, channel, session, rx, pending)
            }
            State::Open(open) => self.step_open(node, channel, session, open),
            State::Draining(since) => {
                let mut sink = [0; 256];
                let mut next = Next::Keep;
                loop {
                    match node.receive(channel, &mut sink) {
                        Ok(0) => {
                            next = Next::Drop;
                            break;
                        }
                        Ok(_) => {}
                        Err(Error::WouldBlock) => break,
                        Err(_) => {
                            next = Next::Drop;
                            break;
                        }
                    }
                }
                if matches!(next, Next::Keep) && since.elapsed() > DRAIN_LIMIT {
                    next = Next::Abort;
                }
                (State::Draining(since), next)
            }
        };
        session.state = state;
        next
    }

    fn step_request(
        &mut self,
        node: &mut Node,
        channel: ChannelId,
        session: &Session,
        mut buf: Vec<u8>,
    ) -> (State, Next) {
        let mut chunk = [0; 64];
        loop {
            let room = (MAX_REQUEST + 1).saturating_sub(buf.len()).min(chunk.len());
            if room == 0 {
                return (self.conclude(node, channel, Status::Malformed), Next::Keep);
            }
            match node.receive(channel, &mut chunk[..room]) {
                Ok(0) => return (State::Draining(Instant::now()), Next::Drop),
                Ok(n) => buf.extend_from_slice(&chunk[..n]),
                Err(Error::WouldBlock) => return (State::Request(buf), Next::Keep),
                Err(_) => return (State::Draining(Instant::now()), Next::Drop),
            }
            match parse_request(&buf) {
                Ok(None) => {}
                Err(status) => return (self.conclude(node, channel, status), Next::Keep),
                Ok(Some((target, used))) => {
                    let pending = buf.split_off(used);
                    return self.begin(node, channel, session, target, pending);
                }
            }
        }
    }

    fn begin(
        &mut self,
        node: &mut Node,
        channel: ChannelId,
        _session: &Session,
        target: Target,
        pending: Vec<u8>,
    ) -> (State, Next) {
        if !self.config.policy.allows_target(&target) {
            return (self.conclude(node, channel, Status::Denied), Next::Keep);
        }
        let connecting = self
            .sessions
            .values()
            .filter(|s| matches!(s.state, State::Connecting { .. }))
            .count();
        if connecting >= self.config.max_connecting
            || self.workers.load(Ordering::Relaxed) >= self.config.max_connecting
        {
            return (self.conclude(node, channel, Status::Busy), Next::Keep);
        }
        let (tx, rx) = mpsc::channel();
        let policy = self.config.policy.clone();
        let timeout = self.config.connect_timeout;
        self.workers.fetch_add(1, Ordering::Relaxed);
        let worker = Worker(self.workers.clone());
        let spawned = thread::Builder::new().spawn(move || {
            let _worker = worker;
            let _ = tx.send(connect(&target, &policy, timeout));
        });
        if spawned.is_err() {
            return (self.conclude(node, channel, Status::Busy), Next::Keep);
        }
        (State::Connecting { rx, pending }, Next::Keep)
    }

    fn step_connecting(
        &mut self,
        node: &mut Node,
        channel: ChannelId,
        session: &mut Session,
        rx: mpsc::Receiver<Connected>,
        pending: Vec<u8>,
    ) -> (State, Next) {
        match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => (State::Connecting { rx, pending }, Next::Keep),
            Err(mpsc::TryRecvError::Disconnected) => (
                self.conclude(node, channel, Status::Unreachable),
                Next::Keep,
            ),
            Ok(Err(status)) => (self.conclude(node, channel, status), Next::Keep),
            Ok(Ok(tcp)) => {
                if tcp.set_nonblocking(true).is_err() {
                    return (
                        self.conclude(node, channel, Status::Unreachable),
                        Next::Keep,
                    );
                }
                let _ = tcp.set_nodelay(true);
                if node.send(channel, &[VERSION, Status::Ok.code()]).is_err() {
                    return (State::Draining(Instant::now()), Next::Abort);
                }
                self.stats.connected += 1;
                session.last = Instant::now();
                let open = Open {
                    tcp,
                    up: pending,
                    down: Vec::new(),
                    client_eof: false,
                    upstream_eof: false,
                    write_shut: false,
                    fin_sent: false,
                };
                (State::Open(Box::new(open)), Next::Keep)
            }
        }
    }

    fn step_open(
        &mut self,
        node: &mut Node,
        channel: ChannelId,
        session: &mut Session,
        mut open: Box<Open>,
    ) -> (State, Next) {
        let peer = session.peer;
        let mut moved = false;
        let mut chunk = vec![0; CHUNK];

        // Client to upstream.
        if !open.client_eof && open.up.len() < BUFFER {
            let wanted = self.take(peer, chunk.len());
            if wanted > 0 {
                match node.receive(channel, &mut chunk[..wanted]) {
                    Ok(0) => {
                        open.client_eof = true;
                        self.give_back(peer, wanted);
                    }
                    Ok(n) => {
                        open.up.extend_from_slice(&chunk[..n]);
                        self.give_back(peer, wanted - n);
                        moved = true;
                    }
                    Err(Error::WouldBlock) => self.give_back(peer, wanted),
                    Err(_) => return (State::Open(open), Next::Abort),
                }
            }
        }
        if !open.up.is_empty() {
            match open.tcp.write(&open.up) {
                Ok(n) => {
                    open.up.drain(..n);
                    self.stats.bytes_up += n as u64;
                    moved |= n > 0;
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return (State::Open(open), Next::Abort),
            }
        }
        if open.client_eof && open.up.is_empty() && !open.write_shut {
            let _ = open.tcp.shutdown(Shutdown::Write);
            open.write_shut = true;
        }

        // Upstream to client.
        if !open.down.is_empty() {
            match node.send(channel, &open.down) {
                Ok(n) => {
                    open.down.drain(..n);
                    self.stats.bytes_down += n as u64;
                    moved |= n > 0;
                }
                Err(Error::WouldBlock) => {}
                Err(_) => return (State::Open(open), Next::Abort),
            }
        }
        if !open.upstream_eof && open.down.len() < BUFFER {
            let wanted = self.take(peer, chunk.len());
            if wanted > 0 {
                match open.tcp.read(&mut chunk[..wanted]) {
                    Ok(0) => {
                        open.upstream_eof = true;
                        self.give_back(peer, wanted);
                    }
                    Ok(n) => {
                        open.down.extend_from_slice(&chunk[..n]);
                        self.give_back(peer, wanted - n);
                        moved = true;
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => self.give_back(peer, wanted),
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                        self.give_back(peer, wanted)
                    }
                    Err(_) => return (State::Open(open), Next::Abort),
                }
            }
        }
        if open.upstream_eof && open.down.is_empty() && !open.fin_sent {
            if node.finish(channel).is_err() {
                return (State::Open(open), Next::Abort);
            }
            open.fin_sent = true;
        }
        if moved {
            session.last = Instant::now();
        }
        if open.fin_sent && open.client_eof && open.up.is_empty() {
            // Reading the end after finishing removes the channel.
            let _ = node.receive(channel, &mut [0; 1]);
            return (State::Open(open), Next::Drop);
        }
        (State::Open(open), Next::Keep)
    }
}

fn connect(target: &Target, policy: &Policy, timeout: Duration) -> Connected {
    let addresses: Vec<SocketAddr> = match target {
        Target::Addr(addr) => vec![*addr],
        Target::Host(host, port) => (host.as_str(), *port)
            .to_socket_addrs()
            .map_err(|_| Status::Unreachable)?
            .collect(),
    };
    if addresses.is_empty() {
        return Err(Status::Unreachable);
    }
    let allowed: Vec<SocketAddr> = addresses
        .into_iter()
        .filter(|a| policy.allows_ip(a.ip()))
        .collect();
    if allowed.is_empty() {
        return Err(Status::Denied);
    }
    // One deadline for all addresses together, so a name with many of them cannot hold a
    // connector for a multiple of the time.
    let deadline = Instant::now() + timeout;
    let mut timed_out = false;
    for address in allowed {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            timed_out = true;
            break;
        }
        match TcpStream::connect_timeout(&address, left) {
            Ok(stream) => return Ok(stream),
            Err(e) if e.kind() == io::ErrorKind::TimedOut => timed_out = true,
            Err(_) => {}
        }
    }
    Err(if timed_out {
        Status::Timeout
    } else {
        Status::Unreachable
    })
}

/// The client side of one gateway request. Drive it with `poll` after every
/// `Node::poll`; once it reports `Status::Ok`, the channel is a plain byte
/// stream to the destination.
pub struct Tunnel {
    channel: ChannelId,
    request: Vec<u8>,
    sent: usize,
    reply: [u8; 2],
    got: usize,
}

impl Tunnel {
    /// Opens a channel to the gateway service at `gateway`, which must be a
    /// connected peer (directly or through a routed session).
    pub fn open(node: &mut Node, gateway: PeerId, target: &Target) -> Result<Self, Error> {
        let request = target.encode().map_err(|_| Error::TooLarge)?;
        let channel = node.open(gateway, service(), Mode::Stream)?;
        Ok(Self {
            channel,
            request,
            sent: 0,
            reply: [0; 2],
            got: 0,
        })
    }

    pub fn channel(&self) -> ChannelId {
        self.channel
    }

    /// `Ok(None)` while waiting. On `Ok(Some(status))` the reply is consumed.
    /// An error means the channel ended, for example because the gateway
    /// refused the client.
    pub fn poll(&mut self, node: &mut Node) -> Result<Option<Status>, Error> {
        while self.sent < self.request.len() {
            match node.send(self.channel, &self.request[self.sent..]) {
                Ok(n) => self.sent += n,
                // Not accepted yet, or no credit yet.
                Err(Error::WrongState | Error::WouldBlock) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        while self.got < 2 {
            match node.receive(self.channel, &mut self.reply[self.got..]) {
                Ok(0) => return Err(Error::NoChannel),
                Ok(n) => self.got += n,
                Err(Error::WouldBlock | Error::WrongState) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        match (self.reply[0] == VERSION).then(|| Status::from_code(self.reply[1])) {
            Some(Some(status)) => Ok(Some(status)),
            _ => Err(Error::WrongState),
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
