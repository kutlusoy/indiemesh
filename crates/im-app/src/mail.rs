//! Deferred delivery (applications/programs section 10): a mailbox keeps sealed messages
//! for a receiver that is offline and hands them over when the receiver
//! asks. Any node may run a mailbox and any node may use any mailbox; no
//! mailbox is privileged and none is needed for delivery to online peers.
//! A mailbox sees the recipient's routing id, the size and the time of a
//! message, never its content (`im_session::sealed`), and it stores under
//! quotas: total bytes, messages per recipient, messages per sender and a
//! lifetime that ends every message.
//!
//! Protocol on a stream channel to the service `indiemesh/mail/1`, one
//! request after the other:
//!
//! - `PUT`: `1`, recipient routing id (16), lifetime in seconds (4), length
//!   (2), the sealed message. Answer: one status octet.
//! - `GET`: `2`. The mailbox answers with the messages of the authenticated
//!   asker, each as length (2) and message, then a zero length.
//! - `ACK`: `3`, count (1): the asker stored that many of the messages it was
//!   given, the mailbox deletes them. Without an ACK they stay and arrive
//!   again, so receivers must tolerate duplicates.

use crate::{ChannelId, DestId, Error, Event, Mode, Node, Reason, ServiceId};
use im_core::identity::PeerId;
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};

pub const SERVICE_NAME: &str = "indiemesh/mail/1";
const PUT: u8 = 1;
const GET: u8 = 2;
const ACK: u8 = 3;
const DEST_LEN: usize = 16;
const PUT_HEADER: usize = 1 + DEST_LEN + 4 + 2;
/// Messages of one `GET` answer.
const BATCH: usize = 32;

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Stored,
    /// The mailbox is out of space.
    Full,
    /// This recipient has as many messages as the mailbox keeps for one.
    RecipientFull,
    /// This sender has as many messages stored as it may have.
    SenderFull,
    TooLarge,
    /// The lifetime is zero or longer than the mailbox keeps messages.
    BadLifetime,
}

impl Status {
    fn code(self) -> u8 {
        match self {
            Self::Stored => 0,
            Self::Full => 1,
            Self::RecipientFull => 2,
            Self::SenderFull => 3,
            Self::TooLarge => 4,
            Self::BadLifetime => 5,
        }
    }

    fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            0 => Self::Stored,
            1 => Self::Full,
            2 => Self::RecipientFull,
            3 => Self::SenderFull,
            4 => Self::TooLarge,
            5 => Self::BadLifetime,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub max_total_bytes: usize,
    pub max_per_recipient: usize,
    pub max_per_sender: usize,
    pub max_message: usize,
    pub max_lifetime: Duration,
    pub max_sessions: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_total_bytes: 8 * 1024 * 1024,
            max_per_recipient: 64,
            max_per_sender: 64,
            max_message: 1_100,
            max_lifetime: Duration::from_secs(7 * 24 * 3600),
            max_sessions: 32,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub stored: u64,
    pub refused: u64,
    pub delivered: u64,
    pub expired: u64,
}

struct Stored {
    id: u64,
    recipient: DestId,
    sender: PeerId,
    blob: Vec<u8>,
    expires: Instant,
}

struct Session {
    input: Vec<u8>,
    output: Vec<u8>,
    offered: Vec<u64>,
    finished: bool,
}

pub struct MailServer {
    config: Config,
    store: Vec<Stored>,
    bytes: usize,
    next: u64,
    sessions: HashMap<ChannelId, Session>,
    stats: Stats,
}

