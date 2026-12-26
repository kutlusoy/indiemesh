//! SOCKS5 front end for the application gateway (IM-Applications: gateway, RFC 1928).
//!
//! Unmodified programs point their proxy setting at a loopback listener of
//! the node. For every CONNECT request the proxy opens a tunnel through a
//! gateway and then relays bytes. Only CONNECT without authentication is
//! supported; the listener is bound to loopback unless the caller allows
//! otherwise, because the proxy has no authentication of its own.

use crate::bridge::Handover;
use crate::gateway::{Status, Target, Tunnel};
use crate::{ChannelId, Error, Event, Mode, Node, Reason, ServiceId};
use im_core::{address::parse_host, identity::PeerId};
use std::{
    io::{self, Read, Write},
    net::{Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpListener, TcpStream},
    time::{Duration, Instant},
};

const VERSION: u8 = 5;
const NO_AUTH: u8 = 0;
const NO_ACCEPTABLE: u8 = 0xFF;
const BUFFER: usize = 64 * 1024;
const CHUNK: usize = 16 * 1024;
const MESH_REDIAL: Duration = Duration::from_secs(5);

/// SOCKS5 reply codes (RFC 1928 section 6).
mod reply {
    pub const OK: u8 = 0;
    pub const FAILURE: u8 = 1;
    pub const NOT_ALLOWED: u8 = 2;
    pub const NETWORK_UNREACHABLE: u8 = 3;
    pub const HOST_UNREACHABLE: u8 = 4;
    pub const TTL_EXPIRED: u8 = 6;
    pub const COMMAND_NOT_SUPPORTED: u8 = 7;
    pub const ADDRESS_NOT_SUPPORTED: u8 = 8;
}

pub struct Config {
    pub max_connections: usize,
    /// A connection that has not finished the SOCKS exchange and the gateway
    /// answer in this time is closed.
    pub setup_timeout: Duration,
    pub idle_timeout: Duration,
    /// Allow a listener that is not bound to loopback. The proxy has no
    /// authentication, so this exposes the gateway to everyone who can reach
    /// the address.
    pub allow_remote: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_connections: 64,
            setup_timeout: Duration::from_secs(30),
            idle_timeout: Duration::from_secs(300),
            allow_remote: false,
        }
    }
}

#[derive(Debug)]
pub enum BindError {
    NotLoopback,
    Io(io::Error),
}

impl From<io::Error> for BindError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub accepted: u64,
    pub refused: u64,
    pub connected: u64,
    pub failed: u64,
    /// Tunnels that ended without an answer from the gateway.
    pub gateway_faults: u64,
}

enum Phase {
    Greeting,
    Request,
    /// The gateway has the request; its answer is pending.
    Waiting(Box<Tunnel>),
    Relay(Box<Relay>),
    /// A service of a person on the mesh (`service.ADDRESS.indie`): the session comes up, a
    /// channel is opened, and the answer to the program waits for the other side.
    Mesh(Box<Mesh>),
    /// A final reply is being written; the connection closes afterwards.
    Closing,
}

struct Mesh {
    peer: PeerId,
    service: ServiceId,
    channel: Option<ChannelId>,
    tried: Option<Instant>,
}

struct Relay {
    tunnel: Tunnel,
    up: Vec<u8>,
    down: Vec<u8>,
    local_eof: bool,
    remote_eof: bool,
    fin_sent: bool,
}

struct Conn {
    stream: TcpStream,
    phase: Phase,
    input: Vec<u8>,
    output: Vec<u8>,
    started: Instant,
    last: Instant,
}

pub struct Proxy {
    listener: TcpListener,
    config: Config,
    gateway: Option<PeerId>,
    /// Petnames of contacts as a host name label (`host_label`), so that `mysql.berit.indie` works.
    names: Vec<(String, PeerId)>,
    conns: Vec<Conn>,
    stats: Stats,
    handover: Handover,
    opened: Vec<ChannelId>,
    refused: Vec<(ChannelId, Reason)>,
}

