//! Temporary chat rooms (IM-Applications: chat). A room is a random id and a
//! random key that travel in an invite; whoever holds the invite can join,
//! read and write, nobody owns the room and nobody can be removed. A room
//! ends at the time in its invite and is forgotten then.
//!
//! No server: members announce themselves every minute on the topic of the
//! room, with a keyed tag that only holders of the key can make. The member
//! with the smaller identity of a pair opens a session to the other (routed
//! if needed) and a Message channel to `indiemesh/room/1`, proves the key
//! there and then both send texts to each other. Texts ride the end-to-end
//! sessions, so every text has an authentic author.

use crate::{ChannelId, DestId, Event, Mode, Node, Reason, ServiceId, TopicId};
use im_core::identity::PeerId;
use std::collections::{HashMap, HashSet, VecDeque};

pub const SERVICE_NAME: &str = "indiemesh/room/1";
pub const SCHEME: &str = "indiemesh-room:";
pub const MAX_ROOMS: usize = 8;
pub const MAX_NAME: usize = 16;
pub const MAX_TEXT: usize = 900;
pub const MAX_LOG: usize = 200;
/// Longest and shortest life of a room.
pub const MAX_HOURS: u32 = 7 * 24;
const PRESENCE_MS: u64 = 60_000;
const MEMBER_TTL_MS: u64 = 200_000;
const RETRY_MS: u64 = 15_000;
/// Minutes since 2026-01-01 00:00 UTC count the end of a room.
const EPOCH_S: u64 = 1_767_225_600;
const VERSION: u8 = 1;
const JOIN: u8 = 1;
const MSG: u8 = 2;
const JOINED: u8 = 3;
const MSG_HEAD: usize = 2 + 16 + 8 + 8 + 2;
const SEEN: usize = 64;

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RoomError {
    /// Not an invite, or one that is damaged.
    Invite,
    /// The room is over.
    Ended,
    /// `MAX_ROOMS` rooms are open.
    TooMany,
    /// Empty name, or the lifetime is zero or above `MAX_HOURS`.
    Arguments,
    /// No such room.
    Unknown,
    /// Empty, too long or with control characters.
    Text,
    /// The saved rooms are damaged.
    Damaged,
}

/// What the invite carries.
#[derive(Clone, Eq, PartialEq)]
pub struct Invite {
    pub id: [u8; 16],
    pub key: [u8; 32],
    pub end_ms: u64,
    pub name: String,
}

// The key is what the room is: it never goes into a log.
impl core::fmt::Debug for Invite {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Invite")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("end_ms", &self.end_ms)
            .finish_non_exhaustive()
    }
}

const BASE32: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

fn base32(bytes: &[u8]) -> String {
    let mut out = String::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(char::from(BASE32[((buffer >> bits) & 31) as usize]));
        }
    }
    if bits > 0 {
        out.push(char::from(BASE32[((buffer << (5 - bits)) & 31) as usize]));
    }
    out
}

fn unbase32(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let (mut buffer, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let value = BASE32.iter().position(|b| *b == c.to_ascii_lowercase())? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    // The padding bits are zero in a canonical invite.
    (buffer & ((1 << bits) - 1) == 0).then_some(out)
}

impl Invite {
    /// `indiemesh-room:` and base32 of version, id, key, end (minutes since 2026), name.
    pub fn link(&self) -> String {
        let minutes = (self.end_ms / 1000).saturating_sub(EPOCH_S) / 60;
        let mut data = vec![VERSION];
        data.extend_from_slice(&self.id);
        data.extend_from_slice(&self.key);
        data.extend_from_slice(&(minutes as u32).to_be_bytes());
        data.push(self.name.len() as u8);
        data.extend_from_slice(self.name.as_bytes());
        format!("{SCHEME}{}", base32(&data))
    }

    pub fn parse(text: &str) -> Result<Self, RoomError> {
        let body = text
            .trim()
            .get(..SCHEME.len())
            .filter(|s| s.eq_ignore_ascii_case(SCHEME))
            .map(|_| &text.trim()[SCHEME.len()..])
            .ok_or(RoomError::Invite)?;
        let data = unbase32(body).ok_or(RoomError::Invite)?;
        if data.len() < 1 + 16 + 32 + 4 + 1
            || data[0] != VERSION
            || body.len() != (data.len() * 8).div_ceil(5)
        {
            return Err(RoomError::Invite);
        }
        let length = usize::from(data[53]);
        if data.len() != 54 + length || length == 0 || length > MAX_NAME {
            return Err(RoomError::Invite);
        }
        let name = std::str::from_utf8(&data[54..]).map_err(|_| RoomError::Invite)?;
        if name.chars().any(char::is_control) {
            return Err(RoomError::Invite);
        }
        let minutes = u32::from_be_bytes(data[49..53].try_into().expect("four octets"));
        Ok(Self {
            id: data[1..17].try_into().expect("sixteen octets"),
            key: data[17..49].try_into().expect("thirty-two octets"),
            end_ms: (EPOCH_S + u64::from(minutes) * 60) * 1000,
            name: name.to_owned(),
        })
    }
}

pub(crate) fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 16] {
    let mac = im_core::mac::hmac_sha256(key, parts);
    let mut tag = [0; 16];
    tag.copy_from_slice(&mac[..16]);
    tag
}

