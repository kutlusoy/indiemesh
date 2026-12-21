//! A listener that serves many unknown sources on one unconnected UDP socket
//! with the open handshake (IM-0036 section 6).
//!
//! A first message is answered by a stateless Retry. State exists only for
//! sources that proved they receive at their address, and it is bounded:
//! handshakes expire quickly, sessions expire when idle, and a stranger can
//! never push out an established session.

use super::{address_bytes, entropy, unix_ms, UdpError};
use im_core::identity::{IdentityKey, PeerId};
use im_session::{
    datagram::{DatagramError, Flight, Session, MAX_RECORD},
    open::{
        cookie::{CookieGate, PREFIX_LEN},
        datagram::{AwaitInitiatorProof, Mode, Responder},
        PROOF_RECORD_LEN, SECOND_LEN, THIRD_LEN,
    },
    FIRST_LEN,
};
use std::{
    boxed::Box,
    collections::HashMap,
    io,
    net::{SocketAddr, UdpSocket},
    time::{Duration, Instant},
    vec,
    vec::Vec,
};

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub mtu: usize,
    pub max_sessions: usize,
    pub max_handshakes: usize,
    pub handshake_timeout: Duration,
    pub idle_timeout: Duration,
    /// Datagrams read per `poll`, so one busy source cannot starve the caller.
    pub max_datagrams_per_poll: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            mtu: 1200,
            max_sessions: 64,
            max_handshakes: 32,
            handshake_timeout: Duration::from_secs(5),
            idle_timeout: Duration::from_secs(120),
            max_datagrams_per_poll: 64,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// A source completed the handshake and passed the policy.
    Accepted { peer: PeerId, address: SocketAddr },
    /// An authenticated datagram of an established session.
    Datagram { peer: PeerId, data: Vec<u8> },
    /// The session ended without traffic for the idle timeout.
    Expired { peer: PeerId },
}

enum Stage {
    Third(Box<Responder>),
    Proof(AwaitInitiatorProof),
}

struct Pending {
    stage: Stage,
    second: [u8; SECOND_LEN],
    started: Instant,
}

struct Active {
    session: Session,
    peer: PeerId,
    last: Instant,
    /// The responder proof, kept until the peer sends its first record, so a
    /// lost proof can be repeated when the initiator retransmits.
    proof: Option<Unconfirmed>,
}

struct Unconfirmed {
    record: [u8; PROOF_RECORD_LEN],
    since: Instant,
    repeats: usize,
}

/// A repeated proof answers a datagram of at most 118 octets with 118 octets.
const MAX_PROOF_REPEATS: usize = 4;

enum Entry {
    Pending(Box<Pending>),
    Active(Box<Active>),
}

pub struct UdpListener {
    socket: UdpSocket,
    identity: IdentityKey,
    gate: CookieGate,
    config: Config,
    entries: HashMap<SocketAddr, Entry>,
    by_peer: HashMap<PeerId, SocketAddr>,
    pending: usize,
}

impl UdpListener {
    pub fn new(
        socket: UdpSocket,
        identity: IdentityKey,
        gate: CookieGate,
        config: Config,
    ) -> Result<Self, UdpError> {
        if config.mtu < PROOF_RECORD_LEN
            || config.mtu > MAX_RECORD
            || config.max_sessions == 0
            || config.max_handshakes == 0
            || config.max_datagrams_per_poll == 0
        {
            return Err(UdpError::InvalidMtu);
        }
        socket.set_nonblocking(false)?;
        Ok(Self {
            socket,
            identity,
            gate,
            config,
            entries: HashMap::new(),
            by_peer: HashMap::new(),
            pending: 0,
        })
    }

    pub fn local_addr(&self) -> io::Result<SocketAddr> {
        self.socket.local_addr()
    }

    pub fn sessions(&self) -> usize {
        self.by_peer.len()
    }

    /// Handshakes that passed address validation and are not finished.
    pub fn handshakes(&self) -> usize {
        self.pending
    }

    pub fn address_of(&self, peer: PeerId) -> Option<SocketAddr> {
        self.by_peer.get(&peer).copied()
    }

