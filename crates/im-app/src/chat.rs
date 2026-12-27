//! Direct chat (IM-Applications: chat). A text goes to a contact over a
//! Message channel of the service `indiemesh/chat/1`; the contact answers
//! every record with an acknowledgement, which is what "delivered" means.
//! Only people the user added (trusted with `Caps::MESSAGE`) are served, all
//! others are refused. A text for somebody who is not connected waits in a
//! bounded outbox and is sent when the session is up; the receiver drops
//! duplicates by message id, so a resend after a lost acknowledgement is safe.

use crate::{ChannelId, Event, Mode, Node, Reason, ServiceId};
use im_core::{
    identity::{PeerId, PEER_ID_LEN},
    trust::{Caps, Level, TrustStore},
};
use std::collections::{HashMap, VecDeque};

pub const SERVICE_NAME: &str = "indiemesh/chat/1";
/// Longest text in octets of UTF-8; a sealed copy still fits a mailbox.
pub const MAX_TEXT: usize = 900;
/// Messages kept per contact.
pub const MAX_HISTORY: usize = 500;
/// Texts waiting for contacts that are not connected.
pub const MAX_OUTBOX: usize = 64;
/// How long a text waits for its contact.
pub const OUTBOX_LIFETIME_MS: u64 = 7 * 24 * 3_600_000;
/// Wait before the next try after a refused or lost channel.
const RETRY_MS: u64 = 15_000;
const SEEN: usize = 64;
const VERSION: u8 = 1;
const TEXT: u8 = 1;
const ACK: u8 = 2;
const PING: u8 = 3;
/// Pings from one contact closer than this are dropped.
pub const PING_GAP_MS: u64 = 10_000;
const HEAD: usize = 20;
const MAGIC: [u8; 4] = *b"IMCH";

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ChatError {
    /// Empty, longer than `MAX_TEXT`, or with control characters other than
    /// line breaks and tabs.
    InvalidText,
    /// `MAX_OUTBOX` texts are waiting already.
    OutboxFull,
    /// A ping went to this contact a moment ago.
    TooSoon,
    /// The saved chats are damaged.
    Damaged,
}

/// One message of a conversation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    /// Counts up over everything this node keeps; clients ask for what is above the last one they saw.
    pub counter: u64,
    pub id: [u8; 8],
    /// The sender's clock in milliseconds: shown as sent, never trusted.
    pub time_ms: u64,
    pub outgoing: bool,
    /// The contact acknowledged it (outgoing messages only).
    pub delivered: bool,
    /// Incoming messages: a client showed it. Outgoing ones count as read.
    pub read: bool,
    /// A ping: no text, a signal that asks for attention.
    pub ping: bool,
    pub text: String,
}

struct Queued {
    peer: PeerId,
    id: [u8; 8],
    time_ms: u64,
    queued_ms: u64,
    text: String,
    ping: bool,
    sent_on: Option<ChannelId>,
}

enum Out {
    Opening(ChannelId),
    Open(ChannelId),
}

#[derive(Default)]
pub struct Chat {
    history: HashMap<PeerId, VecDeque<Entry>>,
    outbox: Vec<Queued>,
    out: HashMap<PeerId, Out>,
    retry_at: HashMap<PeerId, u64>,
    inbound: Vec<ChannelId>,
    seen: HashMap<PeerId, VecDeque<[u8; 8]>>,
    last_ping: HashMap<PeerId, u64>,
    counter: u64,
    dirty: bool,
}

fn valid(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= MAX_TEXT
        && !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
}

pub(crate) fn encode(id: [u8; 8], time_ms: u64, text: &str) -> Vec<u8> {
    let mut out = vec![VERSION, TEXT];
    out.extend_from_slice(&id);
    out.extend_from_slice(&time_ms.to_be_bytes());
    out.extend_from_slice(&(text.len() as u16).to_be_bytes());
    out.extend_from_slice(text.as_bytes());
    out
}

pub(crate) fn encode_ping(id: [u8; 8], time_ms: u64) -> Vec<u8> {
    let mut out = vec![VERSION, PING];
    out.extend_from_slice(&id);
    out.extend_from_slice(&time_ms.to_be_bytes());
    out
}

