//! Contact requests (IM-Applications: contact request). A first hello to somebody who is not a
//! contact yet: a name suggestion and a personal message, sent over one Message channel of the
//! service `indiemesh/request/1` to any node that can be reached, over any link, a route over the
//! air included. It carries no secret and grants nothing: the receiver sees who asks and why, and
//! decides. Accepting makes the sender a contact and puts the message at the top of the
//! conversation; declining or ignoring leaves everything as it was. Everything is bounded: one
//! waiting request per sender, a short message, a small inbox, a pause between requests of one
//! sender, and a memory of declined senders.
//!
//! Once a request is accepted the accepting side makes a contact secret and sends it back over the
//! same authenticated, end-to-end encrypted session (`GRANT`), so that the two become protected
//! contacts without meeting. The secret is as safe as that session: it does not give the protection
//! against a later quantum computer that a secret exchanged in person gives.

use crate::{ChannelId, DestId, Event, Mode, Node, Reason, ServiceId};
use im_core::{
    identity::{PeerId, PEER_ID_LEN},
    trust::{Level, TrustStore},
};
use std::collections::HashMap;

pub const SERVICE_NAME: &str = "indiemesh/request/1";
/// Longest personal message in octets of UTF-8.
pub const MAX_MESSAGE: usize = 280;
/// Longest suggested name in octets.
pub const MAX_NICK: usize = 32;
/// Requests waiting for an answer, and requests that wait to be delivered or are kept as sent.
pub const MAX_INBOX: usize = 32;
pub const MAX_OUTBOX: usize = 16;
/// How long a request waits unanswered, or for its receiver to be reachable.
pub const LIFETIME_MS: u64 = 14 * 24 * 3_600_000;
/// A sender is heard once in this time; an ignored sender is not heard again for a day.
pub const SENDER_GAP_MS: u64 = 3_600_000;
pub const DECLINED_MS: u64 = 24 * 3_600_000;
const MAX_DECLINED: usize = 64;
const RETRY_MS: u64 = 15_000;
/// How far ahead of the clock a kept time may lie before it is taken as a clock that went back.
const CLOCK_SLACK_MS: u64 = 24 * 3_600_000;
const VERSION: u8 = 1;
const ASK: u8 = 1;
const ACK: u8 = 2;
const GRANT: u8 = 3;
const CONFLICT: u8 = 4;
/// Channels that carry a request or a secret are short lived.
const CHANNEL_IDLE_MS: u64 = 60_000;
const MAX_INBOUND: usize = 16;
const MAX_HEARD: usize = 4 * MAX_INBOX;
const MAGIC: [u8; 4] = *b"IMRQ";
/// Older state files have no list of secrets still owed.
const STATE_VERSION: u8 = 3;

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RequestError {
    /// Empty, too long, or with control characters other than line breaks and tabs.
    InvalidMessage,
    OutboxFull,
    /// The system gave no randomness.
    Entropy,
    Damaged,
}

/// A request that came in and waits for an answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Incoming {
    pub peer: PeerId,
    /// The name the sender suggests for itself (may be empty).
    pub nick: String,
    pub message: String,
    pub id: [u8; 8],
    pub time_ms: u64,
}

/// A request that was sent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Sent {
    pub peer: PeerId,
    pub id: [u8; 8],
    pub message: String,
    pub time_ms: u64,
    pub delivered: bool,
}

enum Out {
    Opening(ChannelId),
    Open(ChannelId),
}

#[derive(Default)]
pub struct Requests {
    inbox: Vec<Incoming>,
    sent: Vec<Sent>,
    nick: String,
    out: HashMap<PeerId, Out>,
    inbound: Vec<ChannelId>,
    last_heard: HashMap<PeerId, u64>,
    declined: HashMap<PeerId, u64>,
    retry_at: HashMap<PeerId, u64>,
    sent_on: HashMap<[u8; 8], ChannelId>,
    owed: Vec<Owed>,
    /// Secrets taken in that are not yet durably saved: the confirmation waits for that.
    unconfirmed: Vec<(PeerId, [u8; 8], ChannelId)>,
    inbound_since: HashMap<ChannelId, u64>,
    dirty: bool,
}

