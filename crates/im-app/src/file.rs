//! Files and pictures between contacts (IM-Applications: files in chat).
//!
//! One Stream channel of the service `indiemesh/file/1` per file. The sender
//! writes an OFFER (id, size, SHA-256, name), the receiver answers ACCEPT with
//! the offset it already has (so an interrupted transfer resumes), the sender
//! streams the rest, and the receiver checks size and hash before it answers
//! DONE, which is what "delivered" means. Only contacts are served. A picture
//! up to `AUTO_PICTURE` octets is accepted at once, everything else waits for
//! `accept`. The name is only shown: files are kept under their id.

use crate::{ChannelId, Error, Event, Mode, Node, Reason, ServiceId};
use im_core::{
    identity::PeerId,
    trust::{Caps, Level, TrustStore},
};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const SERVICE_NAME: &str = "indiemesh/file/1";
pub const MAX_FILE: u32 = 16 << 20;
/// Largest picture that is accepted without a tap.
pub const AUTO_PICTURE: u32 = 4 << 20;
/// Transfers that may be unfinished at once.
pub const MAX_ACTIVE: usize = 8;
/// Octets of files kept (sent and received).
pub const MAX_STORE: u64 = 256 << 20;
pub const MAX_NAME: usize = 64;
/// The largest file in a room, the most transfers in flight there and the most members one
/// file goes to.
pub const MAX_ROOM_FILE: u32 = 4 << 20;
pub const MAX_ACTIVE_ROOM: usize = 32;
pub const ROOM_RECIPIENTS: usize = 8;
const VERSION: u8 = 1;
/// The saved list: version 2 adds the time of each transfer, version 3 the room; older ones are still read.
const LIST_VERSION: u8 = 3;
pub const OFFER: u8 = 1;
pub const ACCEPT: u8 = 2;
pub const REFUSE: u8 = 3;
pub const DONE: u8 = 4;
/// An OFFER for a room: the same fields, then the room id (16) and a proof (16).
pub const OFFER_ROOM: u8 = 5;
const ROOM_TAIL: usize = 32;
const ROOM_FILE_LABEL: &[u8] = b"IndieMesh/IM-0052/v1/room-file:";
const OFFER_HEAD: usize = 47;
const REPLY: usize = 14;
const CHUNK: usize = 4096;
const RETRY_MS: u64 = 15_000;
const MAX_TRIES: u32 = 5;
/// Entries kept in the list (the saved state holds the same number).
pub const MAX_ITEMS: usize = 1024;
/// Refused and failed incoming entries are forgotten after a day, offers nobody answered after a week.
const REFUSED_KEEP_MS: u64 = 24 * 3600 * 1000;
const OFFERED_KEEP_MS: u64 = 7 * 24 * 3600 * 1000;
const PRUNE_EVERY_MS: u64 = 60_000;

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

pub type FileId = [u8; 8];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileError {
    InvalidName,
    /// Empty or larger than `MAX_FILE`.
    InvalidSize,
    /// `MAX_ACTIVE` transfers are unfinished.
    TooMany,
    StoreFull,
    NoFile,
    Io,
}

