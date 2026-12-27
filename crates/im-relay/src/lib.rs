//! A relay that runs alone on a small chip (IM-Radio: standalone relay). It is the part of a
//! node that a relay needs and nothing else: an identity, the radio beacon, the compact
//! handshake with every neighbour heard, one datagram session per neighbour, and the router
//! that forwards announcements and data. It has no channels, services or topics of its own.
//!
//! `no_std` with `alloc`; time, radio and randomness come from the board through `Radio` and
//! the arguments of `poll`.

#![no_std]

extern crate alloc;

pub mod config;
pub mod kept;
pub mod lora;
pub mod split;
pub mod store;
pub mod trial;
pub mod update;

use alloc::vec::Vec;
use im_core::identity::{IdentityKey, PeerId};
use im_route::{
    router::{Output, Router, RouterConfig},
    table::NeighbourId,
};
use im_session::{
    compact::{self, Initiator, FIRST_LEN, SECOND_LEN},
    datagram::{DatagramError, Session, MAX_RECORD, OVERHEAD},
    EntropySource,
};

/// First octet of a radio beacon, then the 32 octet public key (the same beacon the program
/// on a PC sends).
pub const BEACON_TAG: u8 = 0x42;
pub const BEACON_LEN: usize = 33;
/// A routing frame inside a session: kind 9 and a zero channel, then the router's octets
/// (`im_app::frame::Frame::Route`).
const ROUTE: u8 = 9;
/// An update question or answer (`im_app::frame::Frame::Update`), for `im_update::fetch`.
const UPDATE: u8 = 11;
/// Update frames kept for the board before the oldest is dropped.
const MAX_UPDATES: usize = 8;
const HEADER: usize = 5;
const RESEND_MS: u64 = 400;
const ATTEMPT_MS: u64 = 4_000;
/// A link that was silent for this long is dropped; routing announcements keep a live one busy.
const SILENT_MS: u64 = 90_000;
const HEARD_MS: u64 = 30_000;
const MAX_HEARD: usize = 16;
/// Frames read in one turn, so that a flood cannot starve the rest.
const BURST: usize = 16;
/// Forwarding seen in the last this many milliseconds counts as relaying.
const RELAYING_MS: u64 = 10_000;

/// A radio as the relay sees it: broadcast frames in and out, never blocking.
pub trait Radio {
    /// Largest frame the radio carries.
    fn mtu(&self) -> usize;
    /// Routing metric of one hop over this radio.
    fn cost(&self) -> u16;
    /// Broadcasts one frame; false when it was not sent.
    fn send(&mut self, frame: &[u8]) -> bool;
    fn receive(&mut self) -> Option<Vec<u8>>;
}

/// What the status light shows.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// Nobody linked.
    Alone,
    /// At least one neighbour linked.
    Neighbour,
    /// Data or announcements of others were forwarded lately.
    Relaying,
}

/// Limits and switches, set before the firmware is built.
#[derive(Clone, Copy, Debug)]
pub struct Settings {
    /// Forward for others. Off makes an endpoint that only announces itself.
    pub relay: bool,
    pub beacon_ms: u64,
    pub router: RouterConfig,
}

impl Settings {
    /// The lite limits: four neighbours for the router tables (a board sets its own with the record), 256 destinations, 32 service records.
    pub fn lite() -> Self {
        Self {
            relay: true,
            beacon_ms: 3_000,
            router: RouterConfig::lite(),
        }
    }
}

struct Link {
    peer: PeerId,
    session: Session,
    neighbour: NeighbourId,
    heard_ms: u64,
    /// Until the neighbour sent a record, its repeated first message is answered again.
    repeat: Option<([u8; FIRST_LEN], [u8; SECOND_LEN])>,
}

struct Attempt {
    peer: PeerId,
    init: Initiator,
    first: [u8; FIRST_LEN],
    started_ms: u64,
    sent_ms: u64,
}

pub struct Relay<R: Radio> {
    identity: IdentityKey,
    me: PeerId,
    router: Router,
    radio: R,
    entropy: EntropySource,
    settings: Settings,
    links: Vec<Link>,
    attempt: Option<Attempt>,
    heard: Vec<(PeerId, u64)>,
    next_beacon_ms: u64,
    first_beacon: bool,
    record: Vec<u8>,
    plain: Vec<u8>,
    forwarded: u64,
    forwarded_ms: u64,
    updates: alloc::collections::VecDeque<(PeerId, Vec<u8>)>,
    topics: alloc::collections::VecDeque<Vec<u8>>,
}