/// A secret made for a contact that accepted: it is kept in the node (secret store); this only
/// remembers that the other side has not confirmed it yet.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Owed {
    peer: PeerId,
    id: [u8; 8],
    time_ms: u64,
    /// Fingerprint of the secret made for this one request: nothing else is ever sent for it.
    tag: [u8; 8],
}

/// A keyed fingerprint of a secret for one request (it says nothing of the secret).
fn tag_of(secret: &[u8; 32], id: &[u8; 8]) -> [u8; 8] {
    let mac = im_core::mac::hmac_sha256(secret, &[b"IndieMeshRequestGrant", id]);
    mac[..8].try_into().expect("eight octets")
}

fn valid(text: &str, max: usize, allow_empty: bool) -> bool {
    (allow_empty || !text.trim().is_empty())
        && text.len() <= max
        && !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
}

fn random_id() -> Result<[u8; 8], RequestError> {
    let mut id = [0; 8];
    getrandom::fill(&mut id).map_err(|_| RequestError::Entropy)?;
    Ok(id)
}

fn encode(id: [u8; 8], nick: &str, message: &str) -> Vec<u8> {
    let mut out = vec![VERSION, ASK];
    out.extend_from_slice(&id);
    out.push(nick.len() as u8);
    out.extend_from_slice(nick.as_bytes());
    out.extend_from_slice(&(message.len() as u16).to_be_bytes());
    out.extend_from_slice(message.as_bytes());
    out
}

fn ack(id: [u8; 8]) -> Vec<u8> {
    let mut out = vec![VERSION, ACK];
    out.extend_from_slice(&id);
    out
}

/// Strict: the exact length and valid texts.
fn decode(bytes: &[u8]) -> Option<([u8; 8], String, String)> {
    if bytes.len() < 12 || bytes[0] != VERSION || bytes[1] != ASK {
        return None;
    }
    let id: [u8; 8] = bytes[2..10].try_into().ok()?;
    let nick_len = usize::from(bytes[10]);
    let rest = bytes.get(11..)?;
    let nick = std::str::from_utf8(rest.get(..nick_len)?).ok()?;
    let rest = rest.get(nick_len..)?;
    let len = usize::from(u16::from_be_bytes([*rest.first()?, *rest.get(1)?]));
    let message = std::str::from_utf8(rest.get(2..)?).ok()?;
    (message.len() == len && valid(nick, MAX_NICK, true) && valid(message, MAX_MESSAGE, false))
        .then(|| (id, nick.to_owned(), message.to_owned()))
}

fn encode_grant(id: [u8; 8], secret: &[u8; 32]) -> Vec<u8> {
    let mut out = vec![VERSION, GRANT];
    out.extend_from_slice(&id);
    out.extend_from_slice(secret);
    out
}

fn decode_grant(bytes: &[u8]) -> Option<([u8; 8], [u8; 32])> {
    match bytes {
        [VERSION, GRANT, rest @ ..] if rest.len() == 40 => {
            Some((rest[..8].try_into().ok()?, rest[8..].try_into().ok()?))
        }
        _ => None,
    }
}

fn conflict(id: [u8; 8]) -> Vec<u8> {
    let mut out = vec![VERSION, CONFLICT];
    out.extend_from_slice(&id);
    out
}

fn decode_conflict(bytes: &[u8]) -> Option<[u8; 8]> {
    match bytes {
        [VERSION, CONFLICT, id @ ..] if id.len() == 8 => id.try_into().ok(),
        _ => None,
    }
}

fn decode_ack(bytes: &[u8]) -> Option<[u8; 8]> {
    match bytes {
        [VERSION, ACK, id @ ..] if id.len() == 8 => id.try_into().ok(),
        _ => None,
    }
}