    /// Receives for about `timeout` and returns what happened. `policy`
    /// decides on each authenticated initiator before this node signs; a
    /// refusal sends no reply.
    pub fn poll<F>(&mut self, timeout: Duration, mut policy: F) -> Result<Vec<Event>, UdpError>
    where
        F: FnMut(PeerId, SocketAddr) -> bool,
    {
        let mut events = Vec::new();
        self.expire(Instant::now(), &mut events);
        let mut buffer = vec![0u8; self.config.mtu + 1];
        let mut wait = timeout.max(Duration::from_millis(1));
        for _ in 0..self.config.max_datagrams_per_poll {
            self.socket.set_read_timeout(Some(wait))?;
            let (n, from) = match self.socket.recv_from(&mut buffer) {
                Ok(received) => received,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock
                            | io::ErrorKind::TimedOut
                            | io::ErrorKind::Interrupted
                    ) =>
                {
                    break
                }
                // Windows reports ICMP errors and truncated datagrams on receive.
                Err(error) if error.kind() == io::ErrorKind::ConnectionReset => continue,
                #[cfg(windows)]
                Err(error) if error.raw_os_error() == Some(10040) => continue,
                Err(error) => return Err(error.into()),
            };
            wait = Duration::from_millis(1);
            if n > self.config.mtu {
                continue;
            }
            self.handle(from, &buffer[..n], Instant::now(), &mut policy, &mut events);
        }
        self.expire(Instant::now(), &mut events);
        Ok(events)
    }

    /// Sends one datagram to an established peer.
    pub fn send(&mut self, peer: PeerId, data: &[u8]) -> Result<(), UdpError> {
        let address = *self.by_peer.get(&peer).ok_or(UdpError::Timeout)?;
        let Some(Entry::Active(active)) = self.entries.get_mut(&address) else {
            return Err(UdpError::Timeout);
        };
        let mut packet = [0; MAX_RECORD];
        let n = active.session.seal(data, self.config.mtu, &mut packet)?;
        self.socket.send_to(&packet[..n], address)?;
        Ok(())
    }

    /// Forgets a session; the peer must handshake again.
    pub fn close(&mut self, peer: PeerId) {
        if let Some(address) = self.by_peer.remove(&peer) {
            self.entries.remove(&address);
        }
    }

    fn expire(&mut self, now: Instant, events: &mut Vec<Event>) {
        let config = self.config;
        let mut gone = Vec::new();
        for (address, entry) in &self.entries {
            match entry {
                Entry::Pending(p) if now.duration_since(p.started) >= config.handshake_timeout => {
                    gone.push((*address, None));
                }
                Entry::Active(a) if now.duration_since(a.last) >= config.idle_timeout => {
                    gone.push((*address, Some(a.peer)));
                }
                _ => {}
            }
        }
        for (address, peer) in gone {
            self.entries.remove(&address);
            match peer {
                Some(peer) => {
                    self.by_peer.remove(&peer);
                    events.push(Event::Expired { peer });
                }
                None => self.pending -= 1,
            }
        }
    }

    fn reply(&self, address: SocketAddr, packet: &[u8]) {
        // A lost reply is the same as a lost datagram.
        let _ = self.socket.send_to(packet, address);
    }

    fn handle<F>(
        &mut self,
        from: SocketAddr,
        packet: &[u8],
        now: Instant,
        policy: &mut F,
        events: &mut Vec<Event>,
    ) where
        F: FnMut(PeerId, SocketAddr) -> bool,
    {
        match self.entries.remove(&from) {
            Some(Entry::Active(mut active)) => {
                let mut out = vec![0; packet.len()];
                match active.session.open(packet, &mut out) {
                    Ok(n) => {
                        active.last = now;
                        active.proof = None;
                        out.truncate(n);
                        events.push(Event::Datagram {
                            peer: active.peer,
                            data: out,
                        });
                        self.entries.insert(from, Entry::Active(active));
                        return;
                    }
                    Err(DatagramError::Replay(_)) => {
                        self.entries.insert(from, Entry::Active(active));
                        return;
                    }
                    Err(_) => {
                        // Not a record of this session. While the peer has
                        // not confirmed, it may be a retransmission.
                        let unconfirmed = active.proof.as_mut().filter(|proof| {
                            now.duration_since(proof.since) < self.config.handshake_timeout
                        });
                        if let Some(proof) = unconfirmed {
                            if matches!(packet.len(), THIRD_LEN | PROOF_RECORD_LEN)
                                && proof.repeats < MAX_PROOF_REPEATS
                            {
                                proof.repeats += 1;
                                let record = proof.record;
                                self.reply(from, &record);
                            }
                            // A late copy of an earlier flight must not
                            // restart a handshake that just completed.
                            self.entries.insert(from, Entry::Active(active));
                            return;
                        }
                        // It may be a new handshake from the same address.
                        self.entries.insert(from, Entry::Active(active));
                    }
                }
            }
            Some(Entry::Pending(pending)) => {
                self.advance(from, pending, packet, now, policy, events);
                return;
            }
            None => {}
        }
        self.start(from, packet, now);
    }

    /// First message without state, or with a cookie.
    fn start(&mut self, from: SocketAddr, packet: &[u8], now: Instant) {
        let (address, length) = address_bytes(from);
        let address = &address[..length];
        if packet.len() == FIRST_LEN {
            let retry = self.gate.retry(address, unix_ms());
            self.reply(from, &retry);
            return;
        }
        if packet.len() != PREFIX_LEN + FIRST_LEN
            || !self.gate.verify(address, unix_ms(), &packet[..PREFIX_LEN])
            || self.pending >= self.config.max_handshakes
        {
            return;
        }
        let Ok((responder, second)) = Responder::accept(
            &self.identity,
            Mode::Datagram,
            entropy,
            &packet[PREFIX_LEN..],
        ) else {
            return;
        };
        // A valid cookie from the address of an old session starts afresh.
        self.forget(from);
        self.reply(from, &second);
        self.pending += 1;
        self.entries.insert(
            from,
            Entry::Pending(Box::new(Pending {
                stage: Stage::Third(Box::new(responder)),
                second,
                started: now,
            })),
        );
    }

    fn forget(&mut self, address: SocketAddr) {
        match self.entries.remove(&address) {
            Some(Entry::Active(active)) => {
                self.by_peer.remove(&active.peer);
            }
            Some(Entry::Pending(_)) => self.pending -= 1,
            None => {}
        }
    }

    fn advance<F>(
        &mut self,
        from: SocketAddr,
        pending: Box<Pending>,
        packet: &[u8],
        now: Instant,
        policy: &mut F,
        events: &mut Vec<Event>,
    ) where
        F: FnMut(PeerId, SocketAddr) -> bool,
    {
        let (started, second) = (pending.started, pending.second);
        let keep = |stage| {
            Entry::Pending(Box::new(Pending {
                stage,
                second,
                started,
            }))
        };
        match pending.stage {
            Stage::Third(responder) => {
                if packet.len() != THIRD_LEN {
                    // A repeated first message means the second was lost.
                    let (address, length) = address_bytes(from);
                    if packet.len() == PREFIX_LEN + FIRST_LEN
                        && self
                            .gate
                            .verify(&address[..length], unix_ms(), &packet[..PREFIX_LEN])
                    {
                        self.reply(from, &second);
                    }
                    self.entries.insert(from, keep(Stage::Third(responder)));
                    return;
                }
                match (*responder).receive_flight(packet) {
                    Flight::Accepted(next) => {
                        self.entries.insert(from, keep(Stage::Proof(next)));
                    }
                    Flight::Discard(previous, _) => {
                        self.entries
                            .insert(from, keep(Stage::Third(Box::new(previous))));
                    }
                    Flight::Fatal(_) => self.pending -= 1,
                }
            }
            Stage::Proof(waiting) => {
                if packet.len() != PROOF_RECORD_LEN {
                    self.entries.insert(from, keep(Stage::Proof(waiting)));
                    return;
                }
                match waiting.receive_flight(packet) {
                    Flight::Accepted(authenticated) => {
                        self.pending -= 1;
                        self.finish(from, authenticated, now, policy, events);
                    }
                    Flight::Discard(previous, _) => {
                        self.entries.insert(from, keep(Stage::Proof(previous)));
                    }
                    Flight::Fatal(_) => self.pending -= 1,
                }
            }
        }
    }

    fn finish<F>(
        &mut self,
        from: SocketAddr,
        authenticated: im_session::open::datagram::PendingResponder,
        now: Instant,
        policy: &mut F,
        events: &mut Vec<Event>,
    ) where
        F: FnMut(PeerId, SocketAddr) -> bool,
    {
        let peer = authenticated.peer();
        let replaces = self.by_peer.get(&peer).copied();
        let room = self.by_peer.len() - usize::from(replaces.is_some()) < self.config.max_sessions;
        if !room || !policy(peer, from) {
            return;
        }
        let Ok((session, proof)) = authenticated.admit(&self.identity) else {
            return;
        };
        if let Some(old) = replaces {
            self.forget(old);
        }
        self.reply(from, &proof);
        self.by_peer.insert(peer, from);
        self.entries.insert(
            from,
            Entry::Active(Box::new(Active {
                session,
                peer,
                last: now,
                proof: Some(Unconfirmed {
                    record: proof,
                    since: now,
                    repeats: 0,
                }),
            })),
        );
        events.push(Event::Accepted {
            peer,
            address: from,
        });
    }
}

#[cfg(test)]
mod tests;