impl<R: Radio> Relay<R> {
    /// `sequence` must exceed every announcement sequence this identity used before, also across
    /// restarts: the board keeps a boot counter in flash and passes `boot << 18`.
    pub fn new(
        identity: IdentityKey,
        settings: Settings,
        radio: R,
        entropy: EntropySource,
        sequence: u32,
    ) -> Option<Self> {
        let me = identity.peer_id().ok()?;
        let mut seed = [0u8; 8];
        entropy(&mut seed).ok()?;
        let mut config = settings.router;
        config.forwarding = settings.relay;
        let router = Router::new(&identity, sequence, config, u64::from_le_bytes(seed), 0)?;
        Some(Self {
            identity,
            me,
            router,
            radio,
            entropy,
            settings,
            links: Vec::new(),
            attempt: None,
            heard: Vec::new(),
            next_beacon_ms: 0,
            first_beacon: true,
            record: alloc::vec![0; MAX_RECORD],
            plain: alloc::vec![0; MAX_RECORD],
            forwarded: 0,
            forwarded_ms: 0,
            updates: alloc::collections::VecDeque::new(),
            topics: alloc::collections::VecDeque::new(),
        })
    }

    pub fn peer_id(&self) -> PeerId {
        self.me
    }

    /// The radio, for what the board does with it besides the relay (a LoRa chip is looked at
    /// by the board's loop).
    pub fn radio_mut(&mut self) -> &mut R {
        &mut self.radio
    }

    /// The identities of the linked neighbours.
    pub fn peers(&self) -> Vec<PeerId> {
        self.links.iter().map(|l| l.peer).collect()
    }

    pub fn neighbours(&self) -> usize {
        self.links.len()
    }

    pub fn router(&self) -> &Router {
        &self.router
    }

    pub fn state(&self, now_ms: u64) -> State {
        if self.links.is_empty() {
            State::Alone
        } else if self.forwarded > 0 && now_ms.saturating_sub(self.forwarded_ms) < RELAYING_MS {
            State::Relaying
        } else {
            State::Neighbour
        }
    }

    /// The time to the next beacon: the interval within a quarter more or less, and the first one
    /// within the interval. Half duplex radios (LoRa) never hear two boards that beacon in the
    /// same moment, and boards that start together would keep doing it.
    fn beacon_gap(&mut self) -> u64 {
        let base = self.settings.beacon_ms;
        let mut random = [0u8; 2];
        if (self.entropy)(&mut random).is_err() {
            return base;
        }
        let r = u64::from(u16::from_le_bytes(random));
        if core::mem::take(&mut self.first_beacon) {
            r * base / 65_536
        } else {
            base - base / 4 + r * (base / 2) / 65_536
        }
    }

    /// One turn; call it every few milliseconds with the milliseconds since start.
    pub fn poll(&mut self, now_ms: u64) {
        self.expire(now_ms);
        if now_ms >= self.next_beacon_ms {
            self.next_beacon_ms = now_ms + self.beacon_gap();
            let mut beacon = [0u8; BEACON_LEN];
            beacon[0] = BEACON_TAG;
            beacon[1..].copy_from_slice(&self.me.public_key());
            self.radio.send(&beacon);
        }
        for _ in 0..BURST {
            let Some(frame) = self.radio.receive() else {
                break;
            };
            self.hear(&frame, now_ms);
        }
        self.resend(now_ms);
        self.router.poll(&self.identity, now_ms, 64);
        while let Some(output) = self.router.take_output() {
            match output {
                Output::Send { to, frame } => self.route_out(to, &frame, now_ms),
                Output::Topic { message } => {
                    if self.topics.len() >= MAX_UPDATES {
                        self.topics.pop_front();
                    }
                    self.topics.push_back(message.payload().to_vec());
                }
                Output::Deliver { .. } => {}
            }
        }
        let stats = self.router.stats().forwarded;
        if stats != self.forwarded {
            self.forwarded = stats;
            self.forwarded_ms = now_ms;
        }
    }

