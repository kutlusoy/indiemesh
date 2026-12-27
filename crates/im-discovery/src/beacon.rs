//! Beacons (IM-Architecture: scope): a node says "I am here" at regular intervals
//! on every link it has, and listens for the same from others. A beacon is
//! twelve octets, unsigned and anonymous: it carries no identity, only what is
//! needed to start a handshake. It is a hint; the handshake decides who is
//! there. Forging one can only make a node try to connect, which the node's
//! own limits bound.
//!
//! The IP carrier is a UDP datagram to the broadcast address of every
//! interface (IPv4) and to the all-nodes group `ff02::1` of every interface with a link-local IPv6
//! address, on the port after the IPv4 one, so cable and Wi-Fi use the same code. Radio carriers send the
//! same twelve octets as a broadcast frame (IM-Radio: radio).

use std::{
    io,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, SocketAddrV6, UdpSocket},
    time::{Duration, Instant},
    vec::Vec,
};

pub const LEN: usize = 12;
pub const DEFAULT_PORT: u16 = 47475;
const MAGIC: [u8; 2] = *b"IB";
const VERSION: u8 = 1;

pub const RELAY: u8 = 1;
pub const GATEWAY: u8 = 2;
pub const SERVICES: u8 = 4;
const KNOWN_CAPS: u8 = RELAY | GATEWAY | SERVICES;

/// What a beacon says. `nonce` is random per start: it lets a node ignore its
/// own beacon and links nothing to an identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Beacon {
    pub caps: u8,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub nonce: [u8; 4],
}

impl Beacon {
    pub fn encode(&self) -> [u8; LEN] {
        let mut out = [0; LEN];
        out[..2].copy_from_slice(&MAGIC);
        out[2] = VERSION;
        out[3] = self.caps;
        out[4..6].copy_from_slice(&self.tcp_port.to_be_bytes());
        out[6..8].copy_from_slice(&self.udp_port.to_be_bytes());
        out[8..].copy_from_slice(&self.nonce);
        out
    }

    /// Strict: exact length, magic, version, no unknown capability bits and
    /// at least one port.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != LEN || bytes[..2] != MAGIC || bytes[2] != VERSION {
            return None;
        }
        let caps = bytes[3];
        let tcp_port = u16::from_be_bytes([bytes[4], bytes[5]]);
        let udp_port = u16::from_be_bytes([bytes[6], bytes[7]]);
        if caps & !KNOWN_CAPS != 0 || (tcp_port == 0 && udp_port == 0) {
            return None;
        }
        Some(Self {
            caps,
            tcp_port,
            udp_port,
            nonce: bytes[8..].try_into().ok()?,
        })
    }
}

/// A neighbour that was heard: where to connect and what it offers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Heard {
    pub ip: IpAddr,
    /// The interface of a link-local IPv6 address, else 0.
    pub scope: u32,
    pub caps: u8,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub nonce: [u8; 4],
}

impl Heard {
    fn at(&self, port: u16) -> SocketAddr {
        match self.ip {
            IpAddr::V6(ip) => SocketAddr::V6(SocketAddrV6::new(ip, port, 0, self.scope)),
            ip => SocketAddr::new(ip, port),
        }
    }

    pub fn udp(&self) -> Option<SocketAddr> {
        (self.udp_port != 0).then(|| self.at(self.udp_port))
    }

    pub fn tcp(&self) -> Option<SocketAddr> {
        (self.tcp_port != 0).then(|| self.at(self.tcp_port))
    }

    /// The neighbour offers to be a way to the internet.
    pub fn gateway(&self) -> bool {
        self.caps & GATEWAY != 0
    }
}

/// A source that may send a beacon over IPv6: a link-local address (`fe80::/10`).
fn link_local(ip: &Ipv6Addr) -> bool {
    ip.segments()[0] & 0xffc0 == 0xfe80
}

/// The group every IPv6 node on a link listens to.
const ALL_NODES: Ipv6Addr = Ipv6Addr::new(0xff02, 0, 0, 0, 0, 0, 0, 1);

#[derive(Clone, Debug)]
pub struct Config {
    /// The port beacons are sent to and received on.
    pub port: u16,
    /// Where to send; empty means the broadcast address of every interface
    /// that qualifies (tests give explicit targets).
    pub targets: Vec<SocketAddr>,
    /// Interval while few neighbours are known, and when enough are.
    pub busy_interval: Duration,
    pub quiet_interval: Duration,
    /// How long a heard neighbour stays in the list.
    pub lifetime: Duration,
    pub max_heard: usize,
    /// Datagrams read per `poll`, so a flood cannot hold the loop.
    pub max_per_poll: usize,
    /// Also beacon over IPv6 link-local, on `port + 1` (not when `port` is 0).
    pub v6: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: DEFAULT_PORT,
            targets: Vec::new(),
            busy_interval: Duration::from_secs(5),
            quiet_interval: Duration::from_secs(60),
            lifetime: Duration::from_secs(180),
            max_heard: 64,
            max_per_poll: 16,
            v6: true,
        }
    }
}

pub struct Beacons {
    config: Config,
    me: Beacon,
    socket: UdpSocket,
    /// The IPv6 socket, when the host has one that can be used.
    socket6: Option<UdpSocket>,
    last_sent: Option<Instant>,
    quiet: bool,
    heard: Vec<(Heard, Instant)>,
}