/// Strict: the exact length and a valid text; a ping has an empty text.
fn decode(bytes: &[u8]) -> Option<([u8; 8], u64, String, bool)> {
    if bytes.len() == 18 && bytes[0] == VERSION && bytes[1] == PING {
        return Some((
            bytes[2..10].try_into().expect("eight octets"),
            u64::from_be_bytes(bytes[10..18].try_into().expect("eight octets")),
            String::new(),
            true,
        ));
    }
    if bytes.len() < HEAD || bytes[0] != VERSION || bytes[1] != TEXT {
        return None;
    }
    let len = usize::from(u16::from_be_bytes([bytes[18], bytes[19]]));
    if bytes.len() != HEAD + len {
        return None;
    }
    let text = std::str::from_utf8(&bytes[HEAD..]).ok()?;
    valid(text).then(|| {
        (
            bytes[2..10].try_into().expect("eight octets"),
            u64::from_be_bytes(bytes[10..18].try_into().expect("eight octets")),
            text.to_owned(),
            false,
        )
    })
}

pub(crate) fn ack(id: [u8; 8]) -> Vec<u8> {
    let mut out = vec![VERSION, ACK];
    out.extend_from_slice(&id);
    out
}

fn decode_ack(bytes: &[u8]) -> Option<[u8; 8]> {
    match bytes {
        [VERSION, ACK, id @ ..] if id.len() == 8 => id.try_into().ok(),
        _ => None,
    }
}

fn random_id() -> [u8; 8] {
    let mut id = [0; 8];
    getrandom::fill(&mut id).expect("the system provides randomness");
    id
}

fn allowed<const N: usize>(trust: &TrustStore<N>, peer: &PeerId) -> bool {
    trust
        .get(peer)
        .is_some_and(|e| e.level() == Level::Verified && e.caps().contains(Caps::MESSAGE))
}

impl Chat {
    pub fn new() -> Self {
        Self::default()
    }

    /// Queues a text for a contact; the counter of its entry.
    pub fn send(&mut self, peer: PeerId, text: &str, now_ms: u64) -> Result<u64, ChatError> {
        let text = text.trim_end();
        if !valid(text) {
            return Err(ChatError::InvalidText);
        }
        if self.outbox.len() >= MAX_OUTBOX {
            return Err(ChatError::OutboxFull);
        }
        let id = random_id();
        self.outbox.push(Queued {
            peer,
            id,
            time_ms: now_ms,
            queued_ms: now_ms,
            text: text.to_owned(),
            ping: false,
            sent_on: None,
        });
        Ok(self.record(peer, id, now_ms, true, text, false))
    }

    /// Queues a ping for a contact, at most one every `PING_GAP_MS`.
    pub fn ping(&mut self, peer: PeerId, now_ms: u64) -> Result<u64, ChatError> {
        if self
            .last_ping
            .get(&peer)
            .is_some_and(|t| now_ms.saturating_sub(*t) < PING_GAP_MS)
        {
            return Err(ChatError::TooSoon);
        }
        if self.outbox.len() >= MAX_OUTBOX {
            return Err(ChatError::OutboxFull);
        }
        self.last_ping.insert(peer, now_ms);
        let id = random_id();
        self.outbox.push(Queued {
            peer,
            id,
            time_ms: now_ms,
            queued_ms: now_ms,
            text: String::new(),
            ping: true,
            sent_on: None,
        });
        Ok(self.record(peer, id, now_ms, true, "", true))
    }

    fn record(
        &mut self,
        peer: PeerId,
        id: [u8; 8],
        time_ms: u64,
        outgoing: bool,
        text: &str,
        ping: bool,
    ) -> u64 {
        self.counter += 1;
        self.dirty = true;
        let list = self.history.entry(peer).or_default();
        list.push_back(Entry {
            counter: self.counter,
            id,
            time_ms,
            outgoing,
            delivered: false,
            read: outgoing,
            ping,
            text: text.to_owned(),
        });
        while list.len() > MAX_HISTORY {
            list.pop_front();
        }
        self.counter
    }

    /// Puts a message that did not travel over chat (the first words of a contact request) at the
    /// top of a conversation. `delivered` marks an outgoing one as arrived.
    pub fn note(&mut self, peer: PeerId, id: [u8; 8], time_ms: u64, outgoing: bool, text: &str) {
        if valid(text) {
            self.record(peer, id, time_ms, outgoing, text, false);
        }
    }