impl Proxy {
    pub fn bind(address: SocketAddr, config: Config) -> Result<Self, BindError> {
        if !address.ip().is_loopback() && !config.allow_remote {
            return Err(BindError::NotLoopback);
        }
        let listener = TcpListener::bind(address)?;
        listener.set_nonblocking(true)?;
        Ok(Self {
            listener,
            config,
            gateway: None,
            names: Vec::new(),
            conns: Vec::new(),
            stats: Stats::default(),
            handover: Handover::new(Duration::from_secs(600)),
            opened: Vec::new(),
            refused: Vec::new(),
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.listener.local_addr()
    }

    /// The connected peer that serves the gateway service. Without one,
    /// requests are answered with "network unreachable".
    pub fn set_gateway(&mut self, gateway: Option<PeerId>) {
        self.gateway = gateway;
    }

    /// The petnames that may stand in a host name in place of an address, as the contacts have
    /// them (`host_label`). A label two contacts share, or one that is no label, is left out.
    pub fn set_names<'a>(&mut self, names: impl IntoIterator<Item = (&'a str, PeerId)>) {
        let mut out: Vec<(String, PeerId)> = Vec::new();
        let mut twice: Vec<String> = Vec::new();
        for (name, peer) in names {
            let Some(label) = host_label(name) else {
                continue;
            };
            if out.iter().any(|(l, p)| *l == label && *p != peer) {
                twice.push(label);
            } else if !out.iter().any(|(l, _)| *l == label) {
                out.push((label, peer));
            }
        }
        out.retain(|(label, _)| !twice.contains(label));
        self.names = out;
    }

    pub fn connections(&self) -> usize {
        self.conns.len()
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Accepts connections and moves data. Call it after every `Node::poll`.
    /// It never blocks.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        self.opened.clear();
        self.refused.clear();
        for event in events {
            match event {
                Event::PeerClosed(peer) if self.gateway == Some(*peer) => self.gateway = None,
                Event::Accepted(channel) => self.opened.push(*channel),
                Event::Rejected(channel, reason) => self.refused.push((*channel, *reason)),
                _ => {}
            }
        }
        self.handover.poll(node, events);
        self.accept();
        let mut index = 0;
        while index < self.conns.len() {
            if self.step(node, index) {
                index += 1;
            } else {
                let conn = self.conns.swap_remove(index);
                if let Phase::Waiting(tunnel) = &conn.phase {
                    let _ = node.reset(tunnel.channel());
                }
                if let Phase::Relay(relay) = &conn.phase {
                    let _ = node.reset(relay.tunnel.channel());
                }
                if let Phase::Mesh(mesh) = &conn.phase {
                    if let Some(channel) = mesh.channel {
                        let _ = node.reset(channel);
                    }
                }
            }
        }
    }

    fn accept(&mut self) {
        for _ in 0..16 {
            match self.listener.accept() {
                Ok((stream, _)) => {
                    if self.conns.len() >= self.config.max_connections
                        || stream.set_nonblocking(true).is_err()
                    {
                        self.stats.refused += 1;
                        continue;
                    }
                    let _ = stream.set_nodelay(true);
                    self.stats.accepted += 1;
                    let now = Instant::now();
                    self.conns.push(Conn {
                        stream,
                        phase: Phase::Greeting,
                        input: Vec::new(),
                        output: Vec::new(),
                        started: now,
                        last: now,
                    });
                }
                Err(_) => break,
            }
        }
    }

