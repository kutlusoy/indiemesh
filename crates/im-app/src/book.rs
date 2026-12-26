//! Address book and peer exchange (IM-Routing: address book). The book holds
//! transport endpoints that other nodes mentioned, never identities. A hint
//! is used only by dialing it; the open handshake then learns who answers.

use im_core::identity::PeerId;
use std::{
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::{Duration, Instant},
};

pub const MAX_ENTRIES: usize = 256;
pub const MAX_PER_SOURCE: usize = 32;
pub const MAX_PER_PREFIX: usize = 8;
/// Entries in one exchange frame.
pub const MAX_SHARED: usize = 16;
const MAX_FAILS: u8 = 3;
const RETRY: Duration = Duration::from_secs(120);
/// An endpoint that answered longer ago than this is no longer passed on.
const FRESH: Duration = Duration::from_secs(3 * 24 * 3600);

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Endpoint {
    pub addr: SocketAddr,
    pub udp: bool,
}

impl Endpoint {
    /// The form `connect` takes: `host:port` is TCP, `udp:host:port` is UDP.
    pub fn text(&self) -> String {
        if self.udp {
            format!("udp:{}", self.addr)
        } else {
            self.addr.to_string()
        }
    }
}

/// Whether an address can be reached from the internet at large.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let o = ip.octets();
            !(ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified()
                || ip.is_broadcast()
                || ip.is_multicast()
                || ip.is_documentation()
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || o[0] == 0)
        }
        IpAddr::V6(ip) => {
            let s = ip.segments();
            !(ip.is_loopback()
                || ip.is_unspecified()
                || ip.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80)
        }
    }
}

fn never(ip: IpAddr) -> bool {
    ip.is_unspecified() || ip.is_multicast()
}

type Prefix = (bool, [u8; 2]);

fn prefix(ip: IpAddr) -> Prefix {
    match ip {
        IpAddr::V4(ip) => (false, [ip.octets()[0], ip.octets()[1]]),
        IpAddr::V6(ip) => (true, [ip.octets()[0], ip.octets()[1]]),
    }
}

fn seed() -> u64 {
    let mut bytes = [0u8; 8];
    let _ = getrandom::fill(&mut bytes);
    u64::from_le_bytes(bytes) | 1
}

struct Entry {
    endpoint: Endpoint,
    source: Option<PeerId>,
    /// The identity that announced this endpoint as its own (a signed service record, or a
    /// neighbour naming its own port): a dial expects exactly that identity.
    owner: Option<PeerId>,
    seen: Instant,
    ok: Option<Instant>,
    fails: u8,
    tried: Option<Instant>,
}

pub struct Book {
    entries: Vec<Entry>,
    retry: Duration,
    rng: u64,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
            retry: RETRY,
            rng: seed(),
        }
    }
}

impl Book {
    /// How long an endpoint rests after a dial (tests shorten it).
    pub fn set_retry(&mut self, retry: Duration) {
        self.retry = retry;
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Takes one hint from `source`. `lan` says the source itself is on a
    /// private network: only then may it name private addresses, so a peer on
    /// the internet cannot make this node probe a home network.
    pub fn learn(&mut self, source: PeerId, endpoint: Endpoint, lan: bool, now: Instant) -> bool {
        self.take(source, None, endpoint, lan, now)
    }

    /// Like `learn`, for an endpoint that `owner` announced as its own. Only that identity may
    /// verify it. Two identities naming the same endpoint get one entry each.
    pub fn learn_owned(
        &mut self,
        owner: PeerId,
        endpoint: Endpoint,
        lan: bool,
        now: Instant,
    ) -> bool {
        self.take(owner, Some(owner), endpoint, lan, now)
    }

    fn take(
        &mut self,
        source: PeerId,
        owner: Option<PeerId>,
        endpoint: Endpoint,
        lan: bool,
        now: Instant,
    ) -> bool {
        let ip = endpoint.addr.ip();
        if endpoint.addr.port() == 0 || never(ip) || (!lan && !is_public(ip)) {
            return false;
        }
        let same = |e: &Entry| e.endpoint == endpoint && (owner.is_none() || e.owner == owner);
        if let Some(entry) = self.entries.iter_mut().find(|e| same(e)) {
            entry.seen = now;
            return true;
        }
        // An unowned hint that is claimed now gets its owner.
        if let Some(entry) = owner.and_then(|_| {
            self.entries
                .iter_mut()
                .find(|e| e.endpoint == endpoint && e.owner.is_none())
        }) {
            entry.owner = owner;
            entry.seen = now;
            return true;
        }
        let from_source = self
            .entries
            .iter()
            .filter(|e| e.source == Some(source))
            .count();
        let in_prefix = self
            .entries
            .iter()
            .filter(|e| prefix(e.endpoint.addr.ip()) == prefix(ip))
            .count();
        if from_source >= MAX_PER_SOURCE || in_prefix >= MAX_PER_PREFIX {
            return false;
        }
        if self.entries.len() >= MAX_ENTRIES && !self.evict() {
            return false;
        }
        self.entries.push(Entry {
            endpoint,
            source: Some(source),
            owner,
            seen: now,
            ok: None,
            fails: 0,
            tried: None,
        });
        true
    }

    /// Frees one slot: the unverified entry that failed most, else the oldest.
    fn evict(&mut self) -> bool {
        let victim = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| e.ok.is_none())
            .min_by_key(|(_, e)| (std::cmp::Reverse(e.fails), e.seen))
            .map(|(i, _)| i);
        match victim {
            Some(i) => {
                self.entries.swap_remove(i);
                true
            }
            None => false,
        }
    }