fn is_contact<const N: usize>(trust: &TrustStore<N>, peer: &PeerId) -> bool {
    trust
        .get(peer)
        .is_some_and(|e| e.level() == Level::Verified)
}

fn is_blocked<const N: usize>(trust: &TrustStore<N>, peer: &PeerId) -> bool {
    trust.get(peer).is_some_and(|e| e.level() == Level::Blocked)
}

impl Requests {
    pub fn new() -> Self {
        Self::default()
    }

    /// The name sent along with a request (empty: none).
    pub fn set_nick(&mut self, nick: &str) {
        self.nick = nick.chars().take(MAX_NICK).collect();
        while self.nick.len() > MAX_NICK {
            self.nick.pop();
        }
    }

    /// Queues a request for `peer`; it is sent as soon as `peer` is reachable and waits until then.
    /// Returns its id, which names the message in the conversation.
    pub fn send(
        &mut self,
        peer: PeerId,
        message: &str,
        now_ms: u64,
    ) -> Result<[u8; 8], RequestError> {
        let message = message.trim();
        if !valid(message, MAX_MESSAGE, false) {
            return Err(RequestError::InvalidMessage);
        }
        if self.sent.len() >= MAX_OUTBOX {
            match self.sent.iter().position(|s| s.delivered) {
                Some(i) => {
                    self.sent.remove(i);
                }
                None => return Err(RequestError::OutboxFull),
            }
        }
        let id = random_id()?;
        self.sent.push(Sent {
            peer,
            id,
            message: message.to_owned(),
            time_ms: now_ms,
            delivered: false,
        });
        self.dirty = true;
        Ok(id)
    }

    /// Requests that came in, oldest first.
    pub fn pending(&self) -> &[Incoming] {
        &self.inbox
    }

    /// Requests that were sent, with whether they arrived.
    pub fn sent(&self) -> &[Sent] {
        &self.sent
    }

    /// Takes a request out of the inbox to accept it.
    pub fn take(&mut self, peer: &PeerId) -> Option<Incoming> {
        let i = self.inbox.iter().position(|r| r.peer == *peer)?;
        self.dirty = true;
        Some(self.inbox.remove(i))
    }

    /// The accepting side: makes the contact secret for `peer`, keeps it in the node and sends it
    /// back over the session (see the head of this file). Does nothing when a secret is held.
    pub fn grant(
        &mut self,
        node: &mut Node,
        peer: PeerId,
        request_id: [u8; 8],
        now_ms: u64,
    ) -> Result<(), RequestError> {
        if node.has_psk(peer) || self.owed.iter().any(|o| o.peer == peer) {
            return Ok(());
        }
        if self.owed.len() >= MAX_OUTBOX {
            return Err(RequestError::OutboxFull);
        }
        let mut secret = [0u8; 32];
        getrandom::fill(&mut secret).map_err(|_| RequestError::Entropy)?;
        node.set_psk(peer, secret);
        self.owed.push(Owed {
            peer,
            id: request_id,
            time_ms: now_ms,
            tag: tag_of(&secret, &request_id),
        });
        self.dirty = true;
        Ok(())
    }

    /// Confirms the secrets that were taken in, now that the caller has saved them durably.
    pub fn confirm_saved(&mut self, node: &mut Node) {
        for (_, id, channel) in std::mem::take(&mut self.unconfirmed) {
            let _ = node.send(channel, &ack(id));
        }
    }

    /// Drops a request and does not listen to that sender again for a week.
    pub fn decline(&mut self, peer: &PeerId, now_ms: u64) -> bool {
        let was = self.take(peer).is_some();
        if self.declined.len() >= MAX_DECLINED {
            if let Some(oldest) = self
                .declined
                .iter()
                .min_by_key(|(_, t)| **t)
                .map(|(p, _)| *p)
            {
                self.declined.remove(&oldest);
            }
        }
        self.declined.insert(*peer, now_ms);
        self.dirty = true;
        was
    }