impl MailServer {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            store: Vec::new(),
            bytes: 0,
            next: 1,
            sessions: HashMap::new(),
            stats: Stats::default(),
        }
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn messages(&self) -> usize {
        self.store.len()
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Stores a message if the quotas allow it.
    pub fn store(
        &mut self,
        sender: PeerId,
        recipient: DestId,
        lifetime_s: u32,
        blob: &[u8],
    ) -> Status {
        let lifetime = Duration::from_secs(u64::from(lifetime_s));
        let status = if lifetime.is_zero() || lifetime > self.config.max_lifetime {
            Status::BadLifetime
        } else if blob.is_empty() || blob.len() > self.config.max_message {
            Status::TooLarge
        } else if self.bytes + blob.len() > self.config.max_total_bytes {
            Status::Full
        } else if self
            .store
            .iter()
            .filter(|m| m.recipient == recipient)
            .count()
            >= self.config.max_per_recipient
        {
            Status::RecipientFull
        } else if self.store.iter().filter(|m| m.sender == sender).count()
            >= self.config.max_per_sender
        {
            Status::SenderFull
        } else if self
            .store
            .iter()
            .any(|m| m.recipient == recipient && m.blob == blob)
        {
            // The same sealed message twice is one message.
            Status::Stored
        } else {
            self.bytes += blob.len();
            self.store.push(Stored {
                id: self.next,
                recipient,
                sender,
                blob: blob.to_vec(),
                expires: Instant::now() + lifetime,
            });
            self.next += 1;
            self.stats.stored += 1;
            Status::Stored
        };
        if status != Status::Stored {
            self.stats.refused += 1;
        }
        status
    }

    fn expire(&mut self) {
        let now = Instant::now();
        let before = self.store.len();
        self.store.retain(|m| m.expires > now);
        self.stats.expired += (before - self.store.len()) as u64;
        self.bytes = self.store.iter().map(|m| m.blob.len()).sum();
    }

    fn remove(&mut self, ids: &[u64]) {
        self.store.retain(|m| !ids.contains(&m.id));
        self.bytes = self.store.iter().map(|m| m.blob.len()).sum();
    }

    /// Handles node events and moves data. Call it after every `Node::poll`
    /// with that poll's events. The first call makes the node listen on the
    /// mailbox service; list it with `Node::offer_services` to be found.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        let _ = node.listen(service());
        self.expire();
        for event in events {
            match event {
                Event::Incoming {
                    channel,
                    service: id,
                    mode,
                } if *id == service() => {
                    if *mode != Mode::Stream {
                        let _ = node.reject(*channel, Reason::Refused);
                    } else if self.sessions.len() >= self.config.max_sessions {
                        let _ = node.reject(*channel, Reason::Busy);
                    } else if node.accept(*channel).is_ok() {
                        self.sessions.insert(
                            *channel,
                            Session {
                                input: Vec::new(),
                                output: Vec::new(),
                                offered: Vec::new(),
                                finished: false,
                            },
                        );
                    }
                }
                Event::Reset(channel) => {
                    self.sessions.remove(channel);
                }
                Event::PeerClosed(peer) => self.sessions.retain(|c, _| c.peer() != *peer),
                _ => {}
            }
        }
        let channels: Vec<ChannelId> = self.sessions.keys().copied().collect();
        for channel in channels {
            let Some(mut session) = self.sessions.remove(&channel) else {
                continue;
            };
            if self.step(node, channel, &mut session) {
                self.sessions.insert(channel, session);
            }
        }
    }

    /// False when the session is over.
    fn step(&mut self, node: &mut Node, channel: ChannelId, session: &mut Session) -> bool {
        let mut chunk = [0u8; 2048];
        while session.output.len() < 8 * 1024 {
            match node.receive(channel, &mut chunk) {
                Ok(0) => {
                    session.finished = true;
                    break;
                }
                Ok(n) => session.input.extend_from_slice(&chunk[..n]),
                Err(Error::WouldBlock | Error::WrongState) => break,
                Err(_) => return false,
            }
            if session.input.len() > PUT_HEADER + self.config.max_message + 64 {
                break;
            }
        }
        let peer = channel.peer();
        loop {
            match self.request(peer, session) {
                Ok(true) => {}
                Ok(false) => break,
                Err(()) => {
                    let _ = node.reset(channel);
                    return false;
                }
            }
        }
        if !session.output.is_empty() {
            match node.send(channel, &session.output) {
                Ok(n) => {
                    session.output.drain(..n);
                }
                Err(Error::WouldBlock | Error::WrongState) => {}
                Err(_) => return false,
            }
        }
        if session.finished && session.output.is_empty() {
            let _ = node.finish(channel);
            return false;
        }
        true
    }

    /// Handles one complete request; `Ok(false)` when more input is needed.
    fn request(&mut self, peer: PeerId, session: &mut Session) -> Result<bool, ()> {
        let Some(&op) = session.input.first() else {
            return Ok(false);
        };
        match op {
            PUT => {
                if session.input.len() < PUT_HEADER {
                    return Ok(false);
                }
                let len = usize::from(u16::from_be_bytes([
                    session.input[PUT_HEADER - 2],
                    session.input[PUT_HEADER - 1],
                ]));
                if len > self.config.max_message {
                    // Say so and end: the rest of the request is not read.
                    session.output.push(Status::TooLarge.code());
                    return Err(());
                }
                if session.input.len() < PUT_HEADER + len {
                    return Ok(false);
                }
                let mut dest = [0; DEST_LEN];
                dest.copy_from_slice(&session.input[1..1 + DEST_LEN]);
                let lifetime = u32::from_be_bytes(
                    session.input[1 + DEST_LEN..5 + DEST_LEN]
                        .try_into()
                        .unwrap(),
                );
                let blob = session.input[PUT_HEADER..PUT_HEADER + len].to_vec();
                session.input.drain(..PUT_HEADER + len);
                let status = self.store(peer, DestId::from_bytes(dest), lifetime, &blob);
                session.output.push(status.code());
                Ok(true)
            }
            GET => {
                session.input.drain(..1);
                let me = DestId::of(&peer);
                session.offered.clear();
                for m in self.store.iter().filter(|m| m.recipient == me).take(BATCH) {
                    session
                        .output
                        .extend_from_slice(&(m.blob.len() as u16).to_be_bytes());
                    session.output.extend_from_slice(&m.blob);
                    session.offered.push(m.id);
                }
                session.output.extend_from_slice(&[0, 0]);
                Ok(true)
            }
            ACK => {
                if session.input.len() < 2 {
                    return Ok(false);
                }
                let count = usize::from(session.input[1]).min(session.offered.len());
                session.input.drain(..2);
                let ids: Vec<u64> = session.offered.drain(..count).collect();
                self.stats.delivered += ids.len() as u64;
                self.remove(&ids);
                Ok(true)
            }
            _ => Err(()),
        }
    }
}