    /// A handshake with this endpoint worked. True if it was not verified
    /// before, which is news for the neighbours.
    pub fn mark_ok(&mut self, endpoint: Endpoint, now: Instant) -> bool {
        self.mark_ok_for(endpoint, None, now)
    }

    /// The same for a dial that expected `owner` and met it: only the announcer verifies.
    pub fn mark_ok_for(&mut self, endpoint: Endpoint, owner: Option<PeerId>, now: Instant) -> bool {
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|e| e.endpoint == endpoint && e.owner == owner)
        {
            let news = entry.ok.is_none();
            entry.ok = Some(now);
            entry.fails = 0;
            return news;
        }
        let ip = endpoint.addr.ip();
        if never(ip) || self.entries.len() >= MAX_ENTRIES && !self.evict() {
            return false;
        }
        self.entries.push(Entry {
            endpoint,
            source: None,
            owner,
            seen: now,
            ok: Some(now),
            fails: 0,
            tried: Some(now),
        });
        true
    }

    /// A dial failed; after a few failures the entry is forgotten.
    pub fn mark_fail(&mut self, endpoint: Endpoint, now: Instant) {
        self.mark_fail_for(endpoint, None, now);
    }

    pub fn mark_fail_for(&mut self, endpoint: Endpoint, owner: Option<PeerId>, now: Instant) {
        if let Some(i) = self
            .entries
            .iter()
            .position(|e| e.endpoint == endpoint && e.owner == owner)
        {
            let entry = &mut self.entries[i];
            entry.fails += 1;
            entry.tried = Some(now);
            if entry.fails >= MAX_FAILS {
                self.entries.swap_remove(i);
            }
        }
    }

    fn random(&mut self) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng
    }

    /// What to tell a neighbour: a random sample of the endpoints that
    /// answered recently (so what is known spreads evenly and not only the
    /// newest), with their age in minutes. Private ones only to a neighbour
    /// on a private network.
    pub fn share(&mut self, lan: bool, now: Instant) -> Vec<(Endpoint, u16)> {
        let mut verified: Vec<(Instant, Endpoint)> = self
            .entries
            .iter()
            .filter_map(|e| Some((e.ok?, e.endpoint)))
            .filter(|(at, e)| {
                now.saturating_duration_since(*at) < FRESH && (lan || is_public(e.addr.ip()))
            })
            .collect();
        let take = verified.len().min(MAX_SHARED);
        for i in 0..take {
            let j = i + (self.random() % (verified.len() - i) as u64) as usize;
            verified.swap(i, j);
        }
        verified
            .into_iter()
            .take(take)
            .map(|(at, e)| {
                let minutes = now.saturating_duration_since(at).as_secs() / 60;
                (e, minutes.min(u64::from(u16::MAX)) as u16)
            })
            .collect()
    }

    /// The endpoints worth keeping across a restart: those that answered.
    pub fn verified(&self) -> Vec<Endpoint> {
        self.entries
            .iter()
            .filter(|e| e.ok.is_some())
            .map(|e| e.endpoint)
            .collect()
    }

    /// The same with the identity each one answered as, for the file that survives a restart.
    pub fn kept(&self) -> Vec<(Endpoint, Option<PeerId>)> {
        self.entries
            .iter()
            .filter(|e| e.ok.is_some())
            .map(|e| (e.endpoint, e.owner))
            .collect()
    }

    /// Puts back an endpoint that answered before the restart. It counts as
    /// verified but old, so it is tried first and passed on only while fresh.
    pub fn restore(&mut self, endpoint: Endpoint, now: Instant) {
        self.restore_owned(endpoint, None, now);
    }

    /// Like `restore`, for an endpoint that answered as `owner`: it is dialled for that identity
    /// again and counts as verified only if it answers as that identity.
    pub fn restore_owned(&mut self, endpoint: Endpoint, owner: Option<PeerId>, now: Instant) {
        if endpoint.addr.port() == 0
            || never(endpoint.addr.ip())
            || self.entries.len() >= MAX_ENTRIES
        {
            return;
        }
        if self
            .entries
            .iter()
            .any(|e| e.endpoint == endpoint && e.owner == owner)
        {
            return;
        }
        self.entries.push(Entry {
            endpoint,
            source: None,
            owner,
            seen: now,
            ok: Some(
                now.checked_sub(Duration::from_secs(24 * 3600))
                    .unwrap_or(now),
            ),
            fails: 0,
            tried: None,
        });
    }

    /// The next endpoint worth a dial: not tried lately, not an address that is
    /// connected already (either port of it), and preferably in a network prefix the node has no
    /// neighbour in yet, so the mesh does not form clusters.
    /// With `far_only` only an endpoint in a network prefix without any
    /// neighbour qualifies: the long links that join clusters.
    pub fn next_dial(
        &mut self,
        connected: &[SocketAddr],
        now: Instant,
        far_only: bool,
    ) -> Option<Endpoint> {
        self.next_target(connected, now, far_only).map(|t| t.0)
    }

    /// Like `next_dial`, with the identity that announced the endpoint, if any.
    pub fn next_target(
        &mut self,
        connected: &[SocketAddr],
        now: Instant,
        far_only: bool,
    ) -> Option<(Endpoint, Option<PeerId>)> {
        let used: Vec<Prefix> = connected.iter().map(|a| prefix(a.ip())).collect();
        let best = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.tried
                    .is_none_or(|at| now.saturating_duration_since(at) >= self.retry)
                    && !connected.contains(&e.endpoint.addr)
                    && !(far_only && used.contains(&prefix(e.endpoint.addr.ip())))
            })
            .min_by_key(|(_, e)| {
                (
                    used.contains(&prefix(e.endpoint.addr.ip())),
                    e.ok.is_none(),
                    e.fails,
                )
            })
            .map(|(i, _)| i)?;
        self.entries[best].tried = Some(now);
        Some((self.entries[best].endpoint, self.entries[best].owner))
    }
}