pub(crate) const PRESENCE: &[u8] = b"IndieMesh/IM-0052/v1/room-presence:";
pub(crate) const JOIN_LABEL: &[u8] = b"IndieMesh/IM-0052/v1/room-join:";
pub(crate) const JOINED_LABEL: &[u8] = b"IndieMesh/IM-0052/v1/room-joined:";

fn valid(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= MAX_TEXT
        && !text
            .chars()
            .any(|c| c.is_control() && c != '\n' && c != '\t')
}

/// One message of a room.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Entry {
    pub counter: u64,
    /// `None` for the own texts.
    pub author: Option<PeerId>,
    pub time_ms: u64,
    pub text: String,
}

struct Room {
    invite: Invite,
    topic: TopicId,
    log: VecDeque<Entry>,
    counter: u64,
    read: u64,
    seen: VecDeque<[u8; 8]>,
    members: HashMap<PeerId, u64>,
    next_presence_ms: u64,
}

/// What a client shows of a room.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Info {
    pub id: [u8; 16],
    pub name: String,
    pub end_ms: u64,
    /// People heard lately, the own device not counted.
    pub members: usize,
    pub unread: usize,
    /// Time of the newest text, 0 for a room that is still empty.
    pub last_ms: u64,
    /// Whether the newest text is the own one.
    pub last_mine: bool,
}

struct Chan {
    channel: ChannelId,
    ready: bool,
    joined: HashSet<[u8; 16]>,
    asked: HashSet<[u8; 16]>,
}

#[derive(Default)]
pub struct Rooms {
    rooms: Vec<Room>,
    chans: HashMap<PeerId, Chan>,
    retry_at: HashMap<PeerId, u64>,
    outgoing: Vec<Outgoing>,
    subscribed: bool,
    changed: bool,
}

struct Outgoing {
    room: [u8; 16],
    message: [u8; 8],
    time_ms: u64,
    text: String,
}

pub fn id_text(id: &[u8; 16]) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