    /// Returns false when the connection is finished.
    fn step(&mut self, node: &mut Node, index: usize) -> bool {
        let gateway = self.gateway;
        let setup_timeout = self.config.setup_timeout;
        let idle_timeout = self.config.idle_timeout;
        let conn = &mut self.conns[index];
        if flush(conn).is_err() {
            return false;
        }
        match &mut conn.phase {
            Phase::Greeting | Phase::Request => {
                if conn.started.elapsed() > setup_timeout {
                    return false;
                }
                match fill(conn) {
                    Ok(true) => return false,
                    Ok(false) => {}
                    Err(_) => return false,
                }
                if matches!(conn.phase, Phase::Greeting) {
                    match parse_greeting(&conn.input) {
                        Ok(None) => return true,
                        Ok(Some((used, ok))) => {
                            conn.input.drain(..used);
                            conn.output.extend_from_slice(&[
                                VERSION,
                                if ok { NO_AUTH } else { NO_ACCEPTABLE },
                            ]);
                            conn.phase = if ok { Phase::Request } else { Phase::Closing };
                        }
                        Err(()) => return false,
                    }
                }
                let mut pending = None;
                if matches!(conn.phase, Phase::Request) {
                    match parse_request(&conn.input) {
                        Ok(None) => {}
                        Ok(Some((used, request))) => {
                            conn.input.drain(..used);
                            pending = Some(request);
                        }
                        Err(code) => {
                            conn.input.clear();
                            fail(conn, code);
                        }
                    }
                }
                if let Some(request) = pending {
                    self.start(node, index, request, gateway);
                }
                flush(&mut self.conns[index]).is_ok()
            }
            Phase::Waiting(tunnel) => {
                if conn.started.elapsed() > setup_timeout {
                    return false;
                }
                match tunnel.poll(node) {
                    Ok(None) => true,
                    Ok(Some(Status::Ok)) => {
                        self.stats.connected += 1;
                        let Phase::Waiting(tunnel) =
                            std::mem::replace(&mut conn.phase, Phase::Closing)
                        else {
                            return false;
                        };
                        conn.output.extend_from_slice(&answer(reply::OK));
                        conn.last = Instant::now();
                        conn.phase = Phase::Relay(Box::new(Relay {
                            tunnel: *tunnel,
                            up: std::mem::take(&mut conn.input),
                            down: Vec::new(),
                            local_eof: false,
                            remote_eof: false,
                            fin_sent: false,
                        }));
                        flush(conn).is_ok()
                    }
                    Ok(Some(status)) => {
                        self.stats.failed += 1;
                        let _ = node.reset(tunnel.channel());
                        fail(conn, code_for(status));
                        flush(conn).is_ok()
                    }
                    Err(_) => {
                        self.stats.failed += 1;
                        self.stats.gateway_faults += 1;
                        fail(conn, reply::HOST_UNREACHABLE);
                        flush(conn).is_ok()
                    }
                }
            }
            Phase::Relay(relay) => {
                if conn.last.elapsed() > idle_timeout {
                    return false;
                }
                match pump(node, &mut conn.stream, relay) {
                    Ok(moved) => {
                        if moved {
                            conn.last = Instant::now();
                        }
                        true
                    }
                    Err(()) => false,
                }
            }
            Phase::Mesh(mesh) => {
                if conn.started.elapsed() > setup_timeout {
                    self.stats.failed += 1;
                    fail(conn, reply::HOST_UNREACHABLE);
                    return flush(conn).is_ok();
                }
                let Some(channel) = mesh.channel else {
                    if node.peers().any(|p| p == mesh.peer) {
                        match node.open(mesh.peer, mesh.service, Mode::Stream) {
                            Ok(channel) => mesh.channel = Some(channel),
                            Err(_) => {
                                self.stats.failed += 1;
                                fail(conn, reply::HOST_UNREACHABLE);
                            }
                        }
                    } else if mesh.tried.is_none_or(|t| t.elapsed() >= MESH_REDIAL) {
                        mesh.tried = Some(Instant::now());
                        let _ = node.connect_routed(Node::dest_of(&mesh.peer), Some(mesh.peer));
                    }
                    return flush(conn).is_ok();
                };
                if let Some((_, reason)) = self.refused.iter().find(|(c, _)| *c == channel) {
                    self.stats.failed += 1;
                    fail(
                        conn,
                        match reason {
                            Reason::Refused => reply::NOT_ALLOWED,
                            Reason::Busy => reply::FAILURE,
                            Reason::NoService => reply::HOST_UNREACHABLE,
                        },
                    );
                    return flush(conn).is_ok();
                }
                if !self.opened.contains(&channel) {
                    return true;
                }
                conn.output.extend_from_slice(&answer(reply::OK));
                let stream = conn.stream.try_clone();
                match (flush(conn), stream, conn.output.is_empty()) {
                    (Ok(()), Ok(stream), true) => {
                        self.stats.connected += 1;
                        self.handover.adopt(channel, stream);
                        conn.phase = Phase::Closing;
                        false
                    }
                    _ => {
                        let _ = node.reset(channel);
                        conn.phase = Phase::Closing;
                        false
                    }
                }
            }
            Phase::Closing => !conn.output.is_empty(),
        }
    }