/// The content of an exchange frame: the sender's own listening ports (the
/// receiver pairs them with the address it sees the sender at) and up to
/// `MAX_SHARED` endpoints with their age in minutes.
#[derive(Debug, Eq, PartialEq)]
pub struct Payload {
    pub tcp_port: u16,
    pub udp_port: u16,
    pub entries: Vec<(Endpoint, u16)>,
    /// The address the sender sees the receiver at, so that the receiver learns its own public
    /// address (IM-Routing: endpoints on the air). Only sent when that address is public.
    pub seen: Option<IpAddr>,
    /// Whether the sender could open a connection to the listening port of the receiver, at the
    /// address it sees the receiver at (the answer to the port of an earlier payload).
    pub reach: Option<bool>,
}

const T_TCP4: u8 = 1;
const T_UDP4: u8 = 2;
const T_TCP6: u8 = 3;
const T_UDP6: u8 = 4;
const T_SEEN4: u8 = 0x10;
const T_SEEN6: u8 = 0x11;
const T_OPEN: u8 = 0x12;
const T_CLOSED: u8 = 0x13;

impl Payload {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(5 + self.entries.len() * 9);
        out.extend_from_slice(&self.tcp_port.to_be_bytes());
        out.extend_from_slice(&self.udp_port.to_be_bytes());
        let entries = &self.entries[..self.entries.len().min(MAX_SHARED)];
        out.push(entries.len() as u8);
        for (endpoint, age) in entries {
            match endpoint.addr.ip() {
                IpAddr::V4(ip) => {
                    out.push(if endpoint.udp { T_UDP4 } else { T_TCP4 });
                    out.extend_from_slice(&ip.octets());
                }
                IpAddr::V6(ip) => {
                    out.push(if endpoint.udp { T_UDP6 } else { T_TCP6 });
                    out.extend_from_slice(&ip.octets());
                }
            }
            out.extend_from_slice(&endpoint.addr.port().to_be_bytes());
            out.extend_from_slice(&age.to_be_bytes());
        }
        match self.seen {
            Some(IpAddr::V4(ip)) => {
                out.push(T_SEEN4);
                out.extend_from_slice(&ip.octets());
            }
            Some(IpAddr::V6(ip)) => {
                out.push(T_SEEN6);
                out.extend_from_slice(&ip.octets());
            }
            None => {}
        }
        match self.reach {
            Some(true) => out.push(T_OPEN),
            Some(false) => out.push(T_CLOSED),
            None => {}
        }
        out
    }

    /// Like `encode`, for a link whose frames carry at most `limit` octets: entries are left out
    /// from the end until it fits, then the optional parts (`seen`, `reach`), so that the ports
    /// of the sender always arrive. Fewer than five octets fit nothing.
    pub fn encode_within(&self, limit: usize) -> Vec<u8> {
        let mut shorter = Payload {
            tcp_port: self.tcp_port,
            udp_port: self.udp_port,
            entries: self.entries[..self.entries.len().min(MAX_SHARED)].to_vec(),
            seen: self.seen,
            reach: self.reach,
        };
        loop {
            let bytes = shorter.encode();
            if bytes.len() <= limit {
                return bytes;
            }
            if shorter.entries.pop().is_some() {
                continue;
            }
            if shorter.seen.take().is_some() || shorter.reach.take().is_some() {
                continue;
            }
            return bytes;
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let head = bytes.get(..5)?;
        let count = usize::from(head[4]);
        if count > MAX_SHARED {
            return None;
        }
        let mut at = 5;
        let mut entries = Vec::with_capacity(count);
        for _ in 0..count {
            let tag = *bytes.get(at)?;
            at += 1;
            let (ip, udp) = match tag {
                T_TCP4 | T_UDP4 => {
                    let octets: [u8; 4] = bytes.get(at..at + 4)?.try_into().ok()?;
                    at += 4;
                    (IpAddr::V4(Ipv4Addr::from(octets)), tag == T_UDP4)
                }
                T_TCP6 | T_UDP6 => {
                    let octets: [u8; 16] = bytes.get(at..at + 16)?.try_into().ok()?;
                    at += 16;
                    (IpAddr::V6(Ipv6Addr::from(octets)), tag == T_UDP6)
                }
                _ => return None,
            };
            let port = u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?);
            let age = u16::from_be_bytes(bytes.get(at + 2..at + 4)?.try_into().ok()?);
            at += 4;
            entries.push((
                Endpoint {
                    addr: SocketAddr::new(ip, port),
                    udp,
                },
                age,
            ));
        }
        let seen = match bytes.get(at) {
            Some(&T_SEEN4) => {
                let octets: [u8; 4] = bytes.get(at + 1..at + 5)?.try_into().ok()?;
                at += 5;
                Some(IpAddr::V4(Ipv4Addr::from(octets)))
            }
            Some(&T_SEEN6) => {
                let octets: [u8; 16] = bytes.get(at + 1..at + 17)?.try_into().ok()?;
                at += 17;
                Some(IpAddr::V6(Ipv6Addr::from(octets)))
            }
            _ => None,
        };
        let reach = match bytes.get(at) {
            Some(&T_OPEN) => {
                at += 1;
                Some(true)
            }
            Some(&T_CLOSED) => {
                at += 1;
                Some(false)
            }
            _ => None,
        };
        if at != bytes.len() {
            return None;
        }
        Some(Self {
            tcp_port: u16::from_be_bytes([head[0], head[1]]),
            udp_port: u16::from_be_bytes([head[2], head[3]]),
            entries,
            seen,
            reach,
        })
    }
}

#[cfg(test)]
mod tests;