    /// Marks the outgoing message `id` as delivered.
    pub fn mark_delivered(&mut self, peer: &PeerId, id: [u8; 8]) {
        if let Some(entry) = self
            .history
            .get_mut(peer)
            .and_then(|l| l.iter_mut().find(|e| e.outgoing && e.id == id))
        {
            entry.delivered = true;
            self.dirty = true;
        }
    }

    /// The messages with a counter above `since` (0 for all), oldest first.
    pub fn log(&self, peer: &PeerId, since: u64) -> Vec<&Entry> {
        self.history
            .get(peer)
            .map(|list| list.iter().filter(|e| e.counter > since).collect())
            .unwrap_or_default()
    }

    /// People with a conversation, and the counter of the newest message of each.
    pub fn chats(&self) -> Vec<(PeerId, u64)> {
        let mut list: Vec<(PeerId, u64)> = self
            .history
            .iter()
            .filter_map(|(p, l)| l.back().map(|e| (*p, e.counter)))
            .collect();
        list.sort_by_key(|(_, newest)| std::cmp::Reverse(*newest));
        list
    }

    /// The newest message and the number of unread ones for every conversation, newest first.
    pub fn summaries(&self) -> Vec<(PeerId, &Entry, usize)> {
        let mut list: Vec<(PeerId, &Entry, usize)> = self
            .history
            .iter()
            .filter_map(|(p, l)| {
                l.back()
                    .map(|e| (*p, e, l.iter().filter(|x| !x.read).count()))
            })
            .collect();
        list.sort_by_key(|(_, e, _)| std::cmp::Reverse(e.counter));
        list
    }

    /// Texts that wait for a contact.
    pub fn waiting(&self, peer: &PeerId) -> usize {
        self.outbox.iter().filter(|q| q.peer == *peer).count()
    }

    /// True once after something worth saving changed.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    /// Marks everything of a conversation as read.
    pub fn mark_read(&mut self, peer: &PeerId) {
        if let Some(list) = self.history.get_mut(peer) {
            for e in list.iter_mut().filter(|e| !e.read) {
                e.read = true;
                self.dirty = true;
            }
        }
    }

    /// Unread incoming messages per person.
    pub fn unread(&self) -> Vec<(PeerId, usize)> {
        self.history
            .iter()
            .map(|(p, l)| (*p, l.iter().filter(|e| !e.read).count()))
            .filter(|(_, n)| *n > 0)
            .collect()
    }

    /// Texts waiting for anybody.
    pub fn waiting_total(&self) -> usize {
        self.outbox.len()
    }

    /// Forgets a conversation, its waiting texts included.
    pub fn clear(&mut self, peer: &PeerId) {
        self.dirty = true;
        self.history.remove(peer);
        self.outbox.retain(|q| q.peer != *peer);
        self.seen.remove(peer);
        self.last_ping.remove(peer);
    }