    fn start(&mut self, node: &mut Node, index: usize, request: Request, gateway: Option<PeerId>) {
        let conn = &mut self.conns[index];
        let target = match request {
            Request::Connect(target) => target,
            Request::Unsupported(code) => {
                self.stats.failed += 1;
                fail(conn, code);
                return;
            }
        };
        if let Target::Host(host, _) = &target {
            if host.ends_with(".indie") {
                match mesh_target(host, &self.names) {
                    Some((peer, service)) => {
                        conn.phase = Phase::Mesh(Box::new(Mesh {
                            peer,
                            service,
                            channel: None,
                            tried: None,
                        }));
                    }
                    None => {
                        self.stats.failed += 1;
                        fail(conn, reply::ADDRESS_NOT_SUPPORTED);
                    }
                }
                return;
            }
        }
        let Some(gateway) = gateway else {
            self.stats.failed += 1;
            fail(conn, reply::NETWORK_UNREACHABLE);
            return;
        };
        match Tunnel::open(node, gateway, &target) {
            Ok(tunnel) => conn.phase = Phase::Waiting(Box::new(tunnel)),
            Err(error) => {
                self.stats.failed += 1;
                fail(
                    conn,
                    match error {
                        Error::NoPeer => reply::NETWORK_UNREACHABLE,
                        _ => reply::FAILURE,
                    },
                );
            }
        }
    }
}

/// `service.ADDRESS.indie`: the person and the name of the service on the mesh (a double
/// hyphen stands for a slash, so `db--1` is `db/1`). The port the program asks for is ignored.
fn mesh_target(host: &str, names: &[(String, PeerId)]) -> Option<(PeerId, ServiceId)> {
    let rest = host.strip_suffix(".indie")?;
    let (service, address) = rest.rsplit_once('.')?;
    let name = service.replace("--", "/");
    if name.is_empty() || name.len() > 64 {
        return None;
    }
    // An address wins over a petname that looks like one.
    let peer = parse_host(format!("{address}.indie").as_bytes())
        .ok()
        .and_then(|h| h.address.to_peer_id().ok())
        .or_else(|| {
            names
                .iter()
                .find(|(label, _)| label == &address.to_ascii_lowercase())
                .map(|(_, peer)| *peer)
        })?;
    Some((peer, ServiceId::from_name(&name)))
}

/// A petname as one host name label: lower case letters and digits, any other run of characters
/// one hyphen, no hyphen at the ends (`Berit Ö` is `berit`, `Ünal` is `nal`); `None` when nothing
/// is left or it is longer than 63 octets.
pub fn host_label(name: &str) -> Option<String> {
    let mut label = String::new();
    for ch in name.chars().flat_map(char::to_lowercase) {
        if ch.is_ascii_alphanumeric() {
            label.push(ch);
        } else if !label.ends_with('-') && !label.is_empty() {
            label.push('-');
        }
    }
    let label = label.trim_end_matches('-');
    (!label.is_empty() && label.len() <= 63).then(|| label.to_owned())
}

enum Request {
    Connect(Target),
    Unsupported(u8),
}

fn answer(code: u8) -> [u8; 10] {
    [VERSION, code, 0, 1, 0, 0, 0, 0, 0, 0]
}

fn fail(conn: &mut Conn, code: u8) {
    conn.output.extend_from_slice(&answer(code));
    conn.phase = Phase::Closing;
}

fn code_for(status: Status) -> u8 {
    match status {
        Status::Ok => reply::OK,
        Status::Denied => reply::NOT_ALLOWED,
        Status::Unreachable => reply::HOST_UNREACHABLE,
        Status::Busy | Status::Malformed => reply::FAILURE,
        Status::Timeout => reply::TTL_EXPIRED,
    }
}

/// `Ok(Some((used, offered_no_auth)))` once the greeting is complete.
fn parse_greeting(buf: &[u8]) -> Result<Option<(usize, bool)>, ()> {
    if buf.is_empty() {
        return Ok(None);
    }
    if buf[0] != VERSION {
        return Err(());
    }
    if buf.len() < 2 {
        return Ok(None);
    }
    let count = usize::from(buf[1]);
    if buf.len() < 2 + count {
        return Ok(None);
    }
    Ok(Some((2 + count, buf[2..2 + count].contains(&NO_AUTH))))
}