fn id_parse(text: &str) -> Option<[u8; 16]> {
    if text.len() != 32 || !text.is_ascii() {
        return None;
    }
    let mut id = [0; 16];
    for (i, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(id)
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    getrandom::fill(&mut out).expect("the system provides randomness");
    out
}

impl Rooms {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, invite: Invite) {
        self.rooms.push(Room {
            topic: TopicId::from_bytes(invite.id),
            invite,
            log: VecDeque::new(),
            counter: 0,
            read: 0,
            seen: VecDeque::new(),
            members: HashMap::new(),
            next_presence_ms: 0,
        });
        self.subscribed = false;
        self.changed = true;
    }

    /// A new room for `hours`; the invite to hand out.
    pub fn create(&mut self, name: &str, hours: u32, now_ms: u64) -> Result<Invite, RoomError> {
        let name = name.trim();
        if name.is_empty()
            || name.len() > MAX_NAME
            || name.chars().any(char::is_control)
            || hours == 0
            || hours > MAX_HOURS
        {
            return Err(RoomError::Arguments);
        }
        if self.rooms.len() >= MAX_ROOMS {
            return Err(RoomError::TooMany);
        }
        let invite = Invite {
            id: random(),
            key: random(),
            end_ms: now_ms + u64::from(hours) * 3_600_000,
            name: name.to_owned(),
        };
        self.add(invite.clone());
        Ok(invite)
    }

    /// Joins the room of an invite (again is fine).
    pub fn join(&mut self, link: &str, now_ms: u64) -> Result<[u8; 16], RoomError> {
        let invite = Invite::parse(link)?;
        if invite.end_ms <= now_ms {
            return Err(RoomError::Ended);
        }
        if !self.rooms.iter().any(|r| r.invite.id == invite.id) {
            if self.rooms.len() >= MAX_ROOMS {
                return Err(RoomError::TooMany);
            }
            let id = invite.id;
            self.add(invite);
            return Ok(id);
        }
        Ok(invite.id)
    }

    pub fn leave(&mut self, id: &str) -> Result<(), RoomError> {
        let at = self.find(id)?;
        self.rooms.remove(at);
        self.subscribed = false;
        self.changed = true;
        Ok(())
    }

    fn find(&self, id: &str) -> Result<usize, RoomError> {
        let id = id_parse(id).ok_or(RoomError::Unknown)?;
        self.rooms
            .iter()
            .position(|r| r.invite.id == id)
            .ok_or(RoomError::Unknown)
    }

    /// The key of every room that is open, to check the proof of a file offer.
    pub fn keys(&self) -> HashMap<[u8; 16], [u8; 32]> {
        self.rooms
            .iter()
            .map(|r| (r.invite.id, r.invite.key))
            .collect()
    }

    /// The raw id of a room that is open.
    pub fn room_id(&self, id: &str) -> Result<[u8; 16], RoomError> {
        Ok(self.rooms[self.find(id)?].invite.id)
    }

    /// Members heard in the last 200 seconds, the newest first.
    pub fn members(&self, id: &str, now_ms: u64) -> Result<Vec<PeerId>, RoomError> {
        let room = &self.rooms[self.find(id)?];
        let mut heard: Vec<(&PeerId, &u64)> = room
            .members
            .iter()
            .filter(|(_, t)| now_ms.saturating_sub(**t) < MEMBER_TTL_MS)
            .collect();
        heard.sort_by(|a, b| b.1.cmp(a.1));
        Ok(heard.into_iter().map(|(p, _)| *p).collect())
    }

    pub fn invite(&self, id: &str) -> Result<String, RoomError> {
        Ok(self.rooms[self.find(id)?].invite.link())
    }

    /// Writes a text into the room; it goes out at the next poll.
    pub fn send(&mut self, id: &str, text: &str, now_ms: u64) -> Result<(), RoomError> {
        let text = text.trim_end();
        if !valid(text) {
            return Err(RoomError::Text);
        }
        let at = self.find(id)?;
        let room = &mut self.rooms[at];
        let message = random::<8>();
        room.seen.push_back(message);
        Self::record(room, None, now_ms, text);
        self.outgoing.push(Outgoing {
            room: room.invite.id,
            message,
            time_ms: now_ms,
            text: text.to_owned(),
        });
        Ok(())
    }

    fn record(room: &mut Room, author: Option<PeerId>, time_ms: u64, text: &str) {
        room.counter += 1;
        room.log.push_back(Entry {
            counter: room.counter,
            author,
            time_ms,
            text: text.to_owned(),
        });
        while room.log.len() > MAX_LOG {
            room.log.pop_front();
        }
    }

    pub fn log(&self, id: &str, since: u64) -> Result<Vec<&Entry>, RoomError> {
        let room = &self.rooms[self.find(id)?];
        Ok(room.log.iter().filter(|e| e.counter > since).collect())
    }

    pub fn read(&mut self, id: &str) -> Result<(), RoomError> {
        let at = self.find(id)?;
        let room = &mut self.rooms[at];
        room.read = room.counter;
        Ok(())
    }

    pub fn list(&self, now_ms: u64) -> Vec<Info> {
        self.rooms
            .iter()
            .map(|r| Info {
                id: r.invite.id,
                name: r.invite.name.clone(),
                end_ms: r.invite.end_ms,
                members: r
                    .members
                    .values()
                    .filter(|t| now_ms.saturating_sub(**t) < MEMBER_TTL_MS)
                    .count(),
                unread: r
                    .log
                    .iter()
                    .filter(|e| e.counter > r.read && e.author.is_some())
                    .count(),
                last_ms: r.log.back().map_or(0, |e| e.time_ms),
                last_mine: r.log.back().is_some_and(|e| e.author.is_none()),
            })
            .collect()
    }

    /// True once after something worth saving changed (rooms joined or left).
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// The rooms to keep between runs: invites only, no texts.
    pub fn save(&self) -> Vec<u8> {
        let mut out = vec![VERSION, self.rooms.len() as u8];
        for room in &self.rooms {
            let link = room.invite.link();
            out.extend_from_slice(&(link.len() as u16).to_be_bytes());
            out.extend_from_slice(link.as_bytes());
        }
        out
    }

    pub fn restore(bytes: &[u8], now_ms: u64) -> Result<Self, RoomError> {
        let mut rooms = Self::new();
        let (head, mut rest) = bytes.split_at_checked(2).ok_or(RoomError::Damaged)?;
        if head[0] != VERSION || usize::from(head[1]) > MAX_ROOMS {
            return Err(RoomError::Damaged);
        }
        for _ in 0..head[1] {
            let (len, tail) = rest.split_at_checked(2).ok_or(RoomError::Damaged)?;
            let len = usize::from(u16::from_be_bytes([len[0], len[1]]));
            let (link, tail) = tail.split_at_checked(len).ok_or(RoomError::Damaged)?;
            let link = std::str::from_utf8(link).map_err(|_| RoomError::Damaged)?;
            let invite = Invite::parse(link).map_err(|_| RoomError::Damaged)?;
            if invite.end_ms > now_ms {
                rooms.add(invite);
            }
            rest = tail;
        }
        if !rest.is_empty() {
            return Err(RoomError::Damaged);
        }
        rooms.changed = false;
        Ok(rooms)
    }
}