    /// Call it after every `Node::poll` with that poll's events.
    pub fn poll<const N: usize>(
        &mut self,
        node: &mut Node,
        trust: &TrustStore<N>,
        events: &[Event],
        now_ms: u64,
    ) {
        let _ = node.listen(service());
        self.retry_at.retain(|_, t| *t > now_ms);
        for event in events {
            match event {
                Event::Incoming {
                    channel,
                    service: id,
                    ..
                } if *id == service() => {
                    if allowed(trust, &channel.peer()) && node.accept(*channel).is_ok() {
                        self.inbound.push(*channel);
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
                Event::Rejected(channel, _) | Event::Reset(channel) => {
                    self.lost(channel, now_ms);
                }
                Event::PeerClosed(peer) => {
                    self.out.remove(peer);
                    self.inbound.retain(|c| c.peer() != *peer);
                }
                _ => {}
            }
        }
        self.receive(node, trust, now_ms);
        self.outbox
            .retain(|q| now_ms.saturating_sub(q.queued_ms) < OUTBOX_LIFETIME_MS);
        self.transmit(node, now_ms);
    }

    fn lost(&mut self, channel: &ChannelId, now_ms: u64) {
        self.inbound.retain(|c| c != channel);
        let peer = channel.peer();
        let ours = match self.out.get(&peer) {
            Some(Out::Opening(c) | Out::Open(c)) => c == channel,
            None => false,
        };
        if ours {
            self.out.remove(&peer);
            self.retry_at.insert(peer, now_ms + RETRY_MS);
        }
    }

    fn receive<const N: usize>(&mut self, node: &mut Node, trust: &TrustStore<N>, now_ms: u64) {
        let mut buffer = [0u8; HEAD + MAX_TEXT + 64];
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
                        let Some((id, time_ms, text, ping)) = decode(&buffer[..n]) else {
                            let _ = node.reset(channel);
                            self.inbound.retain(|c| *c != channel);
                            break;
                        };
                        if !allowed(trust, &peer) {
                            let _ = node.reset(channel);
                            self.inbound.retain(|c| *c != channel);
                            break;
                        }
                        let seen = self.seen.entry(peer).or_default();
                        if !seen.contains(&id) {
                            seen.push_back(id);
                            if seen.len() > SEEN {
                                seen.pop_front();
                            }
                            let calm = !ping
                                || self
                                    .last_ping
                                    .get(&peer)
                                    .is_none_or(|t| now_ms.saturating_sub(*t) >= PING_GAP_MS);
                            if ping && calm {
                                self.last_ping.insert(peer, now_ms);
                            }
                            if calm {
                                self.record(peer, id, time_ms, false, &text, ping);
                            }
                        }
                        let _ = node.send(channel, &ack(id));
                    }
                    Err(_) => break,
                }
            }
        }
        let peers: Vec<(PeerId, ChannelId)> = self
            .out
            .iter()
            .filter_map(|(p, o)| match o {
                Out::Open(c) => Some((*p, *c)),
                Out::Opening(_) => None,
            })
            .collect();
        let mut buffer = [0u8; 32];
        for (peer, channel) in peers {
            loop {
                match node.receive(channel, &mut buffer) {
                    Ok(0) | Err(crate::Error::NoChannel) => {
                        self.lost(&channel, now_ms);
                        break;
                    }
                    Ok(n) => {
                        if let Some(id) = decode_ack(&buffer[..n]) {
                            self.outbox.retain(|q| !(q.peer == peer && q.id == id));
                            if let Some(entry) = self
                                .history
                                .get_mut(&peer)
                                .and_then(|l| l.iter_mut().find(|e| e.outgoing && e.id == id))
                            {
                                entry.delivered = true;
                                self.dirty = true;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }

    fn transmit(&mut self, node: &mut Node, now_ms: u64) {
        let mut peers: Vec<PeerId> = self.outbox.iter().map(|q| q.peer).collect();
        peers.sort_by_key(|p| *p.as_bytes());
        peers.dedup();
        let connected: Vec<PeerId> = node.peers().collect();
        for peer in peers {
            if !connected.contains(&peer) {
                continue;
            }
            match self.out.get(&peer) {
                None => {
                    if self.retry_at.get(&peer).is_some_and(|t| *t > now_ms) {
                        continue;
                    }
                    if let Ok(channel) = node.open(peer, service(), Mode::Message) {
                        self.out.insert(peer, Out::Opening(channel));
                    } else {
                        self.retry_at.insert(peer, now_ms + RETRY_MS);
                    }
                }
                Some(Out::Opening(_)) => {}
                Some(Out::Open(channel)) => {
                    let channel = *channel;
                    for queued in self.outbox.iter_mut().filter(|q| q.peer == peer) {
                        if queued.sent_on == Some(channel) {
                            continue;
                        }
                        let record = if queued.ping {
                            encode_ping(queued.id, queued.time_ms)
                        } else {
                            encode(queued.id, queued.time_ms, &queued.text)
                        };
                        if node.send(channel, &record).is_ok() {
                            queued.sent_on = Some(channel);
                        } else {
                            break;
                        }
                    }
                }
            }
        }
    }

    /// The conversations and the waiting texts, to keep between runs.
    pub fn save(&self) -> Vec<u8> {
        let mut out = MAGIC.to_vec();
        out.push(VERSION);
        out.extend_from_slice(&(self.history.len() as u16).to_be_bytes());
        for (peer, list) in &self.history {
            out.extend_from_slice(peer.as_bytes());
            out.extend_from_slice(&(list.len() as u16).to_be_bytes());
            for e in list {
                out.push(
                    u8::from(e.outgoing)
                        | (u8::from(e.delivered) << 1)
                        | (u8::from(e.read) << 2)
                        | (u8::from(e.ping) << 3),
                );
                out.extend_from_slice(&e.id);
                out.extend_from_slice(&e.time_ms.to_be_bytes());
                out.extend_from_slice(&(e.text.len() as u16).to_be_bytes());
                out.extend_from_slice(e.text.as_bytes());
            }
        }
        // A ping that did not get out in time is not worth keeping.
        let kept: Vec<&Queued> = self.outbox.iter().filter(|q| !q.ping).collect();
        out.extend_from_slice(&(kept.len() as u16).to_be_bytes());
        for q in kept {
            out.extend_from_slice(q.peer.as_bytes());
            out.extend_from_slice(&q.id);
            out.extend_from_slice(&q.time_ms.to_be_bytes());
            out.extend_from_slice(&q.queued_ms.to_be_bytes());
            out.extend_from_slice(&(q.text.len() as u16).to_be_bytes());
            out.extend_from_slice(q.text.as_bytes());
        }
        out
    }

    /// Strict: a damaged file is refused as a whole.
    pub fn restore(bytes: &[u8]) -> Result<Self, ChatError> {
        struct Reader<'a>(&'a [u8]);
        impl<'a> Reader<'a> {
            fn take(&mut self, n: usize) -> Result<&'a [u8], ChatError> {
                if self.0.len() < n {
                    return Err(ChatError::Damaged);
                }
                let (head, rest) = self.0.split_at(n);
                self.0 = rest;
                Ok(head)
            }
            fn u16(&mut self) -> Result<usize, ChatError> {
                let b = self.take(2)?;
                Ok(usize::from(u16::from_be_bytes([b[0], b[1]])))
            }
            fn u64(&mut self) -> Result<u64, ChatError> {
                Ok(u64::from_be_bytes(self.take(8)?.try_into().expect("eight")))
            }
            fn peer(&mut self) -> Result<PeerId, ChatError> {
                PeerId::decode(self.take(PEER_ID_LEN)?).map_err(|_| ChatError::Damaged)
            }
            fn text(&mut self, ping: bool) -> Result<String, ChatError> {
                let len = self.u16()?;
                let text = std::str::from_utf8(self.take(len)?).map_err(|_| ChatError::Damaged)?;
                if ping && text.is_empty() || !ping && valid(text) {
                    Ok(text.to_owned())
                } else {
                    Err(ChatError::Damaged)
                }
            }
        }
        let mut r = Reader(bytes);
        if r.take(4)? != MAGIC || r.take(1)? != [VERSION] {
            return Err(ChatError::Damaged);
        }
        let mut chat = Self::new();
        let peers = r.u16()?;
        for _ in 0..peers {
            let peer = r.peer()?;
            let count = r.u16()?;
            if count > MAX_HISTORY || chat.history.contains_key(&peer) {
                return Err(ChatError::Damaged);
            }
            for _ in 0..count {
                let flags = r.take(1)?[0];
                if flags > 15 {
                    return Err(ChatError::Damaged);
                }
                let id: [u8; 8] = r.take(8)?.try_into().expect("eight");
                let time_ms = r.u64()?;
                let ping = flags & 8 != 0;
                let text = r.text(ping)?;
                chat.record(peer, id, time_ms, flags & 1 != 0, &text, ping);
                if let Some(entry) = chat.history.get_mut(&peer).and_then(|l| l.back_mut()) {
                    entry.delivered = flags & 2 != 0;
                    entry.read = flags & 4 != 0;
                }
            }
        }
        let waiting = r.u16()?;
        if waiting > MAX_OUTBOX {
            return Err(ChatError::Damaged);
        }
        for _ in 0..waiting {
            let peer = r.peer()?;
            let id: [u8; 8] = r.take(8)?.try_into().expect("eight");
            let time_ms = r.u64()?;
            let queued_ms = r.u64()?;
            let text = r.text(false)?;
            chat.outbox.push(Queued {
                peer,
                id,
                time_ms,
                queued_ms,
                text,
                ping: false,
                sent_on: None,
            });
        }
        if !r.0.is_empty() {
            return Err(ChatError::Damaged);
        }
        Ok(chat)
    }
}

#[cfg(test)]
mod tests;