/// One `PUT` to a mailbox.
pub struct Put {
    channel: ChannelId,
    request: Vec<u8>,
    sent: usize,
}

impl Put {
    pub fn start(
        node: &mut Node,
        mailbox: PeerId,
        recipient: &PeerId,
        lifetime_s: u32,
        sealed: &[u8],
    ) -> Result<Self, Error> {
        if sealed.is_empty() || sealed.len() > usize::from(u16::MAX) {
            return Err(Error::TooLarge);
        }
        let mut request = vec![PUT];
        request.extend_from_slice(Node::dest_of(recipient).as_bytes());
        request.extend_from_slice(&lifetime_s.to_be_bytes());
        request.extend_from_slice(&(sealed.len() as u16).to_be_bytes());
        request.extend_from_slice(sealed);
        let channel = node.open(mailbox, service(), Mode::Stream)?;
        Ok(Self {
            channel,
            request,
            sent: 0,
        })
    }

    /// `Ok(None)` while waiting; the mailbox's answer once it came. The
    /// channel is closed afterwards.
    pub fn poll(&mut self, node: &mut Node) -> Result<Option<Status>, Error> {
        while self.sent < self.request.len() {
            match node.send(self.channel, &self.request[self.sent..]) {
                Ok(n) => self.sent += n,
                Err(Error::WrongState | Error::WouldBlock) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        let mut code = [0u8; 1];
        match node.receive(self.channel, &mut code) {
            Ok(0) => Err(Error::NoChannel),
            Ok(_) => {
                let _ = node.finish(self.channel);
                Status::from_code(code[0])
                    .map(Some)
                    .ok_or(Error::WrongState)
            }
            Err(Error::WouldBlock | Error::WrongState) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// One `GET` and the `ACK` for what arrived.
pub struct Fetch {
    channel: ChannelId,
    asked: bool,
    input: Vec<u8>,
}

impl Fetch {
    pub fn start(node: &mut Node, mailbox: PeerId) -> Result<Self, Error> {
        Ok(Self {
            channel: node.open(mailbox, service(), Mode::Stream)?,
            asked: false,
            input: Vec::new(),
        })
    }

    /// `Ok(None)` while waiting; the sealed messages once the list is
    /// complete. They are acknowledged at that moment and the list is
    /// returned once, so the caller must keep them (a mailbox that gets no
    /// acknowledgement offers them again).
    pub fn poll(&mut self, node: &mut Node) -> Result<Option<Vec<Vec<u8>>>, Error> {
        if !self.asked {
            match node.send(self.channel, &[GET]) {
                Ok(_) => self.asked = true,
                Err(Error::WrongState | Error::WouldBlock) => return Ok(None),
                Err(error) => return Err(error),
            }
        }
        let mut chunk = [0u8; 2048];
        loop {
            match node.receive(self.channel, &mut chunk) {
                Ok(0) => return Err(Error::NoChannel),
                Ok(n) => self.input.extend_from_slice(&chunk[..n]),
                Err(Error::WouldBlock | Error::WrongState) => break,
                Err(error) => return Err(error),
            }
        }
        let mut messages = Vec::new();
        let mut at = 0;
        loop {
            let Some(len) = self.input.get(at..at + 2) else {
                return Ok(None);
            };
            let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
            at += 2;
            if len == 0 {
                break;
            }
            let Some(blob) = self.input.get(at..at + len) else {
                return Ok(None);
            };
            messages.push(blob.to_vec());
            at += len;
        }
        let _ = node.send(self.channel, &[ACK, messages.len().min(255) as u8]);
        let _ = node.finish(self.channel);
        Ok(Some(messages))
    }
}

#[cfg(test)]
mod tests;