/// The interfaces that have a link-local IPv6 address, by index.
fn interfaces6() -> Vec<u32> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for interface in interfaces {
        if let (if_addrs::IfAddr::V6(v6), Some(index)) = (&interface.addr, interface.index) {
            if link_local(&v6.ip) && !out.contains(&index) {
                out.push(index);
            }
        }
    }
    out
}

fn interface_targets(port: u16) -> Vec<SocketAddr> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for interface in interfaces {
        let if_addrs::IfAddr::V4(v4) = interface.addr else {
            continue;
        };
        let broadcast = v4.broadcast;
        if v4.ip.is_loopback() || v4.ip.is_unspecified() || !(8..=30).contains(&v4.prefixlen) {
            continue;
        }
        if let Some(b) = broadcast.filter(|b| *b != Ipv4Addr::UNSPECIFIED) {
            let target = SocketAddr::new(IpAddr::V4(b), port);
            if !out.contains(&target) {
                out.push(target);
            }
        }
    }
    out
}

impl Beacons {
    /// Opens the beacon port. `nonce` must be random. Fails when the port is
    /// taken (one node per host) or no socket can be made.
    pub fn start(
        config: Config,
        caps: u8,
        tcp_port: u16,
        udp_port: u16,
        nonce: [u8; 4],
    ) -> io::Result<Self> {
        let socket = UdpSocket::bind(SocketAddr::from(([0, 0, 0, 0], config.port)))?;
        socket.set_nonblocking(true)?;
        socket.set_broadcast(true)?;
        let socket6 = (config.v6 && config.port != 0)
            .then(|| {
                UdpSocket::bind(SocketAddr::from(([0u16; 8], config.port.wrapping_add(1)))).ok()
            })
            .flatten()
            .filter(|s| s.set_nonblocking(true).is_ok());
        Ok(Self {
            config,
            me: Beacon {
                caps: caps & KNOWN_CAPS,
                tcp_port,
                udp_port,
                nonce,
            },
            socket,
            socket6,
            last_sent: None,
            quiet: false,
            heard: Vec::new(),
        })
    }

    pub fn nonce(&self) -> [u8; 4] {
        self.me.nonce
    }

    pub fn port(&self) -> io::Result<u16> {
        Ok(self.socket.local_addr()?.port())
    }

    pub fn set_caps(&mut self, caps: u8) {
        self.me.caps = caps & KNOWN_CAPS;
    }

    /// Enough neighbours are known: beacon slowly.
    pub fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
    }

    pub fn heard(&self) -> impl Iterator<Item = &Heard> {
        self.heard.iter().map(|(h, _)| h)
    }

    /// Sends when due, reads what arrived and returns the neighbours that
    /// are new in the list (a refreshed one is not new).
    pub fn poll(&mut self, now: Instant) -> Vec<Heard> {
        let interval = if self.quiet {
            self.config.quiet_interval
        } else {
            self.config.busy_interval
        };
        if self
            .last_sent
            .is_none_or(|at| now.duration_since(at) >= interval)
        {
            self.last_sent = Some(now);
            let targets = if self.config.targets.is_empty() {
                interface_targets(self.config.port)
            } else {
                self.config.targets.clone()
            };
            let packet = self.me.encode();
            for target in targets {
                let _ = self.socket.send_to(&packet, target);
            }
            if let Some(socket) = &self.socket6 {
                let port = self.config.port.wrapping_add(1);
                for index in interfaces6() {
                    // Joining again is refused when it is done already; that is fine.
                    let _ = socket.join_multicast_v6(&ALL_NODES, index);
                    let _ = socket.send_to(&packet, SocketAddrV6::new(ALL_NODES, port, 0, index));
                }
            }
        }
        let lifetime = self.config.lifetime;
        self.heard
            .retain(|(_, at)| now.duration_since(*at) < lifetime);
        let mut fresh = Vec::new();
        let mut buffer = [0u8; 64];
        for turn in 0..2 * self.config.max_per_poll {
            let socket = if turn % 2 == 0 {
                Some(&self.socket)
            } else {
                self.socket6.as_ref()
            };
            let Some(Ok((n, from))) = socket.map(|s| s.recv_from(&mut buffer)) else {
                continue;
            };
            let scope = match from {
                SocketAddr::V6(v6) if link_local(v6.ip()) => v6.scope_id(),
                SocketAddr::V6(_) => continue,
                SocketAddr::V4(_) => 0,
            };
            let Some(beacon) = Beacon::decode(&buffer[..n]) else {
                continue;
            };
            if beacon.nonce == self.me.nonce {
                continue;
            }
            let heard = Heard {
                ip: from.ip(),
                scope,
                caps: beacon.caps,
                tcp_port: beacon.tcp_port,
                udp_port: beacon.udp_port,
                nonce: beacon.nonce,
            };
            if let Some(entry) = self
                .heard
                .iter_mut()
                .find(|(h, _)| h.ip == heard.ip && h.scope == heard.scope && h.nonce == heard.nonce)
            {
                *entry = (heard, now);
            } else {
                if self.heard.len() >= self.config.max_heard {
                    // The oldest entry makes room: a flood cannot grow the list.
                    if let Some(oldest) = (0..self.heard.len()).min_by_key(|i| self.heard[*i].1) {
                        self.heard.swap_remove(oldest);
                    }
                }
                self.heard.push((heard, now));
                fresh.push(heard);
            }
        }
        fresh
    }
}

#[cfg(test)]
mod tests;