    fn expire(&mut self, now_ms: u64) {
        self.heard
            .retain(|(_, at)| now_ms.saturating_sub(*at) < HEARD_MS);
        if self
            .attempt
            .as_ref()
            .is_some_and(|a| now_ms.saturating_sub(a.started_ms) >= ATTEMPT_MS)
        {
            self.attempt = None;
        }
        let silent: Vec<PeerId> = self
            .links
            .iter()
            .filter(|l| now_ms.saturating_sub(l.heard_ms) >= SILENT_MS)
            .map(|l| l.peer)
            .collect();
        for peer in silent {
            self.drop_link(peer);
        }
    }

    fn drop_link(&mut self, peer: PeerId) {
        if let Some(at) = self.links.iter().position(|l| l.peer == peer) {
            let link = self.links.swap_remove(at);
            self.router.remove_neighbour(link.neighbour);
        }
    }

    fn capacity(&self) -> usize {
        self.settings.router.max_neighbours
    }

    fn hear(&mut self, frame: &[u8], now_ms: u64) {
        match frame.len() {
            BEACON_LEN if frame[0] == BEACON_TAG => self.beacon(frame, now_ms),
            FIRST_LEN => self.first(frame, now_ms),
            SECOND_LEN if self.attempt.is_some() => self.second(frame, now_ms),
            _ => self.record(frame, now_ms),
        }
    }

    fn beacon(&mut self, frame: &[u8], now_ms: u64) {
        let Ok(key) = <[u8; 32]>::try_from(&frame[1..]) else {
            return;
        };
        let Ok(peer) = PeerId::from_public_key(&key) else {
            return;
        };
        if peer == self.me {
            return;
        }
        if let Some(entry) = self.heard.iter_mut().find(|(p, _)| *p == peer) {
            entry.1 = now_ms;
        } else if self.heard.len() < MAX_HEARD {
            self.heard.push((peer, now_ms));
        } else {
            return;
        }
        let linked = self.links.iter().any(|l| l.peer == peer);
        // The smaller identity of a pair opens the session, one attempt at a time.
        if !linked
            && self.attempt.is_none()
            && self.links.len() < self.capacity()
            && self.me.as_bytes() < peer.as_bytes()
        {
            if let Ok((init, first)) = Initiator::start(&self.identity, peer, self.entropy) {
                self.attempt = Some(Attempt {
                    peer,
                    init,
                    first,
                    started_ms: now_ms,
                    sent_ms: now_ms,
                });
                self.radio.send(&first);
            }
        }
    }

    fn first(&mut self, frame: &[u8], now_ms: u64) {
        // A repeated first message: the reply was lost, say it again.
        for link in &self.links {
            if let Some((first, reply)) = &link.repeat {
                if first.as_slice() == frame {
                    let reply = *reply;
                    self.radio.send(&reply);
                    return;
                }
            }
        }
        let heard = &self.heard;
        let known = |key: &[u8; 32]| {
            heard
                .iter()
                .map(|(p, _)| *p)
                .find(|p| p.x25519_public() == *key)
        };
        let Ok((session, reply)) = compact::accept(&self.identity, self.entropy, frame, known)
        else {
            return;
        };
        let peer = session.peer();
        let replaced = self.links.iter().any(|l| l.peer == peer);
        if !replaced && self.links.len() >= self.capacity() {
            return;
        }
        self.radio.send(&reply);
        let mut first = [0u8; FIRST_LEN];
        first.copy_from_slice(frame);
        self.link(peer, session, Some((first, reply)), now_ms);
    }

    fn second(&mut self, frame: &[u8], now_ms: u64) {
        let Some(attempt) = self.attempt.take() else {
            return;
        };
        match attempt.init.finish_next(frame) {
            Ok((session, _)) => self.link(attempt.peer, session, None, now_ms),
            Err(_) => {
                // A reply for somebody else spent the handshake state: start again.
                if let Ok((init, first)) =
                    Initiator::start(&self.identity, attempt.peer, self.entropy)
                {
                    self.radio.send(&first);
                    self.attempt = Some(Attempt {
                        init,
                        first,
                        sent_ms: now_ms,
                        ..attempt
                    });
                }
            }
        }
    }