impl From<io::Error> for FileError {
    fn from(_: io::Error) -> Self {
        FileError::Io
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    /// Outgoing: waiting for the contact or for a new try.
    Waiting,
    /// Incoming: offered, waiting for `accept` or `refuse`.
    Offered,
    /// Octets are moving.
    Active,
    Done,
    Refused,
    Failed,
}

impl State {
    fn finished(self) -> bool {
        matches!(self, State::Done | State::Refused | State::Failed)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Info {
    pub id: FileId,
    pub peer: PeerId,
    pub outgoing: bool,
    pub name: String,
    pub size: u32,
    pub state: State,
    /// Octets moved so far.
    pub done: u32,
    /// When it was sent or offered, in milliseconds on this device's clock.
    pub time_ms: u64,
    /// The room it was shared in, if any.
    pub room: Option<[u8; 16]>,
    /// For a file sent to a room, in `list_room`: members it went to and members that have it.
    pub recipients: u8,
    pub delivered: u8,
}

enum Stage {
    Idle,
    Opening,
    AwaitAnswer,
    Streaming,
    AwaitDone,
    Receiving,
}

struct Item {
    info: Info,
    hash: [u8; 32],
    channel: Option<ChannelId>,
    stage: Stage,
    tx: Vec<u8>,
    rx: Vec<u8>,
    /// Incoming: the user accepted before the sender was connected.
    accepted: bool,
    file: Option<File>,
    /// Outgoing: octets read from the file so far.
    read: u32,
    retry_at: u64,
    tries: u32,
    closing: bool,
}

pub struct Files {
    dir: PathBuf,
    room_keys: HashMap<[u8; 16], [u8; 32]>,
    items: Vec<Item>,
    heads: HashMap<ChannelId, Vec<u8>>,
    changed: bool,
    pruned_ms: u64,
}

fn allowed<const N: usize>(trust: &TrustStore<N>, peer: &PeerId) -> bool {
    trust
        .get(peer)
        .is_some_and(|e| e.level() == Level::Verified && e.caps().contains(Caps::MESSAGE))
}

/// A plain display name: no separator, no control character, no dot name.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|c| c.is_control() || c == '/' || c == '\\' || c == ':')
}

fn is_picture(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    [".jpg", ".jpeg", ".png", ".webp", ".gif"]
        .iter()
        .any(|ext| lower.ends_with(ext))
}

pub fn id_text(id: &FileId) -> String {
    hex(id)
}

pub fn parse_id(text: &str) -> Option<FileId> {
    if text.len() != 16 || !text.is_ascii() {
        return None;
    }
    let mut id = [0u8; 8];
    for (i, byte) in id.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(id)
}

fn hex(id: &FileId) -> String {
    id.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn encode_offer(id: &FileId, size: u32, hash: &[u8; 32], name: &str) -> Vec<u8> {
    let mut out = vec![VERSION, OFFER];
    out.extend_from_slice(id);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(hash);
    out.push(name.len() as u8);
    out.extend_from_slice(name.as_bytes());
    out
}

/// The octets an OFFER needs in all, once its head is there.
fn offer_len(head: &[u8]) -> Option<usize> {
    (head.len() >= OFFER_HEAD).then(|| {
        let tail = if head[1] == OFFER_ROOM { ROOM_TAIL } else { 0 };
        OFFER_HEAD + usize::from(head[OFFER_HEAD - 1]) + tail
    })
}

/// The proof that a sender holds the key of a room: the first 16 octets of HMAC-SHA-256 under
/// the key over the label, the room, the sender, the file id and the content hash.
pub fn room_proof(
    key: &[u8; 32],
    room: &[u8; 16],
    sender: &PeerId,
    id: &FileId,
    hash: &[u8; 32],
) -> [u8; 16] {
    crate::room::hmac(key, &[ROOM_FILE_LABEL, room, sender.as_bytes(), id, hash])
}

pub fn encode_room_offer(
    id: &FileId,
    size: u32,
    hash: &[u8; 32],
    name: &str,
    room: &[u8; 16],
    proof: &[u8; 16],
) -> Vec<u8> {
    let mut out = encode_offer(id, size, hash, name);
    out[1] = OFFER_ROOM;
    out.extend_from_slice(room);
    out.extend_from_slice(proof);
    out
}

/// An OFFER of kind 5: the offer fields, the room and the proof.
#[allow(clippy::type_complexity)]
pub fn decode_room_offer(
    bytes: &[u8],
) -> Option<((FileId, u32, [u8; 32], String), [u8; 16], [u8; 16])> {
    if offer_len(bytes)? != bytes.len() || bytes[0] != VERSION || bytes[1] != OFFER_ROOM {
        return None;
    }
    let split = bytes.len() - ROOM_TAIL;
    let mut plain = bytes[..split].to_vec();
    plain[1] = OFFER;
    let offer = decode_offer(&plain)?;
    Some((
        offer,
        bytes[split..split + 16].try_into().expect("16"),
        bytes[split + 16..].try_into().expect("16"),
    ))
}

pub fn decode_offer(bytes: &[u8]) -> Option<(FileId, u32, [u8; 32], String)> {
    if offer_len(bytes)? != bytes.len() || bytes[0] != VERSION || bytes[1] != OFFER {
        return None;
    }
    let name = std::str::from_utf8(&bytes[OFFER_HEAD..]).ok()?;
    valid_name(name).then(|| {
        (
            bytes[2..10].try_into().expect("eight octets"),
            u32::from_be_bytes(bytes[10..14].try_into().expect("four octets")),
            bytes[14..46].try_into().expect("32 octets"),
            name.to_owned(),
        )
    })
}

pub fn reply(kind: u8, id: &FileId, offset: u32) -> Vec<u8> {
    let mut out = vec![VERSION, kind];
    out.extend_from_slice(id);
    out.extend_from_slice(&offset.to_be_bytes());
    out
}

pub fn decode_reply(bytes: &[u8]) -> Option<(u8, FileId, u32)> {
    if bytes.len() != REPLY || bytes[0] != VERSION || !(ACCEPT..=DONE).contains(&bytes[1]) {
        return None;
    }
    Some((
        bytes[1],
        bytes[2..10].try_into().expect("eight octets"),
        u32::from_be_bytes(bytes[10..14].try_into().expect("four octets")),
    ))
}

/// The change time of a file in milliseconds, for entries saved before they carried a time.
fn modified_ms(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

fn hash_file(path: &Path) -> io::Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 8192];
    loop {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            return Ok(hasher.finalize().into());
        }
        hasher.update(&buffer[..n]);
    }
}

fn random_id() -> FileId {
    let mut id = [0u8; 8];
    let _ = getrandom::fill(&mut id);
    id
}

impl Files {
    /// Files are kept in `dir`, which is created if it is missing.
    pub fn new(dir: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            room_keys: HashMap::new(),
            items: Vec::new(),
            heads: HashMap::new(),
            changed: false,
            pruned_ms: 0,
        })
    }

    fn path(&self, id: &FileId) -> PathBuf {
        self.dir.join(hex(id))
    }

    fn part(&self, id: &FileId) -> PathBuf {
        self.dir.join(format!("{}.part", hex(id)))
    }

    fn stored(&self) -> u64 {
        self.items
            .iter()
            .filter(|i| !matches!(i.info.state, State::Refused | State::Failed))
            .filter(|i| {
                // A file sent to several members is one stored copy.
                !i.info.outgoing
                    || self
                        .items
                        .iter()
                        .find(|j| j.info.id == i.info.id)
                        .is_some_and(|j| std::ptr::eq(j, *i))
            })
            .map(|i| u64::from(i.info.size))
            .sum()
    }

    fn active(&self) -> usize {
        self.items
            .iter()
            .filter(|i| !i.info.state.finished())
            .count()
    }

    /// Hands over the keys of the rooms that are joined; offers with a proof for one of them are served.
    pub fn set_room_keys(&mut self, keys: HashMap<[u8; 16], [u8; 32]>) {
        self.room_keys = keys;
    }

    /// Transfers with one contact, outside rooms.
    pub fn list(&self, peer: &PeerId) -> Vec<Info> {
        self.items
            .iter()
            .filter(|i| i.info.peer == *peer && i.info.room.is_none())
            .map(|i| i.info.clone())
            .collect()
    }

    /// The contacts with an offer that waits for a decision (outside rooms), one entry per offer.
    pub fn offered_peers(&self) -> Vec<PeerId> {
        self.items
            .iter()
            .filter(|i| i.info.room.is_none() && !i.info.outgoing && i.info.state == State::Offered)
            .map(|i| i.info.peer)
            .collect()
    }

    /// The newest transfer of every contact, outside rooms, for the message list.
    pub fn newest_per_peer(&self) -> Vec<Info> {
        let mut newest: HashMap<PeerId, &Info> = HashMap::new();
        for item in self.items.iter().filter(|i| i.info.room.is_none()) {
            let slot = newest.entry(item.info.peer).or_insert(&item.info);
            if item.info.time_ms > slot.time_ms {
                *slot = &item.info;
            }
        }
        newest.into_values().cloned().collect()
    }

    /// Transfers of one room: received ones by author, and each sent file once, with the
    /// number of members it went to and the number that have it.
    pub fn list_room(&self, room: &[u8; 16]) -> Vec<Info> {
        let mut out: Vec<Info> = Vec::new();
        for item in self
            .items
            .iter()
            .filter(|i| i.info.room.as_ref() == Some(room))
        {
            let info = &item.info;
            if !info.outgoing {
                out.push(info.clone());
                continue;
            }
            match out.iter_mut().find(|o| o.outgoing && o.id == info.id) {
                Some(card) => {
                    card.recipients += 1;
                    card.delivered += u8::from(info.state == State::Done);
                    card.done = card.done.max(info.done);
                    if !info.state.finished() {
                        card.state = if info.state == State::Active || card.state == State::Active {
                            State::Active
                        } else {
                            State::Waiting
                        };
                    } else if card.state.finished() && info.state == State::Done {
                        card.state = State::Done;
                    }
                }
                None => {
                    let mut card = info.clone();
                    card.recipients = 1;
                    card.delivered = u8::from(info.state == State::Done);
                    out.push(card);
                }
            }
        }
        out
    }

    /// Forgets the transfers of a room that ended and deletes their files.
    pub fn clear_room(&mut self, room: &[u8; 16]) {
        let ids: Vec<FileId> = self
            .items
            .iter()
            .filter(|i| i.info.room.as_ref() == Some(room))
            .map(|i| i.info.id)
            .collect();
        for id in ids {
            self.remove(&id);
        }
    }

    pub fn info(&self, id: &FileId) -> Option<Info> {
        self.items
            .iter()
            .find(|i| i.info.id == *id)
            .map(|i| i.info.clone())
    }

    /// Where a finished file is kept; show it with the system viewer.
    pub fn stored_path(&self, id: &FileId) -> Option<PathBuf> {
        self.info(id)
            .filter(|i| i.state == State::Done)
            .map(|_| self.path(id))
    }

    /// The list of transfers, to keep with the other state. The files stay in the directory.
    pub fn save(&self) -> Vec<u8> {
        let mut out = vec![LIST_VERSION];
        let kept: Vec<&Item> = self
            .items
            .iter()
            .filter(|i| !matches!(i.info.state, State::Refused | State::Failed))
            .collect();
        out.extend_from_slice(&(kept.len() as u16).to_be_bytes());
        for item in kept {
            out.extend_from_slice(item.info.peer.as_bytes());
            out.extend_from_slice(&item.info.id);
            out.push(
                u8::from(item.info.outgoing)
                    | (u8::from(item.accepted) << 1)
                    | (u8::from(item.info.room.is_some()) << 2),
            );
            if let Some(room) = &item.info.room {
                out.extend_from_slice(room);
            }
            out.push(u8::from(item.info.state == State::Done));
            out.extend_from_slice(&item.info.time_ms.to_be_bytes());
            out.extend_from_slice(&item.info.size.to_be_bytes());
            out.extend_from_slice(&item.hash);
            out.push(item.info.name.len() as u8);
            out.extend_from_slice(item.info.name.as_bytes());
        }
        out
    }

    /// Takes a saved list back. Entries whose file is gone are dropped; a
    /// strict reader: damaged bytes leave the list empty and return an error.
    pub fn restore(&mut self, bytes: &[u8]) -> Result<(), FileError> {
        let mut r = bytes;
        let mut take = |n: usize| -> Result<&[u8], FileError> {
            if r.len() < n {
                return Err(FileError::Io);
            }
            let (head, rest) = r.split_at(n);
            r = rest;
            Ok(head)
        };
        let version = take(1)?[0];
        if version != 1 && version != LIST_VERSION {
            return Err(FileError::Io);
        }
        let count = usize::from(u16::from_be_bytes(take(2)?.try_into().expect("two")));
        let mut items = Vec::new();
        for _ in 0..count {
            let peer =
                PeerId::decode(take(im_core::identity::PEER_ID_LEN)?).map_err(|_| FileError::Io)?;
            let id: FileId = take(8)?.try_into().expect("eight");
            let flags = take(1)?[0];
            let room: Option<[u8; 16]> = if version >= 3 && flags & 4 != 0 {
                Some(take(16)?.try_into().expect("16"))
            } else {
                None
            };
            let done = take(1)?[0] == 1;
            let saved_ms = if version >= 2 {
                u64::from_be_bytes(take(8)?.try_into().expect("eight"))
            } else {
                0
            };
            let size = u32::from_be_bytes(take(4)?.try_into().expect("four"));
            let hash: [u8; 32] = take(32)?.try_into().expect("32");
            let length = usize::from(take(1)?[0]);
            let name = std::str::from_utf8(take(length)?).map_err(|_| FileError::Io)?;
            if !valid_name(name)
                || size == 0
                || size > MAX_FILE
                || flags > if version >= 3 { 7 } else { 3 }
                || items.len() >= MAX_ITEMS
            {
                return Err(FileError::Io);
            }
            let outgoing = flags & 1 != 0;
            let have = fs::metadata(self.path(&id)).is_ok();
            if (done || outgoing) && !have {
                continue;
            }
            let partial = fs::metadata(self.part(&id))
                .map_or(0, |m| m.len())
                .min(u64::from(size)) as u32;
            let (state, moved) = match (done, outgoing) {
                (true, _) => (State::Done, size),
                (false, true) => (State::Waiting, 0),
                (false, false) if flags & 2 != 0 => (State::Active, partial),
                (false, false) => (State::Offered, 0),
            };
            items.push(Item {
                info: Info {
                    id,
                    peer,
                    outgoing,
                    name: name.to_owned(),
                    size,
                    state,
                    done: moved,
                    time_ms: if saved_ms > 0 {
                        saved_ms
                    } else {
                        modified_ms(&self.path(&id))
                    },
                    room,
                    recipients: 0,
                    delivered: 0,
                },
                hash,
                channel: None,
                stage: Stage::Idle,
                tx: Vec::new(),
                rx: Vec::new(),
                accepted: flags & 2 != 0,
                file: None,
                read: 0,
                retry_at: 0,
                tries: 0,
                closing: false,
            });
        }
        if !r.is_empty() {
            return Err(FileError::Io);
        }
        self.items = items;
        Ok(())
    }

    /// Forgets every transfer with `peer` and deletes the files.
    pub fn clear(&mut self, peer: &PeerId) {
        let ids: Vec<FileId> = self
            .items
            .iter()
            .filter(|i| i.info.peer == *peer && i.info.room.is_none())
            .map(|i| i.info.id)
            .collect();
        for id in ids {
            self.remove(&id);
        }
    }

    /// True once after something changed, so that clients look again.
    pub fn take_changed(&mut self) -> bool {
        std::mem::take(&mut self.changed)
    }

    /// Queues the file at `source` for `peer` under the display name `name`.
    pub fn send(
        &mut self,
        peer: PeerId,
        name: &str,
        source: &Path,
        now_ms: u64,
    ) -> Result<FileId, FileError> {
        self.queue(&[peer], None, name, source, now_ms)
    }

    /// Queues one file for several members of a room: one stored copy, one transfer each.
    pub fn send_room(
        &mut self,
        peers: &[PeerId],
        room: [u8; 16],
        name: &str,
        source: &Path,
        now_ms: u64,
    ) -> Result<FileId, FileError> {
        let peers = &peers[..peers.len().min(ROOM_RECIPIENTS)];
        if peers.is_empty() || !self.room_keys.contains_key(&room) {
            return Err(FileError::NoFile);
        }
        self.queue(peers, Some(room), name, source, now_ms)
    }

    fn queue(
        &mut self,
        peers: &[PeerId],
        room: Option<[u8; 16]>,
        name: &str,
        source: &Path,
        now_ms: u64,
    ) -> Result<FileId, FileError> {
        if !valid_name(name) {
            return Err(FileError::InvalidName);
        }
        let size = fs::metadata(source)?.len();
        let limit = if room.is_some() {
            MAX_ROOM_FILE
        } else {
            MAX_FILE
        };
        if size == 0 || size > u64::from(limit) {
            return Err(FileError::InvalidSize);
        }
        let room_limit = if room.is_some() {
            MAX_ACTIVE_ROOM
        } else {
            MAX_ACTIVE
        };
        if self.active() + peers.len() > room_limit {
            return Err(FileError::TooMany);
        }
        if self.stored() + size > MAX_STORE {
            return Err(FileError::StoreFull);
        }
        let id = random_id();
        let target = self.path(&id);
        let copied = fs::copy(source, &target)?;
        let hash = match hash_file(&target) {
            Ok(hash) if copied == size => hash,
            _ => {
                let _ = fs::remove_file(&target);
                return Err(FileError::Io);
            }
        };
        for peer in peers {
            self.items.push(Item {
                info: Info {
                    id,
                    peer: *peer,
                    outgoing: true,
                    name: name.to_owned(),
                    size: size as u32,
                    state: State::Waiting,
                    done: 0,
                    time_ms: now_ms,
                    room,
                    recipients: 0,
                    delivered: 0,
                },
                hash,
                channel: None,
                stage: Stage::Idle,
                tx: Vec::new(),
                rx: Vec::new(),
                accepted: false,
                file: None,
                read: 0,
                retry_at: 0,
                tries: 0,
                closing: false,
            });
        }
        self.changed = true;
        Ok(id)
    }

    /// Takes an offered file; the sender continues where the last try ended.
    pub fn accept(&mut self, id: &FileId) -> Result<(), FileError> {
        let part = self.part(id);
        let item = self
            .items
            .iter_mut()
            .find(|i| i.info.id == *id && !i.info.outgoing && i.info.state == State::Offered)
            .ok_or(FileError::NoFile)?;
        item.accepted = true;
        Self::answer_accept(item, &part)?;
        self.changed = true;
        Ok(())
    }

    fn answer_accept(item: &mut Item, part: &Path) -> Result<(), FileError> {
        if item.channel.is_none() {
            return Ok(());
        }
        let have = fs::metadata(part)
            .map_or(0, |m| m.len())
            .min(u64::from(item.info.size)) as u32;
        // Not append mode: Windows refuses to resize a file that was opened for appending only.
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(part)?;
        file.set_len(u64::from(have))?;
        file.seek(SeekFrom::End(0))?;
        item.file = Some(file);
        item.info.done = have;
        item.info.state = State::Active;
        item.stage = Stage::Receiving;
        item.tx.extend(reply(ACCEPT, &item.info.id, have));
        Ok(())
    }

    /// Declines an offered file.
    pub fn refuse(&mut self, id: &FileId) -> Result<(), FileError> {
        let part = self.part(id);
        let item = self
            .items
            .iter_mut()
            .find(|i| i.info.id == *id && !i.info.outgoing && !i.info.state.finished())
            .ok_or(FileError::NoFile)?;
        item.info.state = State::Refused;
        item.tx.extend(reply(REFUSE, id, 0));
        item.file = None;
        let _ = fs::remove_file(part);
        self.changed = true;
        Ok(())
    }

    /// Forgets a transfer and deletes its file.
    pub fn remove(&mut self, id: &FileId) {
        // Windows cannot delete a file that is still open.
        self.items.retain(|i| i.info.id != *id);
        let _ = fs::remove_file(self.path(id));
        let _ = fs::remove_file(self.part(id));
        self.changed = true;
    }

    pub fn poll<const N: usize>(
        &mut self,
        node: &mut Node,
        trust: &TrustStore<N>,
        events: &[Event],
        now_ms: u64,
    ) {
        let _ = node.listen(service());
        let me = node.peer_id();
        for event in events {
            match event {
                Event::Incoming {
                    channel,
                    service: id,
                    ..
                } if *id == service() => {
                    // A stranger may be a member of a room; the offer decides.
                    let open = allowed(trust, &channel.peer()) || !self.room_keys.is_empty();
                    if open && self.heads.len() < 32 && node.accept(*channel).is_ok() {
                        self.heads.insert(*channel, Vec::new());
                    } else {
                        let _ = node.reject(*channel, Reason::Refused);
                    }
                }
                Event::Accepted(channel) => {
                    for item in &mut self.items {
                        if item.channel == Some(*channel) && matches!(item.stage, Stage::Opening) {
                            item.stage = Stage::AwaitAnswer;
                            let key = item
                                .info
                                .room
                                .and_then(|r| self.room_keys.get(&r).map(|k| (r, k)));
                            item.tx.extend(match key {
                                Some((room, key)) => encode_room_offer(
                                    &item.info.id,
                                    item.info.size,
                                    &item.hash,
                                    &item.info.name,
                                    &room,
                                    &room_proof(key, &room, &me, &item.info.id, &item.hash),
                                ),
                                None => encode_offer(
                                    &item.info.id,
                                    item.info.size,
                                    &item.hash,
                                    &item.info.name,
                                ),
                            });
                        }
                    }
                }
                Event::Rejected(channel, _) | Event::Reset(channel) => self.lost(channel, now_ms),
                Event::PeerClosed(peer) => {
                    let channels: Vec<ChannelId> = self
                        .items
                        .iter()
                        .filter(|i| i.info.peer == *peer)
                        .filter_map(|i| i.channel)
                        .chain(self.heads.keys().copied().filter(|c| c.peer() == *peer))
                        .collect();
                    for channel in channels {
                        self.lost(&channel, now_ms);
                    }
                }
                _ => {}
            }
        }
        self.read_heads(node, trust, now_ms);
        self.prune(now_ms);
        let connected: Vec<PeerId> = node.peers().collect();
        for index in 0..self.items.len() {
            self.drive(node, index, &connected, now_ms);
        }
    }

    /// Forgets incoming entries that nothing will use: refused and failed ones, and offers that
    /// were never answered, with their partial files.
    fn prune(&mut self, now_ms: u64) {
        if now_ms.saturating_sub(self.pruned_ms) < PRUNE_EVERY_MS {
            return;
        }
        self.pruned_ms = now_ms;
        let dir = self.dir.clone();
        let stale = |i: &Item| {
            let age = now_ms.saturating_sub(i.info.time_ms);
            !i.info.outgoing
                && i.channel.is_none()
                && match i.info.state {
                    State::Refused | State::Failed => age > REFUSED_KEEP_MS,
                    State::Offered => age > OFFERED_KEEP_MS,
                    _ => false,
                }
        };
        let before = self.items.len();
        for item in self.items.iter().filter(|i| stale(i)) {
            let _ = fs::remove_file(dir.join(format!("{}.part", hex(&item.info.id))));
            let _ = fs::remove_file(dir.join(hex(&item.info.id)));
        }
        self.items.retain(|i| !stale(i));
        self.changed |= self.items.len() != before;
    }

    /// Room for one more entry: the oldest refused or failed incoming one makes way.
    fn make_room(&mut self) -> bool {
        if self.items.len() < MAX_ITEMS {
            return true;
        }
        let oldest = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, i)| {
                !i.info.outgoing
                    && i.channel.is_none()
                    && matches!(i.info.state, State::Refused | State::Failed)
            })
            .min_by_key(|(_, i)| i.info.time_ms)
            .map(|(index, _)| index);
        match oldest {
            Some(index) => {
                let id = self.items.remove(index).info.id;
                let _ = fs::remove_file(self.part(&id));
                let _ = fs::remove_file(self.path(&id));
                true
            }
            None => false,
        }
    }

    fn lost(&mut self, channel: &ChannelId, now_ms: u64) {
        self.heads.remove(channel);
        for item in &mut self.items {
            if item.channel != Some(*channel) {
                continue;
            }
            item.channel = None;
            item.tx.clear();
            item.rx.clear();
            item.closing = false;
            if item.info.state.finished() {
                continue;
            }
            self.changed = true;
            if item.info.outgoing {
                item.file = None;
                item.stage = Stage::Idle;
                item.info.state = State::Waiting;
                item.tries += 1;
                item.retry_at = now_ms + RETRY_MS;
                if item.tries > MAX_TRIES {
                    item.info.state = State::Failed;
                }
            } else {
                item.file = None;
                item.stage = Stage::Idle;
                item.info.state = if item.info.done > 0 || item.accepted {
                    State::Active
                } else {
                    State::Offered
                };
            }
        }
    }

    /// Reads the first octets of channels that opened and decides on their OFFER.
    fn read_heads<const N: usize>(&mut self, node: &mut Node, trust: &TrustStore<N>, now_ms: u64) {
        let channels: Vec<ChannelId> = self.heads.keys().copied().collect();
        let mut buffer = [0u8; 256];
        for channel in channels {
            let peer = channel.peer();
            let mut head = self.heads.remove(&channel).unwrap_or_default();
            let mut keep = true;
            loop {
                match node.receive(channel, &mut buffer) {
                    Ok(0) | Err(Error::NoChannel) => {
                        keep = false;
                        break;
                    }
                    Ok(n) => head.extend_from_slice(&buffer[..n]),
                    Err(Error::WouldBlock) => break,
                    Err(_) => {
                        keep = false;
                        break;
                    }
                }
                if offer_len(&head).is_some_and(|len| head.len() >= len) {
                    break;
                }
            }
            if let Some(len) = offer_len(&head).filter(|len| head.len() >= *len) {
                let rest = head.split_off(len);
                let plain = decode_offer(&head).filter(|_| allowed(trust, &peer));
                let room = decode_room_offer(&head).filter(|(offer, room, proof)| {
                    self.room_keys.get(room).is_some_and(|key| {
                        *proof == room_proof(key, room, &peer, &offer.0, &offer.2)
                    })
                });
                match (plain, room) {
                    (Some(offer), _) => self.offered(node, channel, offer, None, rest, now_ms),
                    (None, Some((offer, room, _))) => {
                        self.offered(node, channel, offer, Some(room), rest, now_ms);
                    }
                    _ => {
                        let _ = node.reset(channel);
                    }
                }
            } else if keep && head.len() <= OFFER_HEAD + MAX_NAME + ROOM_TAIL {
                self.heads.insert(channel, head);
            } else {
                let _ = node.reset(channel);
            }
        }
    }

    fn offered(
        &mut self,
        node: &mut Node,
        channel: ChannelId,
        offer: (FileId, u32, [u8; 32], String),
        room: Option<[u8; 16]>,
        rest: Vec<u8>,
        now_ms: u64,
    ) {
        let peer = channel.peer();
        let (id, size, hash, name) = offer;
        let known = self
            .items
            .iter()
            .position(|i| i.info.id == id && i.info.peer == peer && !i.info.outgoing);
        if let Some(index) = known {
            let part = self.part(&id);
            let item = &mut self.items[index];
            // The same transfer keeps its size, hash, name and room: a repeat that changes the
            // context (a file moved into another room or renamed) is not the same offer.
            if item.info.size != size
                || item.hash != hash
                || item.info.name != name
                || item.info.room != room
            {
                let _ = node.reset(channel);
                return;
            }
            item.channel = Some(channel);
            item.rx = rest;
            match item.info.state {
                State::Done => item.tx.extend(reply(DONE, &id, 0)),
                State::Refused | State::Failed => item.tx.extend(reply(REFUSE, &id, 0)),
                _ if item.accepted => {
                    let _ = Self::answer_accept(item, &part);
                }
                _ => item.stage = Stage::Idle,
            }
            self.changed = true;
            return;
        }
        // The id names the local file, so it is the sender's alone: an id that another sender or
        // one of our own transfers already uses is not served, and a full list takes no more.
        let clash = self
            .items
            .iter()
            .any(|i| i.info.id == id && (i.info.outgoing || i.info.peer != peer));
        if clash || !self.make_room() {
            let _ = node.reset(channel);
            return;
        }
        let (largest, limit) = if room.is_some() {
            (MAX_ROOM_FILE, MAX_ACTIVE_ROOM)
        } else {
            (MAX_FILE, MAX_ACTIVE)
        };
        let refuse = size == 0
            || size > largest
            || self.active() >= limit
            || self.stored() + u64::from(size) > MAX_STORE;
        let mut item = Item {
            info: Info {
                id,
                peer,
                outgoing: false,
                name: name.clone(),
                size,
                state: State::Offered,
                done: 0,
                time_ms: now_ms,
                room,
                recipients: 0,
                delivered: 0,
            },
            hash,
            channel: Some(channel),
            stage: Stage::Idle,
            tx: Vec::new(),
            rx: rest,
            accepted: false,
            file: None,
            read: 0,
            retry_at: 0,
            tries: 0,
            closing: false,
        };
        if refuse {
            item.info.state = State::Refused;
            item.tx.extend(reply(REFUSE, &id, 0));
        } else if is_picture(&name) && size <= AUTO_PICTURE {
            item.accepted = true;
            let part = self.part(&id);
            if Self::answer_accept(&mut item, &part).is_err() {
                item.info.state = State::Failed;
                item.tx.extend(reply(REFUSE, &id, 0));
            }
        }
        self.items.push(item);
        self.changed = true;
    }

    fn drive(&mut self, node: &mut Node, index: usize, connected: &[PeerId], now_ms: u64) {
        let (path, part) = {
            let id = self.items[index].info.id;
            (self.path(&id), self.part(&id))
        };
        let before = {
            let i = &self.items[index].info;
            (i.state, i.done)
        };
        let item = &mut self.items[index];
        if item.info.outgoing
            && item.info.state == State::Waiting
            && item.channel.is_none()
            && now_ms >= item.retry_at
            && connected.contains(&item.info.peer)
        {
            match node.open(item.info.peer, service(), Mode::Stream) {
                Ok(channel) => {
                    item.channel = Some(channel);
                    item.stage = Stage::Opening;
                    item.info.state = State::Active;
                }
                Err(_) => item.retry_at = now_ms + RETRY_MS,
            }
        }
        if let Some(channel) = item.channel {
            if Self::step(node, item, channel, &path, &part) {
                self.lost(&channel, now_ms);
            }
        }
        let i = &self.items[index].info;
        if (i.state, i.done) != before {
            self.changed = true;
        }
    }

    /// One round on the channel of `item`; true when the channel is lost.
    fn step(
        node: &mut Node,
        item: &mut Item,
        channel: ChannelId,
        path: &Path,
        part: &Path,
    ) -> bool {
        if flush(node, channel, &mut item.tx).is_err() {
            return true;
        }
        let mut remote_fin = false;
        if !matches!(item.stage, Stage::Idle | Stage::Opening) {
            let mut buffer = [0u8; CHUNK];
            loop {
                match node.receive(channel, &mut buffer) {
                    Ok(0) => {
                        remote_fin = true;
                        break;
                    }
                    Ok(n) => item.rx.extend_from_slice(&buffer[..n]),
                    Err(Error::WouldBlock) => break,
                    Err(_) => return true,
                }
                if item.rx.len() > 4 * CHUNK {
                    break;
                }
            }
        }
        let outcome = if item.info.outgoing {
            Self::outgoing(item, node, channel, path)
        } else {
            Self::incoming(item, path, part)
        };
        if outcome.is_err() {
            item.info.state = State::Failed;
            item.tx.clear();
            let _ = node.reset(channel);
            item.channel = None;
            return false;
        }
        if flush(node, channel, &mut item.tx).is_err() {
            return true;
        }
        if item.info.state.finished() {
            if item.tx.is_empty() && !item.closing {
                item.closing = true;
                let _ = node.finish(channel);
            }
            false
        } else {
            remote_fin
        }
    }

    fn outgoing(
        item: &mut Item,
        node: &mut Node,
        channel: ChannelId,
        path: &Path,
    ) -> Result<(), FileError> {
        while item.rx.len() >= REPLY {
            let record: Vec<u8> = item.rx.drain(..REPLY).collect();
            let Some((kind, id, offset)) = decode_reply(&record) else {
                return Err(FileError::Io);
            };
            if id != item.info.id {
                return Err(FileError::Io);
            }
            match kind {
                ACCEPT if matches!(item.stage, Stage::AwaitAnswer) && offset <= item.info.size => {
                    let mut file = File::open(path)?;
                    file.seek(SeekFrom::Start(u64::from(offset)))?;
                    item.file = Some(file);
                    item.info.done = offset;
                    item.read = offset;
                    item.stage = Stage::Streaming;
                }
                REFUSE => item.info.state = State::Refused,
                DONE if matches!(item.stage, Stage::AwaitDone | Stage::Streaming)
                    && item.read == item.info.size =>
                {
                    item.info.done = item.info.size;
                    item.info.state = State::Done;
                }
                _ => return Err(FileError::Io),
            }
        }
        if matches!(item.stage, Stage::Streaming) {
            while item.tx.len() < 4 * CHUNK && item.read < item.info.size {
                let mut chunk = vec![0u8; ((item.info.size - item.read) as usize).min(CHUNK)];
                let n = item.file.as_mut().ok_or(FileError::Io)?.read(&mut chunk)?;
                if n == 0 {
                    return Err(FileError::Io);
                }
                item.tx.extend_from_slice(&chunk[..n]);
                item.read += n as u32;
            }
            item.info.done = item.read.saturating_sub(item.tx.len() as u32);
            if item.read == item.info.size && item.tx.is_empty() {
                item.stage = Stage::AwaitDone;
                item.closing = true;
                let _ = node.finish(channel);
            }
        }
        Ok(())
    }

    fn incoming(item: &mut Item, path: &Path, part: &Path) -> Result<(), FileError> {
        if !matches!(item.stage, Stage::Receiving) || item.info.state != State::Active {
            return Ok(());
        }
        let left = (item.info.size - item.info.done) as usize;
        if item.rx.len() > left {
            return Err(FileError::Io);
        }
        if !item.rx.is_empty() {
            let file = item.file.as_mut().ok_or(FileError::Io)?;
            file.write_all(&item.rx)?;
            item.info.done += item.rx.len() as u32;
            item.rx.clear();
        }
        if item.info.done == item.info.size {
            item.file = None;
            if hash_file(part)? == item.hash {
                fs::rename(part, path)?;
                item.info.state = State::Done;
                item.tx.extend(reply(DONE, &item.info.id, 0));
            } else {
                let _ = fs::remove_file(part);
                item.info.state = State::Failed;
                item.tx.extend(reply(REFUSE, &item.info.id, 0));
            }
        }
        Ok(())
    }
}

/// Writes as much of `tx` as the channel takes.
fn flush(node: &mut Node, channel: ChannelId, tx: &mut Vec<u8>) -> Result<(), Error> {
    while !tx.is_empty() {
        match node.send(channel, tx) {
            Ok(0) | Err(Error::WouldBlock) => break,
            Ok(n) => {
                tx.drain(..n);
            }
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
