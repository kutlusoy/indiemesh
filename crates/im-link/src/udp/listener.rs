//! A listener that serves many unknown sources on one unconnected UDP socket
//! with the open handshake (IM-Links: open handshake).
//!
//! A first message is answered by a stateless Retry. State exists only for
//! sources that proved they receive at their address, and it is bounded:
//! handshakes expire quickly, sessions expire when idle, and a stranger can
//! never push out an established session.

use super::{
    address_bytes, entropy,
    stream::{Received, RecordStream},
    unix_ms, UdpError,
};
use im_core::identity::{IdentityKey, PeerId};
use im_session::open::FIRST_PSK_LEN;
use im_session::{
    datagram::{DatagramError, Flight, Session, MAX_RECORD},
    open::{
        cookie::{CookieGate, PREFIX_LEN},
        datagram::{AwaitInitiatorProof, Mode, Responder},
        PROOF_RECORD_LEN, SECOND_LEN, THIRD_LEN,
    },
    Psk, FIRST_LEN,
};
use std::{
    boxed::Box,
    collections::{HashMap, HashSet},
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
    /// Serve ordered, reliable records (IM-Links: reliable stream) instead of bare datagrams.
    /// Both sides must agree; the handshake is the same. The caller polls at
    /// least every 100 ms so retransmission timers run.
    pub reliable: bool,
    /// Records delivered per session and `poll` in reliable mode. What the
    /// caller does not read stays in the transport and closes the window.
    pub max_records_per_poll: usize,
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
            reliable: false,
            max_records_per_poll: 16,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Event {
    /// A source completed the handshake and passed the policy.
    Accepted { peer: PeerId, address: SocketAddr },
    /// An authenticated datagram of an established session.
    Datagram { peer: PeerId, data: Vec<u8> },
    /// A whole record of a reliable session (`Config::reliable`).
    Record { peer: PeerId, data: Vec<u8> },
    /// The session ended without traffic for the idle timeout.
    Expired { peer: PeerId },
}

// Both variants live inside a boxed `Pending`; the size gap is per handshake only.
#[allow(clippy::large_enum_variant)]
enum Stage {
    Third(Box<Responder>),
    Proof(AwaitInitiatorProof),
}

struct Pending {
    stage: Stage,
    second: [u8; SECOND_LEN],
    started: Instant,
}

enum Carrier {
    Datagram(Session),
    Stream(Box<RecordStream>),
}

struct Active {
    carrier: Carrier,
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
    gate: CookieGate,
    config: Config,
    entries: HashMap<SocketAddr, Entry>,
    by_peer: HashMap<PeerId, SocketAddr>,
    pending: usize,
    epoch: Instant,
    secrets: Vec<Psk>,
    require: HashSet<PeerId>,
    renewals: HashMap<PeerId, (Psk, Psk)>,
}

impl UdpListener {
    pub fn new(socket: UdpSocket, gate: CookieGate, config: Config) -> Result<Self, UdpError> {
        if config.mtu < PROOF_RECORD_LEN
            || config.mtu > MAX_RECORD
            || config.max_sessions == 0
            || config.max_handshakes == 0
            || config.max_datagrams_per_poll == 0
            || config.max_records_per_poll == 0
        {
            return Err(UdpError::InvalidMtu);
        }
        socket.set_nonblocking(false)?;
        Ok(Self {
            socket,
            gate,
            config,
            entries: HashMap::new(),
            by_peer: HashMap::new(),
            pending: 0,
            epoch: Instant::now(),
            secrets: Vec::new(),
            require: HashSet::new(),
            renewals: HashMap::new(),
        })
    }

    /// The shared secrets initiators may name, and the contacts that are
    /// served only under one. Set before each `poll`.
    pub fn set_secrets(&mut self, secrets: Vec<Psk>, require: HashSet<PeerId>) {
        self.secrets = secrets;
        self.require = require;
    }

    /// The secret a session just used and the one for next time, once, after
    /// `Event::Accepted` of a peer that ran under a secret.
    pub fn take_renewal(&mut self, peer: PeerId) -> Option<(Psk, Psk)> {
        self.renewals.remove(&peer)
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
    pub fn poll<F>(
        &mut self,
        identity: &IdentityKey,
        timeout: Duration,
        mut policy: F,
    ) -> Result<Vec<Event>, UdpError>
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
            self.handle(
                identity,
                from,
                &buffer[..n],
                Instant::now(),
                &mut policy,
                &mut events,
            );
        }
        self.drive(&mut events);
        self.expire(Instant::now(), &mut events);
        Ok(events)
    }

    /// Sends one datagram to an established peer.
    pub fn send(&mut self, peer: PeerId, data: &[u8]) -> Result<(), UdpError> {
        let address = *self.by_peer.get(&peer).ok_or(UdpError::Timeout)?;
        let Some(Entry::Active(active)) = self.entries.get_mut(&address) else {
            return Err(UdpError::Timeout);
        };
        let Carrier::Datagram(session) = &mut active.carrier else {
            return Err(UdpError::InvalidLength);
        };
        let mut packet = [0; MAX_RECORD];
        let n = session.seal(data, self.config.mtu, &mut packet)?;
        self.socket.send_to(&packet[..n], address)?;
        Ok(())
    }

    /// Queues one record for an established peer of a reliable listener and
    /// sends what is due. `Timeout` means the window is full: try again after
    /// the peer acknowledged.
    pub fn send_record(&mut self, peer: PeerId, record: &[u8]) -> Result<(), UdpError> {
        let address = *self.by_peer.get(&peer).ok_or(UdpError::Closed)?;
        let now = self.now_ms();
        let Some(Entry::Active(active)) = self.entries.get_mut(&address) else {
            return Err(UdpError::Closed);
        };
        let Carrier::Stream(stream) = &mut active.carrier else {
            return Err(UdpError::InvalidLength);
        };
        stream.queue(record)?;
        let socket = &self.socket;
        stream.transmit(now, |packet| {
            let _ = socket.send_to(packet, address);
            Ok(())
        })
    }

    /// Whether a record of `length` fits the peer's window now.
    pub fn has_room(&self, peer: PeerId, length: usize) -> bool {
        let Some(address) = self.by_peer.get(&peer) else {
            return false;
        };
        match self.entries.get(address) {
            Some(Entry::Active(active)) => match &active.carrier {
                Carrier::Stream(stream) => stream.has_room(length),
                Carrier::Datagram(_) => false,
            },
            _ => false,
        }
    }

    /// Largest record `send_record` accepts.
    pub fn max_record(&self) -> usize {
        im_session::MAX_PLAINTEXT
    }

    fn now_ms(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// Retransmits, delivers records that became readable and ends dead links.
    fn drive(&mut self, events: &mut Vec<Event>) {
        let now = self.now_ms();
        let max_records = self.config.max_records_per_poll;
        let socket = &self.socket;
        let mut dead = Vec::new();
        for (address, entry) in self.entries.iter_mut() {
            let Entry::Active(active) = entry else {
                continue;
            };
            let Carrier::Stream(stream) = &mut active.carrier else {
                continue;
            };
            let sent = stream.transmit(now, |packet| {
                let _ = socket.send_to(packet, *address);
                Ok(())
            });
            let mut ended = sent.is_err() || stream.is_dead();
            for _ in 0..max_records {
                match stream.pop_record() {
                    Ok(Some(data)) => events.push(Event::Record {
                        peer: active.peer,
                        data,
                    }),
                    Ok(None) => break,
                    Err(_) => {
                        ended = true;
                        break;
                    }
                }
            }
            if ended {
                dead.push((*address, active.peer));
            }
        }
        for (address, peer) in dead {
            self.entries.remove(&address);
            self.by_peer.remove(&peer);
            events.push(Event::Expired { peer });
        }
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
        identity: &IdentityKey,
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
                let now_ms = self.now_ms();
                let accepted = match &mut active.carrier {
                    Carrier::Datagram(session) => {
                        let mut out = vec![0; packet.len()];
                        match session.open(packet, &mut out) {
                            Ok(n) => {
                                out.truncate(n);
                                events.push(Event::Datagram {
                                    peer: active.peer,
                                    data: out,
                                });
                                Received::Accepted
                            }
                            Err(DatagramError::Replay(_)) => Received::Replay,
                            Err(_) => Received::Invalid,
                        }
                    }
                    Carrier::Stream(stream) => stream.receive_status(packet, now_ms),
                };
                match accepted {
                    Received::Accepted => {
                        active.last = now;
                        active.proof = None;
                        self.entries.insert(from, Entry::Active(active));
                        return;
                    }
                    Received::Replay => {
                        self.entries.insert(from, Entry::Active(active));
                        return;
                    }
                    Received::Invalid => {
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
                self.advance(identity, from, pending, packet, now, policy, events);
                return;
            }
            None => {}
        }
        self.start(identity, from, packet, now);
    }

    /// First message without state, or with a cookie.
    fn start(&mut self, identity: &IdentityKey, from: SocketAddr, packet: &[u8], now: Instant) {
        let (address, length) = address_bytes(from);
        let address = &address[..length];
        if packet.len() == FIRST_LEN || packet.len() == FIRST_PSK_LEN {
            let retry = self.gate.retry(address, unix_ms());
            self.reply(from, &retry);
            return;
        }
        if !(packet.len() == PREFIX_LEN + FIRST_LEN || packet.len() == PREFIX_LEN + FIRST_PSK_LEN)
            || !self.gate.verify(address, unix_ms(), &packet[..PREFIX_LEN])
            || self.pending >= self.config.max_handshakes
        {
            return;
        }
        let message = &packet[PREFIX_LEN..];
        let accepted = if message.len() == FIRST_PSK_LEN {
            Responder::accept_psk(identity, Mode::Datagram, entropy, message, &self.secrets)
        } else {
            Responder::accept(identity, Mode::Datagram, entropy, message)
        };
        let Ok((responder, second)) = accepted else {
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

    #[allow(clippy::too_many_arguments)]
    fn advance<F>(
        &mut self,
        identity: &IdentityKey,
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
                    if (packet.len() == PREFIX_LEN + FIRST_LEN
                        || packet.len() == PREFIX_LEN + FIRST_PSK_LEN)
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
                        self.finish(identity, from, authenticated, now, policy, events);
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
        identity: &IdentityKey,
        from: SocketAddr,
        authenticated: im_session::open::datagram::PendingResponder,
        now: Instant,
        policy: &mut F,
        events: &mut Vec<Event>,
    ) where
        F: FnMut(PeerId, SocketAddr) -> bool,
    {
        let peer = authenticated.peer();
        let used = authenticated.used_psk();
        let renewal = used.zip(authenticated.next_psk());
        if used.is_none() && self.require.contains(&peer) {
            return;
        }
        let replaces = self.by_peer.get(&peer).copied();
        let room = self.by_peer.len() - usize::from(replaces.is_some()) < self.config.max_sessions;
        if !room || !policy(peer, from) {
            return;
        }
        let Ok((session, proof)) = authenticated.admit(identity) else {
            return;
        };
        let carrier = if self.config.reliable {
            match RecordStream::new(session, self.config.mtu, self.now_ms()) {
                Ok(stream) => Carrier::Stream(Box::new(stream)),
                Err(_) => return,
            }
        } else {
            Carrier::Datagram(session)
        };
        if let Some(old) = replaces {
            self.forget(old);
        }
        self.reply(from, &proof);
        if let Some(renewal) = renewal {
            self.renewals.insert(peer, renewal);
        }
        self.by_peer.insert(peer, from);
        self.entries.insert(
            from,
            Entry::Active(Box::new(Active {
                carrier,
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