    /// True when there is something to keep.
    pub fn worth_saving(&self) -> bool {
        !(self.inbox.is_empty()
            && self.sent.is_empty()
            && self.declined.is_empty()
            && self.owed.is_empty())
    }

    /// True once after something worth saving changed.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Forgets everything about `peer` (the contact was removed or blocked).
    pub fn forget(&mut self, peer: &PeerId) {
        self.inbox.retain(|r| r.peer != *peer);
        self.sent.retain(|s| s.peer != *peer);
        self.owed.retain(|o| o.peer != *peer);
        self.unconfirmed.retain(|(p, ..)| p != peer);
        self.dirty = true;
    }

    /// The clock of a device without a time source can jump back (a reset to an earlier date):
    /// times kept from before would then lie in the future and a request, a retry or a decline
    /// would not end for as long as the jump. Times more than a day ahead of now are taken as
    /// made now.
    fn pull_back_times(&mut self, now_ms: u64) {
        let limit = now_ms.saturating_add(CLOCK_SLACK_MS);
        for t in self
            .declined
            .values_mut()
            .chain(self.last_heard.values_mut())
        {
            if *t > limit {
                *t = now_ms;
            }
        }
        for t in self.retry_at.values_mut() {
            if *t > now_ms.saturating_add(RETRY_MS) {
                *t = now_ms.saturating_add(RETRY_MS);
            }
        }
        for t in self
            .inbox
            .iter_mut()
            .map(|r| &mut r.time_ms)
            .chain(self.sent.iter_mut().map(|s| &mut s.time_ms))
            .chain(self.owed.iter_mut().map(|o| &mut o.time_ms))
        {
            if *t > limit {
                *t = now_ms;
            }
        }
    }

    /// Call it after every `Node::poll` with that poll's events. Returns the ids of requests that
    /// were delivered now.
    pub fn poll<const N: usize>(
        &mut self,
        node: &mut Node,
        trust: &TrustStore<N>,
        events: &[Event],
        now_ms: u64,
    ) -> Vec<(PeerId, [u8; 8])> {
        let _ = node.listen(service());
        self.pull_back_times(now_ms);
        self.retry_at.retain(|_, t| *t > now_ms);
        self.declined
            .retain(|_, t| now_ms.saturating_sub(*t) < DECLINED_MS);
        let before = (self.inbox.len(), self.sent.len());
        self.inbox
            .retain(|r| now_ms.saturating_sub(r.time_ms) < LIFETIME_MS);
        self.sent
            .retain(|s| now_ms.saturating_sub(s.time_ms) < LIFETIME_MS);
        let owed = self.owed.len();
        self.owed
            .retain(|o| now_ms.saturating_sub(o.time_ms) < LIFETIME_MS);
        // A secret is only ever sent for the request it was made for: a secret that was replaced
        // or removed since (by hand, in person) ends that duty.
        let current = node.psk_state();
        self.owed.retain(|o| {
            current
                .iter()
                .any(|(p, secret)| *p == o.peer && tag_of(secret, &o.id) == o.tag)
        });
        if before != (self.inbox.len(), self.sent.len()) || owed != self.owed.len() {
            self.dirty = true;
        }
        let (sent, owed_now) = (&self.sent, &self.owed);
        self.sent_on.retain(|id, _| {
            sent.iter().any(|s| s.id == *id) || owed_now.iter().any(|o| o.id == *id)
        });
        self.inbound_since.retain(|c, _| self.inbound.contains(c));
        for channel in self.inbound.clone() {
            let since = *self.inbound_since.entry(channel).or_insert(now_ms);
            if now_ms.saturating_sub(since) >= CHANNEL_IDLE_MS {
                let _ = node.reset(channel);
                self.inbound.retain(|c| *c != channel);
            }
        }
        for event in events {
            match event {
                Event::Incoming {
                    channel,
                    service: id,
                    ..
                } if *id == service() => {
                    if !is_blocked(trust, &channel.peer())
                        && self.inbound.len() < MAX_INBOUND
                        && node.accept(*channel).is_ok()
                    {
                        self.inbound.push(*channel);
                        self.inbound_since.insert(*channel, now_ms);
                    } else {
                        let _ = node.reject(*channel, Reason::Refused);
                    }
                }
                Event::Accepted(channel) => {
                    if let Some(out) = self.out.get_mut(&channel.peer()) {
                        if matches!(out, Out::Opening(c) if c == channel) {
                            *out = Out::Open(*channel);
                        }
                    }
                }
                Event::Rejected(channel, _) | Event::Reset(channel) => self.lost(channel, now_ms),
                Event::PeerClosed(peer) => {
                    self.out.remove(peer);
                    self.inbound.retain(|c| c.peer() != *peer);
                    self.sent_on.retain(|_, c| c.peer() != *peer);
                    self.unconfirmed.retain(|(p, ..)| p != peer);
                }
                _ => {}
            }
        }
        let delivered = self.receive(node, trust, now_ms);
        self.transmit(node, trust, now_ms);
        delivered
    }