pub(crate) fn message_record(
    room: &[u8; 16],
    message: [u8; 8],
    time_ms: u64,
    text: &str,
) -> Vec<u8> {
    let mut record = vec![VERSION, MSG];
    record.extend_from_slice(room);
    record.extend_from_slice(&message);
    record.extend_from_slice(&time_ms.to_be_bytes());
    record.extend_from_slice(&(text.len() as u16).to_be_bytes());
    record.extend_from_slice(text.as_bytes());
    record
}

fn smaller(a: &PeerId, b: &PeerId) -> bool {
    a.as_bytes() < b.as_bytes()
}

impl Rooms {
    /// Call it after every `Node::poll` with that poll's events.
    pub fn poll(&mut self, node: &mut Node, events: &[Event], now_ms: u64) {
        let before = self.rooms.len();
        self.rooms.retain(|r| r.invite.end_ms > now_ms);
        // Members not heard for a while and retry times that have passed are no use any more.
        for room in &mut self.rooms {
            room.members
                .retain(|_, t| now_ms.saturating_sub(*t) < MEMBER_TTL_MS);
        }
        self.retry_at.retain(|_, t| *t > now_ms);
        if self.rooms.len() != before {
            self.subscribed = false;
            self.changed = true;
        }
        if self.rooms.is_empty() && self.chans.is_empty() {
            return;
        }
        let me = node.peer_id();
        let _ = node.listen(service());
        if !self.subscribed {
            let topics: Vec<TopicId> = self.rooms.iter().map(|r| r.topic).collect();
            self.subscribed = node.subscribe(&topics).is_ok();
        }
        for event in events {
            self.event(node, event, me, now_ms);
        }
        self.announce(node, me, now_ms);
        self.drive(node, me, now_ms);
        self.receive(node, now_ms);
        self.dispatch(node);
    }