fn parse_request(buf: &[u8]) -> Result<Option<(usize, Request)>, u8> {
    if buf.len() < 4 {
        return Ok(None);
    }
    if buf[0] != VERSION || buf[2] != 0 {
        return Err(reply::FAILURE);
    }
    let port = |at: &[u8]| u16::from_be_bytes([at[0], at[1]]);
    let (target, used) = match buf[3] {
        1 => {
            if buf.len() < 10 {
                return Ok(None);
            }
            let ip = Ipv4Addr::new(buf[4], buf[5], buf[6], buf[7]);
            (Target::Addr((ip, port(&buf[8..10])).into()), 10)
        }
        4 => {
            if buf.len() < 22 {
                return Ok(None);
            }
            let mut octets = [0; 16];
            octets.copy_from_slice(&buf[4..20]);
            (
                Target::Addr((Ipv6Addr::from(octets), port(&buf[20..22])).into()),
                22,
            )
        }
        3 => {
            if buf.len() < 5 {
                return Ok(None);
            }
            let len = usize::from(buf[4]);
            if buf.len() < 5 + len + 2 {
                return Ok(None);
            }
            let host = match std::str::from_utf8(&buf[5..5 + len]) {
                Ok(host) if !host.is_empty() => host.to_ascii_lowercase(),
                _ => return Err(reply::ADDRESS_NOT_SUPPORTED),
            };
            (Target::Host(host, port(&buf[5 + len..])), 5 + len + 2)
        }
        _ => return Err(reply::ADDRESS_NOT_SUPPORTED),
    };
    if buf[1] != 1 {
        return Ok(Some((
            used,
            Request::Unsupported(reply::COMMAND_NOT_SUPPORTED),
        )));
    }
    // The gateway validates the name; an invalid one is refused here already.
    if target.encode().is_err() {
        return Ok(Some((
            used,
            Request::Unsupported(reply::ADDRESS_NOT_SUPPORTED),
        )));
    }
    Ok(Some((used, Request::Connect(target))))
}

/// Reads what is available. True when the local side closed.
fn fill(conn: &mut Conn) -> io::Result<bool> {
    let mut chunk = [0; 512];
    loop {
        if conn.input.len() > 512 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        match conn.stream.read(&mut chunk) {
            Ok(0) => return Ok(true),
            Ok(n) => conn.input.extend_from_slice(&chunk[..n]),
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(false),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

fn flush(conn: &mut Conn) -> io::Result<()> {
    while !conn.output.is_empty() {
        match conn.stream.write(&conn.output) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                conn.output.drain(..n);
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(()),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Moves bytes between the local program and the tunnel.
fn pump(node: &mut Node, stream: &mut TcpStream, relay: &mut Relay) -> Result<bool, ()> {
    let channel = relay.tunnel.channel();
    let mut moved = false;
    let mut chunk = vec![0; CHUNK];

    if !relay.local_eof && relay.up.len() < BUFFER {
        match stream.read(&mut chunk) {
            Ok(0) => relay.local_eof = true,
            Ok(n) => {
                relay.up.extend_from_slice(&chunk[..n]);
                moved = true;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(()),
        }
    }
    if !relay.up.is_empty() {
        match node.send(channel, &relay.up) {
            Ok(n) => {
                relay.up.drain(..n);
                moved |= n > 0;
            }
            Err(Error::WouldBlock) => {}
            Err(_) => return Err(()),
        }
    }
    if relay.local_eof && relay.up.is_empty() && !relay.fin_sent {
        node.finish(channel).map_err(|_| ())?;
        relay.fin_sent = true;
    }

    if !relay.down.is_empty() {
        match stream.write(&relay.down) {
            Ok(n) => {
                relay.down.drain(..n);
                moved |= n > 0;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(_) => return Err(()),
        }
    }
    if !relay.remote_eof && relay.down.len() < BUFFER {
        match node.receive(channel, &mut chunk) {
            Ok(0) => relay.remote_eof = true,
            Ok(n) => {
                relay.down.extend_from_slice(&chunk[..n]);
                moved = true;
            }
            Err(Error::WouldBlock) => {}
            Err(_) => return Err(()),
        }
    }
    if relay.remote_eof && relay.down.is_empty() {
        let _ = stream.shutdown(Shutdown::Write);
    }
    if relay.fin_sent && relay.local_eof && relay.remote_eof && relay.down.is_empty() {
        return Err(());
    }
    Ok(moved)
}

#[cfg(test)]
mod tests;