    fn lost(&mut self, channel: &ChannelId, now_ms: u64) {
        self.inbound.retain(|c| c != channel);
        let peer = channel.peer();
        let ours =
            matches!(self.out.get(&peer), Some(Out::Opening(c) | Out::Open(c)) if c == channel);
        if ours {
            self.out.remove(&peer);
            self.sent_on.retain(|_, c| c != channel);
            self.retry_at.insert(peer, now_ms + RETRY_MS);
        }
    }

    fn receive<const N: usize>(
        &mut self,
        node: &mut Node,
        trust: &TrustStore<N>,
        now_ms: u64,
    ) -> Vec<(PeerId, [u8; 8])> {
        let mut buffer = [0u8; 12 + MAX_NICK + MAX_MESSAGE + 16];
        for channel in self.inbound.clone() {
            let peer = channel.peer();
            loop {
                match node.receive(channel, &mut buffer) {
                    Ok(0) => {
                        let _ = node.finish(channel);
                        self.inbound.retain(|c| *c != channel);
                        break;
                    }
                    Ok(n) => {
                        if let Some((id, secret)) = decode_grant(&buffer[..n]) {
                            // Only the one that was asked may answer.
                            if !self.sent.iter().any(|s| s.peer == peer && s.id == id) {
                                let _ = node.reset(channel);
                                self.inbound.retain(|c| *c != channel);
                                break;
                            }
                            let held = node
                                .psk_state()
                                .into_iter()
                                .find_map(|(p, held)| (p == peer).then_some(held));
                            match held {
                                // A different secret is held: a conflict, never a success.
                                Some(held) if held != secret => {
                                    let _ = node.send(channel, &conflict(id));
                                }
                                Some(_) => {
                                    // The same secret again: confirmed once it is saved.
                                    if self.unconfirmed.iter().any(|(p, ..)| *p == peer) {
                                        self.unconfirmed.retain(|(p, ..)| *p != peer);
                                        self.unconfirmed.push((peer, id, channel));
                                    } else {
                                        let _ = node.send(channel, &ack(id));
                                    }
                                }
                                None if is_blocked(trust, &peer) => {
                                    let _ = node.send(channel, &conflict(id));
                                }
                                None => {
                                    node.set_psk(peer, secret);
                                    self.unconfirmed.retain(|(p, ..)| *p != peer);
                                    self.unconfirmed.push((peer, id, channel));
                                    self.dirty = true;
                                }
                            }
                            continue;
                        }
                        let Some((id, nick, message)) = decode(&buffer[..n]) else {
                            let _ = node.reset(channel);
                            self.inbound.retain(|c| *c != channel);
                            break;
                        };
                        if is_blocked(trust, &peer) {
                            let _ = node.reset(channel);
                            self.inbound.retain(|c| *c != channel);
                            break;
                        }
                        // A contact needs no request, a declined or too frequent sender is not
                        // heard, a full inbox keeps the sender waiting (no answer, it tries again).
                        let heard = self.last_heard.get(&peer).copied();
                        let calm = heard.is_none_or(|t| now_ms.saturating_sub(t) >= SENDER_GAP_MS);
                        let known = self.inbox.iter().any(|r| r.peer == peer && r.id == id);
                        if !known
                            && !is_contact(trust, &peer)
                            && !self.declined.contains_key(&peer)
                            && calm
                        {
                            if self.inbox.len() >= MAX_INBOX
                                && !self.inbox.iter().any(|r| r.peer == peer)
                            {
                                break;
                            }
                            self.inbox.retain(|r| r.peer != peer);
                            self.inbox.push(Incoming {
                                peer,
                                nick,
                                message,
                                id,
                                time_ms: now_ms,
                            });
                            self.last_heard.insert(peer, now_ms);
                            if self.last_heard.len() > MAX_HEARD {
                                self.last_heard
                                    .retain(|_, t| now_ms.saturating_sub(*t) < SENDER_GAP_MS);
                                while self.last_heard.len() > MAX_HEARD {
                                    let Some(oldest) = self
                                        .last_heard
                                        .iter()
                                        .min_by_key(|(_, t)| **t)
                                        .map(|(p, _)| *p)
                                    else {
                                        break;
                                    };
                                    self.last_heard.remove(&oldest);
                                }
                            }
                            self.dirty = true;
                        }
                        // Both sides asked each other: the one with the smaller identity answers.
                        if is_contact(trust, &peer)
                            && !node.has_psk(peer)
                            && self.sent.iter().any(|s| s.peer == peer)
                            && node.peer_id().as_bytes() < peer.as_bytes()
                        {
                            let _ = self.grant(node, peer, id, now_ms);
                        }
                        let _ = node.send(channel, &ack(id));
                    }
                    Err(_) => break,
                }
            }
        }
        let mut delivered = Vec::new();
        let open: Vec<(PeerId, ChannelId)> = self
            .out
            .iter()
            .filter_map(|(p, o)| match o {
                Out::Open(c) => Some((*p, *c)),
                Out::Opening(_) => None,
            })
            .collect();
        let mut buffer = [0u8; 16];
        for (peer, channel) in open {
            loop {
                match node.receive(channel, &mut buffer) {
                    Ok(0) | Err(crate::Error::NoChannel) => {
                        self.lost(&channel, now_ms);
                        break;
                    }
                    Ok(n) => {
                        if let Some(id) = decode_conflict(&buffer[..n]) {
                            // The other side holds another secret: the duty ends and the two pair
                            // in person. Our secret stays: removing it would turn the contact
                            // into one that needs none and open protected services.
                            if let Some(i) =
                                self.owed.iter().position(|o| o.peer == peer && o.id == id)
                            {
                                self.owed.remove(i);
                                self.dirty = true;
                            }
                        } else if let Some(id) = decode_ack(&buffer[..n]) {
                            if let Some(i) =
                                self.owed.iter().position(|o| o.peer == peer && o.id == id)
                            {
                                // The other side holds the secret: start over under it.
                                self.owed.remove(i);
                                self.dirty = true;
                                let _ = node.close_peer(peer);
                                break;
                            }
                            if let Some(s) = self
                                .sent
                                .iter_mut()
                                .find(|s| s.peer == peer && s.id == id && !s.delivered)
                            {
                                s.delivered = true;
                                self.dirty = true;
                                delivered.push((peer, id));
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
        delivered
    }

    fn transmit<const N: usize>(&mut self, node: &mut Node, trust: &TrustStore<N>, now_ms: u64) {
        let connected: Vec<PeerId> = node.peers().collect();
        let mut waiting: Vec<PeerId> = self
            .sent
            .iter()
            .filter(|s| !s.delivered)
            .map(|s| s.peer)
            .chain(self.owed.iter().map(|o| o.peer))
            .collect();
        waiting.sort_by_key(|p| *p.as_bytes());
        waiting.dedup();
        // A channel that has nothing left to carry ends.
        let idle: Vec<PeerId> = self
            .out
            .keys()
            .filter(|p| !waiting.contains(p))
            .copied()
            .collect();
        for peer in idle {
            if let Some(Out::Open(channel)) = self.out.remove(&peer) {
                let _ = node.finish(channel);
                self.sent_on.retain(|_, c| *c != channel);
            }
        }
        for peer in waiting {
            if is_blocked(trust, &peer) || self.retry_at.get(&peer).is_some_and(|t| *t > now_ms) {
                continue;
            }
            if !connected.contains(&peer) {
                // Not a neighbour: ask for a session over the mesh, over the air as well.
                self.retry_at.insert(peer, now_ms + RETRY_MS);
                let _ = node.connect_routed(DestId::of(&peer), Some(peer));
                continue;
            }
            match self.out.get(&peer) {
                None => {
                    if let Ok(channel) = node.open(peer, service(), Mode::Message) {
                        self.out.insert(peer, Out::Opening(channel));
                    } else {
                        self.retry_at.insert(peer, now_ms + RETRY_MS);
                    }
                }
                Some(Out::Opening(_)) => {}
                Some(Out::Open(channel)) => {
                    let channel = *channel;
                    let mut records: Vec<([u8; 8], Vec<u8>)> = self
                        .sent
                        .iter()
                        .filter(|s| s.peer == peer && !s.delivered)
                        .map(|s| (s.id, encode(s.id, &self.nick, &s.message)))
                        .collect();
                    if let Some(secret) = node
                        .psk_state()
                        .into_iter()
                        .find_map(|(p, secret)| (p == peer).then_some(secret))
                    {
                        records.extend(
                            self.owed
                                .iter()
                                .filter(|o| o.peer == peer)
                                .map(|o| (o.id, encode_grant(o.id, &secret))),
                        );
                    }
                    for (id, record) in records {
                        if self.sent_on.get(&id) == Some(&channel) {
                            continue;
                        }
                        if node.send(channel, &record).is_ok() {
                            self.sent_on.insert(id, channel);
                        } else {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// The requests and the senders that were declined, to keep between runs.
    pub fn save(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(STATE_VERSION);
        out.extend_from_slice(&(self.inbox.len() as u16).to_be_bytes());
        for r in &self.inbox {
            out.extend_from_slice(r.peer.as_bytes());
            out.extend_from_slice(&r.id);
            out.extend_from_slice(&r.time_ms.to_be_bytes());
            out.push(r.nick.len() as u8);
            out.extend_from_slice(r.nick.as_bytes());
            out.extend_from_slice(&(r.message.len() as u16).to_be_bytes());
            out.extend_from_slice(r.message.as_bytes());
        }
        out.extend_from_slice(&(self.sent.len() as u16).to_be_bytes());
        for s in &self.sent {
            out.extend_from_slice(s.peer.as_bytes());
            out.extend_from_slice(&s.id);
            out.extend_from_slice(&s.time_ms.to_be_bytes());
            out.push(u8::from(s.delivered));
            out.extend_from_slice(&(s.message.len() as u16).to_be_bytes());
            out.extend_from_slice(s.message.as_bytes());
        }
        out.extend_from_slice(&(self.declined.len() as u16).to_be_bytes());
        for (peer, at) in &self.declined {
            out.extend_from_slice(peer.as_bytes());
            out.extend_from_slice(&at.to_be_bytes());
        }
        out.extend_from_slice(&(self.owed.len() as u16).to_be_bytes());
        for o in &self.owed {
            out.extend_from_slice(o.peer.as_bytes());
            out.extend_from_slice(&o.id);
            out.extend_from_slice(&o.time_ms.to_be_bytes());
            out.extend_from_slice(&o.tag);
        }
        out
    }

    /// Strict: a damaged record is refused as a whole.
    pub fn restore(bytes: &[u8]) -> Result<Self, RequestError> {
        struct Reader<'a>(&'a [u8]);
        impl<'a> Reader<'a> {
            fn take(&mut self, n: usize) -> Result<&'a [u8], RequestError> {
                if self.0.len() < n {
                    return Err(RequestError::Damaged);
                }
                let (head, rest) = self.0.split_at(n);
                self.0 = rest;
                Ok(head)
            }
            fn u16(&mut self) -> Result<usize, RequestError> {
                let b = self.take(2)?;
                Ok(usize::from(u16::from_be_bytes([b[0], b[1]])))
            }
            fn u64(&mut self) -> Result<u64, RequestError> {
                Ok(u64::from_be_bytes(self.take(8)?.try_into().expect("eight")))
            }
            fn peer(&mut self) -> Result<PeerId, RequestError> {
                PeerId::decode(self.take(PEER_ID_LEN)?).map_err(|_| RequestError::Damaged)
            }
            fn id(&mut self) -> Result<[u8; 8], RequestError> {
                Ok(self.take(8)?.try_into().expect("eight"))
            }
            fn text(
                &mut self,
                len: usize,
                max: usize,
                empty: bool,
            ) -> Result<String, RequestError> {
                let text =
                    std::str::from_utf8(self.take(len)?).map_err(|_| RequestError::Damaged)?;
                if valid(text, max, empty) {
                    Ok(text.to_owned())
                } else {
                    Err(RequestError::Damaged)
                }
            }
        }
        let mut r = Reader(bytes);
        if r.take(4)? != MAGIC {
            return Err(RequestError::Damaged);
        }
        let version = r.take(1)?[0];
        if !(1..=STATE_VERSION).contains(&version) {
            return Err(RequestError::Damaged);
        }
        let mut requests = Self::new();
        let count = r.u16()?;
        if count > MAX_INBOX {
            return Err(RequestError::Damaged);
        }
        for _ in 0..count {
            let (peer, id, time_ms) = (r.peer()?, r.id()?, r.u64()?);
            let nick_len = usize::from(r.take(1)?[0]);
            let nick = r.text(nick_len, MAX_NICK, true)?;
            let len = r.u16()?;
            let message = r.text(len, MAX_MESSAGE, false)?;
            requests.inbox.push(Incoming {
                peer,
                nick,
                message,
                id,
                time_ms,
            });
        }
        let count = r.u16()?;
        if count > MAX_OUTBOX {
            return Err(RequestError::Damaged);
        }
        for _ in 0..count {
            let (peer, id, time_ms) = (r.peer()?, r.id()?, r.u64()?);
            let delivered = match r.take(1)?[0] {
                0 => false,
                1 => true,
                _ => return Err(RequestError::Damaged),
            };
            let len = r.u16()?;
            let message = r.text(len, MAX_MESSAGE, false)?;
            requests.sent.push(Sent {
                peer,
                id,
                message,
                time_ms,
                delivered,
            });
        }
        let count = r.u16()?;
        if count > MAX_DECLINED {
            return Err(RequestError::Damaged);
        }
        for _ in 0..count {
            let (peer, at) = (r.peer()?, r.u64()?);
            requests.declined.insert(peer, at);
        }
        // Version 2 knew no fingerprint: what it still owed cannot be checked and is dropped.
        if version >= 2 {
            let count = r.u16()?;
            if count > MAX_OUTBOX {
                return Err(RequestError::Damaged);
            }
            for _ in 0..count {
                let (peer, id, time_ms) = (r.peer()?, r.id()?, r.u64()?);
                if version >= 3 {
                    let tag: [u8; 8] = r.take(8)?.try_into().expect("eight");
                    requests.owed.push(Owed {
                        peer,
                        id,
                        time_ms,
                        tag,
                    });
                }
            }
        }
        if !r.0.is_empty() {
            return Err(RequestError::Damaged);
        }
        Ok(requests)
    }
}

#[cfg(test)]
mod tests;