    fn event(&mut self, node: &mut Node, event: &Event, me: PeerId, now_ms: u64) {
        match event {
            Event::Topic(m) => {
                let Some(room) = self.rooms.iter_mut().find(|r| r.topic == m.topic) else {
                    return;
                };
                let tag = hmac(
                    &room.invite.key,
                    &[PRESENCE, &room.invite.id, m.publisher.as_bytes()],
                );
                if m.publisher != me && m.payload == tag {
                    let known = room
                        .members
                        .get(&m.publisher)
                        .is_some_and(|t| now_ms.saturating_sub(*t) < MEMBER_TTL_MS);
                    room.members.insert(m.publisher, now_ms);
                    // A new face hears at once that we are here too.
                    if !known {
                        room.next_presence_ms = room.next_presence_ms.min(now_ms);
                    }
                }
            }
            Event::Incoming {
                channel,
                service: id,
                ..
            } if *id == service() => {
                let peer = channel.peer();
                if smaller(&peer, &me)
                    && !self.chans.contains_key(&peer)
                    && node.accept(*channel).is_ok()
                {
                    self.chans.insert(
                        peer,
                        Chan {
                            channel: *channel,
                            ready: true,
                            joined: HashSet::new(),
                            asked: HashSet::new(),
                        },
                    );
                } else {
                    let _ = node.reject(*channel, Reason::Refused);
                }
            }
            Event::Accepted(channel) => {
                if let Some(c) = self.chans.get_mut(&channel.peer()) {
                    if c.channel == *channel {
                        c.ready = true;
                    }
                }
            }
            Event::Rejected(channel, _) | Event::Reset(channel) => {
                self.drop_channel(channel, now_ms);
            }
            Event::PeerClosed(peer) => {
                self.chans.remove(peer);
            }
            _ => {}
        }
    }

    fn drop_channel(&mut self, channel: &ChannelId, now_ms: u64) {
        let peer = channel.peer();
        if self.chans.get(&peer).is_some_and(|c| c.channel == *channel) {
            self.chans.remove(&peer);
            self.retry_at.insert(peer, now_ms + RETRY_MS);
        }
    }

    fn announce(&mut self, node: &mut Node, me: PeerId, now_ms: u64) {
        for room in &mut self.rooms {
            if room.next_presence_ms > now_ms {
                continue;
            }
            let tag = hmac(
                &room.invite.key,
                &[PRESENCE, &room.invite.id, me.as_bytes()],
            );
            if node.publish(room.topic, &tag).is_ok() {
                let jitter = u64::from(random::<1>()[0]) * PRESENCE_MS / 4 / 255;
                room.next_presence_ms = now_ms + PRESENCE_MS * 3 / 4 + jitter;
            } else {
                room.next_presence_ms = now_ms + RETRY_MS;
            }
        }
    }

    /// The member with the smaller identity of a pair opens the session, the
    /// channel and the join; the other side only answers.
    fn drive(&mut self, node: &mut Node, me: PeerId, now_ms: u64) {
        let sessions: Vec<PeerId> = node.peers().collect();
        let mut wanted: Vec<(PeerId, [u8; 16])> = Vec::new();
        for room in &self.rooms {
            for (peer, seen) in &room.members {
                if now_ms.saturating_sub(*seen) < MEMBER_TTL_MS && smaller(&me, peer) {
                    wanted.push((*peer, room.invite.id));
                }
            }
        }
        for (peer, room_id) in wanted {
            if self.retry_at.get(&peer).is_some_and(|t| *t > now_ms) {
                continue;
            }
            if !sessions.contains(&peer) {
                self.retry_at.insert(peer, now_ms + RETRY_MS);
                let _ = node.connect_routed(DestId::of(&peer), Some(peer));
                continue;
            }
            let Some(chan) = self.chans.get_mut(&peer) else {
                match node.open(peer, service(), Mode::Message) {
                    Ok(channel) => {
                        self.chans.insert(
                            peer,
                            Chan {
                                channel,
                                ready: false,
                                joined: HashSet::new(),
                                asked: HashSet::new(),
                            },
                        );
                    }
                    Err(_) => {
                        self.retry_at.insert(peer, now_ms + RETRY_MS);
                    }
                }
                continue;
            };
            if chan.ready && !chan.joined.contains(&room_id) && chan.asked.insert(room_id) {
                let Some(room) = self.rooms.iter().find(|r| r.invite.id == room_id) else {
                    continue;
                };
                let tag = hmac(
                    &room.invite.key,
                    &[JOIN_LABEL, &room_id, me.as_bytes(), peer.as_bytes()],
                );
                let mut record = vec![VERSION, JOIN];
                record.extend_from_slice(&room_id);
                record.extend_from_slice(&tag);
                if node.send(chan.channel, &record).is_err() {
                    chan.asked.remove(&room_id);
                }
            }
        }
    }