    fn link(
        &mut self,
        peer: PeerId,
        session: Session,
        repeat: Option<([u8; FIRST_LEN], [u8; SECOND_LEN])>,
        now_ms: u64,
    ) {
        self.drop_link(peer);
        let mtu = self.radio.mtu().saturating_sub(OVERHEAD + HEADER);
        let mtu = u16::try_from(mtu).unwrap_or(u16::MAX);
        let Some(neighbour) = self.router.add_neighbour(self.radio.cost(), mtu, now_ms) else {
            return;
        };
        self.links.push(Link {
            peer,
            session,
            neighbour,
            heard_ms: now_ms,
            repeat,
        });
    }

    fn resend(&mut self, now_ms: u64) {
        if let Some(attempt) = &mut self.attempt {
            if now_ms.saturating_sub(attempt.sent_ms) >= RESEND_MS {
                attempt.sent_ms = now_ms;
                let first = attempt.first;
                self.radio.send(&first);
            }
        }
    }

    /// A record of one of the sessions: the one it authenticates for takes it.
    fn record(&mut self, frame: &[u8], now_ms: u64) {
        for at in 0..self.links.len() {
            let Ok(n) = self.links[at].session.open(frame, &mut self.plain) else {
                continue;
            };
            let link = &mut self.links[at];
            link.heard_ms = now_ms;
            link.repeat = None;
            if n > HEADER && self.plain[0] == ROUTE {
                let neighbour = link.neighbour;
                self.router
                    .receive(neighbour, &self.plain[HEADER..n], now_ms);
            } else if n > HEADER && self.plain[0] == UPDATE {
                if self.updates.len() >= MAX_UPDATES {
                    self.updates.pop_front();
                }
                self.updates
                    .push_back((link.peer, self.plain[HEADER..n].to_vec()));
            }
            return;
        }
    }

    /// Hears these topics (`im_update::announce::topic`); the relay passes on every topic message
    /// either way.
    pub fn subscribe(&mut self, topics: &[[u8; 16]]) {
        self.router.set_topics(topics);
    }

    /// The payload of a verified message on a subscribed topic, oldest first.
    pub fn take_topic(&mut self) -> Option<Vec<u8>> {
        self.topics.pop_front()
    }

    /// Signs and sends a message on a topic to the neighbours; false when none took it.
    pub fn publish(&mut self, topic: [u8; 16], payload: &[u8]) -> bool {
        self.router.publish(&self.identity, topic, payload).is_ok()
    }

    /// A question or answer of the update transport that a neighbour sent, oldest first.
    pub fn take_update(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.updates.pop_front()
    }

    /// Sends one to a linked neighbour (`im_update::fetch::Get::encode`); false when there is
    /// no such link or it does not fit.
    pub fn send_update(&mut self, peer: PeerId, data: &[u8]) -> bool {
        let Some(at) = self.links.iter().position(|l| l.peer == peer) else {
            return false;
        };
        if data.is_empty() || data.len() + HEADER > self.plain.len() {
            return false;
        }
        self.plain[0] = UPDATE;
        self.plain[1..HEADER].fill(0);
        self.plain[HEADER..HEADER + data.len()].copy_from_slice(data);
        let mtu = self.radio.mtu();
        match self.links[at]
            .session
            .seal(&self.plain[..HEADER + data.len()], mtu, &mut self.record)
        {
            Ok(n) => self.radio.send(&self.record[..n]),
            Err(_) => false,
        }
    }

    fn route_out(&mut self, to: NeighbourId, frame: &[u8], now_ms: u64) {
        let Some(at) = self.links.iter().position(|l| l.neighbour == to) else {
            return;
        };
        if frame.len() + HEADER > self.plain.len() {
            return;
        }
        self.plain[0] = ROUTE;
        self.plain[1..HEADER].fill(0);
        self.plain[HEADER..HEADER + frame.len()].copy_from_slice(frame);
        let mtu = self.radio.mtu();
        let sealed =
            self.links[at]
                .session
                .seal(&self.plain[..HEADER + frame.len()], mtu, &mut self.record);
        match sealed {
            Ok(n) => {
                self.radio.send(&self.record[..n]);
            }
            // A session that is used up or broken is dropped; the next beacon opens a new one.
            Err(
                DatagramError::SequenceExhausted | DatagramError::Closed | DatagramError::Noise,
            ) => {
                let peer = self.links[at].peer;
                self.drop_link(peer);
                let _ = now_ms;
            }
            Err(_) => {}
        }
    }
}