    fn receive(&mut self, node: &mut Node, now_ms: u64) {
        let me = node.peer_id();
        let peers: Vec<PeerId> = self.chans.keys().copied().collect();
        let mut buffer = [0u8; MSG_HEAD + MAX_TEXT + 64];
        for peer in peers {
            let Some(channel) = self.chans.get(&peer).map(|c| c.channel) else {
                continue;
            };
            loop {
                match node.receive(channel, &mut buffer) {
                    Ok(0) | Err(crate::Error::NoChannel) => {
                        self.drop_channel(&channel, now_ms);
                        let _ = node.finish(channel);
                        break;
                    }
                    Ok(n) => {
                        if !self.record_in(node, me, peer, &buffer[..n], now_ms) {
                            let _ = node.reset(channel);
                            self.drop_channel(&channel, now_ms);
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    }

    /// False if the record breaks the rules and the channel must go.
    fn record_in(
        &mut self,
        node: &mut Node,
        me: PeerId,
        peer: PeerId,
        bytes: &[u8],
        now_ms: u64,
    ) -> bool {
        if bytes.len() < 18 || bytes[0] != VERSION {
            return false;
        }
        let room_id: [u8; 16] = bytes[2..18].try_into().expect("sixteen octets");
        let Some(at) = self.rooms.iter().position(|r| r.invite.id == room_id) else {
            // A room this device left or never had: not a protocol error.
            return bytes[1] == MSG || bytes[1] == JOIN || bytes[1] == JOINED;
        };
        let key = self.rooms[at].invite.key;
        // The opener of a channel is the smaller identity.
        let (opener, acceptor) = if smaller(&me, &peer) {
            (me, peer)
        } else {
            (peer, me)
        };
        match bytes[1] {
            JOIN if bytes.len() == 34 && smaller(&peer, &me) => {
                let tag = hmac(
                    &key,
                    &[JOIN_LABEL, &room_id, opener.as_bytes(), acceptor.as_bytes()],
                );
                if bytes[18..] != tag {
                    return false;
                }
                let answer = hmac(
                    &key,
                    &[
                        JOINED_LABEL,
                        &room_id,
                        opener.as_bytes(),
                        acceptor.as_bytes(),
                    ],
                );
                let mut record = vec![VERSION, JOINED];
                record.extend_from_slice(&room_id);
                record.extend_from_slice(&answer);
                let Some(chan) = self.chans.get_mut(&peer) else {
                    return false;
                };
                chan.joined.insert(room_id);
                let _ = node.send(chan.channel, &record);
                self.rooms[at].members.insert(peer, now_ms);
                true
            }
            JOINED if bytes.len() == 34 && smaller(&me, &peer) => {
                let tag = hmac(
                    &key,
                    &[
                        JOINED_LABEL,
                        &room_id,
                        opener.as_bytes(),
                        acceptor.as_bytes(),
                    ],
                );
                if bytes[18..] != tag {
                    return false;
                }
                if let Some(chan) = self.chans.get_mut(&peer) {
                    chan.joined.insert(room_id);
                }
                self.rooms[at].members.insert(peer, now_ms);
                true
            }
            MSG if bytes.len() >= MSG_HEAD => {
                if !self
                    .chans
                    .get(&peer)
                    .is_some_and(|c| c.joined.contains(&room_id))
                {
                    return false;
                }
                let message: [u8; 8] = bytes[18..26].try_into().expect("eight octets");
                let time_ms = u64::from_be_bytes(bytes[26..34].try_into().expect("eight octets"));
                let len = usize::from(u16::from_be_bytes([bytes[34], bytes[35]]));
                let Some(text) = bytes
                    .get(MSG_HEAD..)
                    .filter(|t| t.len() == len)
                    .and_then(|t| std::str::from_utf8(t).ok())
                    .filter(|t| valid(t))
                else {
                    return false;
                };
                let room = &mut self.rooms[at];
                if !room.seen.contains(&message) {
                    room.seen.push_back(message);
                    if room.seen.len() > SEEN {
                        room.seen.pop_front();
                    }
                    Self::record(room, Some(peer), time_ms, text);
                }
                room.members.insert(peer, now_ms);
                true
            }
            _ => false,
        }
    }

    fn dispatch(&mut self, node: &mut Node) {
        for out in std::mem::take(&mut self.outgoing) {
            let record = message_record(&out.room, out.message, out.time_ms, &out.text);
            for chan in self.chans.values().filter(|c| c.joined.contains(&out.room)) {
                let _ = node.send(chan.channel, &record);
            }
        }
    }
}

#[cfg(test)]
mod tests;
