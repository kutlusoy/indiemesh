//! The saved state of the simple mode: settings, limits, contacts with
//! labels, blocks and the backup reminder. One small file the platform keeps
//! next to the identity (IM-Clients: simple mode). The identity itself is not in it.

use super::{BackupReminder, Easy, EasyError, Limits, Settings, MAX_CONTACTS, MAX_LABEL};
use im_core::{
    identity::{IdentityKey, PeerId, PEER_ID_LEN, PUBLIC_KEY_LEN},
    trust::{Caps, Level},
};

const MAGIC: [u8; 4] = *b"IMST";
const FORMAT: u8 = 1;
const RELAYING: u8 = 1;
const BRIDGE: u8 = 2;
const EXPERT: u8 = 4;
const BACKUP_MADE: u8 = 8;
const REMINDER_SHOWN: u8 = 16;
const NICK: u8 = 32;
const CHAT: u8 = 64;
const ROOMS: u8 = 128;
/// Marks the optional last section: shared secrets of paired contacts. `P` (one previous secret
/// each) and `Q` (up to three) are only read, from builds that renewed the secrets.
const PSKS: u8 = b'P';
const PSKS_OLDER: u8 = b'Q';
/// The shared secrets, one per contact, followed by the version octet of `secrets`.
const PSKS_SINGLE: u8 = b'R';
const SECRETS_VERSION: u8 = 2;
/// Marks the optional section after it: the list of file transfers.
const FILES: u8 = b'F';
/// Marks the optional section after it: contact requests.
const REQUESTS: u8 = b'I';
/// Marks the optional section after it: muted contacts.
const MUTED: u8 = b'M';
/// Marks the optional section after it: what a contact may do beyond messages (relay, gateway).
const CAPS: u8 = b'C';
/// Marks the optional last section: when each contact was last connected.
const SEEN: u8 = b'S';
/// Marks the optional section after the rooms: the announcement number a restart must exceed.
const SEQUENCE: u8 = b'N';

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateError {
    Truncated,
    Magic,
    Format,
    Flags,
    Limits,
    Contact,
    Trailing,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], StateError> {
        if self.0.len() < n {
            return Err(StateError::Truncated);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, StateError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, StateError> {
        let b = self.take(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }

    fn u32(&mut self) -> Result<u32, StateError> {
        let b = self.take(4)?;
        Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn u64(&mut self) -> Result<u64, StateError> {
        let b = self.take(8)?;
        let mut a = [0; 8];
        a.copy_from_slice(b);
        Ok(u64::from_be_bytes(a))
    }
}

impl Easy {
    /// The state to keep. It contains labels and addresses of contacts, so
    /// the platform stores it like other private application data.
    pub fn save(&self) -> Vec<u8> {
        self.save_with(true)
    }

    /// The same without the shared secrets of paired contacts, which a host keeps apart in its
    /// secret store (`secrets`, `load_secrets`).
    pub fn save_without_secrets(&self) -> Vec<u8> {
        self.save_with(false)
    }

    /// The shared secrets of paired contacts as one record: the version octet 2, the count, then
    /// per contact the id and the secret. Empty when there is none.
    pub fn secrets(&self) -> Vec<u8> {
        let psks = self.node.psk_state();
        let mut out = Vec::new();
        if psks.is_empty() {
            return out;
        }
        out.push(SECRETS_VERSION);
        out.extend_from_slice(&(psks.len() as u16).to_be_bytes());
        for (peer, secret) in psks {
            out.extend_from_slice(peer.as_bytes());
            out.extend_from_slice(&secret);
        }
        out
    }

    /// Takes the record that `secrets` made (an empty one is nothing). A record of the builds with
    /// older secrets (no version octet, three slots) gives its current secrets.
    pub fn load_secrets(&mut self, bytes: &[u8]) -> Result<(), EasyError> {
        let mut r = Reader(bytes);
        let read = match bytes.first() {
            None => return Ok(()),
            Some(&SECRETS_VERSION) => {
                r.take(1).map_err(EasyError::State)?;
                self.read_secrets(&mut r, 0)
            }
            Some(_) => self.read_secrets(&mut r, 3),
        };
        read.map_err(EasyError::State)
    }

    /// Reads the contacts of a record. `slots` is 0 for the current layout (id, secret); for the
    /// layouts with older secrets it is their room: id, secret, a count octet, that many slots
    /// (only the current secret is kept).
    fn read_secrets(&mut self, r: &mut Reader, slots: usize) -> Result<(), StateError> {
        let count = usize::from(r.u16()?);
        if count > MAX_CONTACTS {
            return Err(StateError::Contact);
        }
        for _ in 0..count {
            let id = r.take(PEER_ID_LEN)?;
            let peer = PeerId::decode(id).map_err(|_| StateError::Contact)?;
            let secret: [u8; 32] = r.take(32)?.try_into().expect("32");
            if slots > 0 {
                r.take(1)?;
                r.take(32 * slots)?;
            }
            self.node.restore_psk(peer, secret);
        }
        Ok(())
    }

    fn save_with(&self, with_secrets: bool) -> Vec<u8> {
        let mut flags = 0;
        let chat = self.chat.save();
        let chat = if self.chat.chats().is_empty() && self.chat.waiting_total() == 0 {
            Vec::new()
        } else {
            chat
        };
        let rooms = if self.rooms.list(0).is_empty() {
            Vec::new()
        } else {
            self.rooms.save()
        };
        let settings = self.settings;
        for (on, bit) in [
            (settings.relaying, RELAYING),
            (settings.internet_bridge, BRIDGE),
            (settings.expert, EXPERT),
            (self.backup.made, BACKUP_MADE),
            (self.backup.last_shown_ms.is_some(), REMINDER_SHOWN),
            (self.nick.is_some(), NICK),
            (!chat.is_empty(), CHAT),
            (!rooms.is_empty(), ROOMS),
        ] {
            if on {
                flags |= bit;
            }
        }
        let mut out = Vec::new();
        out.extend_from_slice(&MAGIC);
        out.push(FORMAT);
        out.push(flags);
        out.extend_from_slice(&self.backup.last_shown_ms.unwrap_or(0).to_be_bytes());
        out.extend_from_slice(&self.limits.max_peers.to_be_bytes());
        out.extend_from_slice(&self.limits.max_channels_per_peer.to_be_bytes());
        out.extend_from_slice(&self.limits.window.to_be_bytes());
        out.push(self.limits.work_bits);
        let contacts = self.contacts();
        out.extend_from_slice(&(contacts.len() as u16).to_be_bytes());
        for contact in contacts {
            let peer = contact.address.to_peer_id().expect("contacts are valid");
            out.extend_from_slice(peer.as_bytes());
            out.push(u8::from(contact.blocked));
            let label = contact.label.as_bytes();
            out.push(label.len() as u8);
            out.extend_from_slice(label);
        }
        if let Some(nick) = &self.nick {
            out.push(nick.len() as u8);
            out.extend_from_slice(nick.as_bytes());
        }
        if !chat.is_empty() {
            out.extend_from_slice(&(chat.len() as u32).to_be_bytes());
            out.extend_from_slice(&chat);
        }
        if !rooms.is_empty() {
            out.extend_from_slice(&(rooms.len() as u32).to_be_bytes());
            out.extend_from_slice(&rooms);
        }
        if let Some(mark) = self.node.sequence_mark() {
            out.push(SEQUENCE);
            out.extend_from_slice(&mark.to_be_bytes());
        }
        // Shared secrets of paired contacts (post-quantum draft), as `secrets` writes them.
        let record = if with_secrets {
            self.secrets()
        } else {
            Vec::new()
        };
        if !record.is_empty() {
            out.push(PSKS_SINGLE);
            out.extend_from_slice(&record);
        }
        let list = match &self.files {
            Some(files) => files.save(),
            None => self.saved_files.clone(),
        };
        if list.len() > 3 {
            out.push(FILES);
            out.extend_from_slice(&(list.len() as u32).to_be_bytes());
            out.extend_from_slice(&list);
        }
        if self.requests.worth_saving() {
            let requests = self.requests.save();
            out.push(REQUESTS);
            out.extend_from_slice(&(requests.len() as u32).to_be_bytes());
            out.extend_from_slice(&requests);
        }
        if !self.muted.is_empty() {
            out.push(MUTED);
            out.extend_from_slice(&(self.muted.len() as u16).to_be_bytes());
            let mut list: Vec<&PeerId> = self.muted.iter().collect();
            list.sort_by_key(|p| *p.as_bytes());
            for peer in list {
                out.extend_from_slice(peer.as_bytes());
            }
        }
        let granted: Vec<(PeerId, u8)> = self
            .trust
            .entries()
            .filter(|e| e.level() == Level::Verified && e.caps() != Caps::MESSAGE)
            .map(|e| (e.peer(), e.caps().bits()))
            .collect();
        if !granted.is_empty() {
            out.push(CAPS);
            out.extend_from_slice(&(granted.len() as u16).to_be_bytes());
            for (peer, bits) in granted {
                out.extend_from_slice(peer.as_bytes());
                out.push(bits);
            }
        }
        // Contacts connected now were last seen now; the others keep what was noted at the close.
        let now = super::seconds();
        let online: Vec<PeerId> = self.node.peers().collect();
        let mut seen: Vec<(PeerId, u64)> = self
            .trust
            .entries()
            .filter(|e| e.level() == Level::Verified)
            .filter_map(|e| {
                let peer = e.peer();
                if online.contains(&peer) {
                    Some((peer, now))
                } else {
                    self.last_online.get(&peer).map(|t| (peer, *t))
                }
            })
            .collect();
        if !seen.is_empty() {
            seen.sort_by_key(|(p, _)| *p.as_bytes());
            out.push(SEEN);
            out.extend_from_slice(&(seen.len() as u16).to_be_bytes());
            for (peer, time) in seen {
                out.extend_from_slice(peer.as_bytes());
                out.extend_from_slice(&time.to_be_bytes());
            }
        }
        out
    }

    /// Starts with the saved state. A damaged file is refused as a whole;
    /// the caller then starts fresh with `start`.
    pub fn restore(identity: IdentityKey, bytes: &[u8]) -> Result<Self, EasyError> {
        let mut r = Reader(bytes);
        if r.take(4).map_err(EasyError::State)? != MAGIC {
            return Err(EasyError::State(StateError::Magic));
        }
        if r.u8().map_err(EasyError::State)? != FORMAT {
            return Err(EasyError::State(StateError::Format));
        }
        let s = |e| EasyError::State(e);
        let flags = r.u8().map_err(s)?;
        let shown = r.u64().map_err(s)?;
        if flags & REMINDER_SHOWN == 0 && shown != 0 {
            return Err(s(StateError::Flags));
        }
        let limits = Limits {
            max_peers: r.u16().map_err(s)?,
            max_channels_per_peer: r.u16().map_err(s)?,
            window: r.u32().map_err(s)?,
            work_bits: r.u8().map_err(s)?,
        };
        limits.validate().map_err(|_| s(StateError::Limits))?;
        let settings = Settings {
            relaying: flags & RELAYING != 0,
            internet_bridge: flags & BRIDGE != 0,
            expert: flags & EXPERT != 0,
        };
        let count = usize::from(r.u16().map_err(s)?);
        if count > MAX_CONTACTS {
            return Err(s(StateError::Contact));
        }
        let mut easy = Self::start_with(identity, settings, limits).map_err(EasyError::Node)?;
        easy.backup = BackupReminder {
            made: flags & BACKUP_MADE != 0,
            last_shown_ms: (flags & REMINDER_SHOWN != 0).then_some(shown),
        };
        for _ in 0..count {
            let id = r.take(PEER_ID_LEN).map_err(s)?;
            let key: [u8; PUBLIC_KEY_LEN] = id[PEER_ID_LEN - PUBLIC_KEY_LEN..]
                .try_into()
                .map_err(|_| s(StateError::Contact))?;
            let peer = PeerId::from_public_key(&key).map_err(|_| s(StateError::Contact))?;
            if peer.as_bytes()[..] != *id {
                return Err(s(StateError::Contact));
            }
            let blocked = match r.u8().map_err(s)? {
                0 => false,
                1 => true,
                _ => return Err(s(StateError::Contact)),
            };
            let length = usize::from(r.u8().map_err(s)?);
            let label = std::str::from_utf8(r.take(length).map_err(s)?)
                .map_err(|_| s(StateError::Contact))?;
            if label.chars().count() > MAX_LABEL {
                return Err(s(StateError::Contact));
            }
            if blocked {
                easy.trust.block(peer).map_err(|_| s(StateError::Contact))?;
            } else {
                easy.trust
                    .trust_verified(peer, Caps::MESSAGE)
                    .map_err(|_| s(StateError::Contact))?;
            }
            easy.labels.insert(peer, label.to_owned());
        }
        if flags & NICK != 0 {
            let length = usize::from(r.u8().map_err(s)?);
            let nick = std::str::from_utf8(r.take(length).map_err(s)?)
                .map_err(|_| s(StateError::Contact))?;
            easy.set_nick(nick).map_err(|_| s(StateError::Contact))?;
        }
        if flags & CHAT != 0 {
            let length = r.u32().map_err(s)? as usize;
            easy.chat = super::Chat::restore(r.take(length).map_err(s)?)
                .map_err(|_| s(StateError::Contact))?;
        }
        if flags & ROOMS != 0 {
            let length = r.u32().map_err(s)? as usize;
            let now_ms = super::seconds().saturating_mul(1000);
            easy.rooms = super::Rooms::restore(r.take(length).map_err(s)?, now_ms)
                .map_err(|_| s(StateError::Contact))?;
        }
        if r.0.first() == Some(&SEQUENCE) {
            r.take(1).map_err(s)?;
            let mark = r.u32().map_err(s)?;
            easy.node.raise_sequence(mark);
        }
        // Older builds wrote the secrets with one previous one (`P`) or three (`Q`).
        if let Some(&tag @ (PSKS | PSKS_OLDER | PSKS_SINGLE)) = r.0.first() {
            r.take(1).map_err(s)?;
            if tag == PSKS_SINGLE {
                r.take(1).map_err(s)?;
            }
            let slots = match tag {
                PSKS => 1,
                PSKS_OLDER => 3,
                _ => 0,
            };
            easy.read_secrets(&mut r, slots).map_err(s)?;
        }

        if r.0.first() == Some(&FILES) {
            r.take(1).map_err(s)?;
            let length = r.u32().map_err(s)? as usize;
            easy.saved_files = r.take(length).map_err(s)?.to_vec();
        }
        if r.0.first() == Some(&REQUESTS) {
            r.take(1).map_err(s)?;
            let length = r.u32().map_err(s)? as usize;
            easy.requests = super::Requests::restore(r.take(length).map_err(s)?)
                .map_err(|_| s(StateError::Contact))?;
        }
        if r.0.first() == Some(&MUTED) {
            r.take(1).map_err(s)?;
            let count = usize::from(r.u16().map_err(s)?);
            if count > MAX_CONTACTS {
                return Err(s(StateError::Contact));
            }
            for _ in 0..count {
                let id = r.take(PEER_ID_LEN).map_err(s)?;
                let peer = PeerId::decode(id).map_err(|_| s(StateError::Contact))?;
                easy.muted.insert(peer);
            }
        }
        if r.0.first() == Some(&CAPS) {
            r.take(1).map_err(s)?;
            let count = usize::from(r.u16().map_err(s)?);
            if count > MAX_CONTACTS {
                return Err(s(StateError::Contact));
            }
            for _ in 0..count {
                let id = r.take(PEER_ID_LEN).map_err(s)?;
                let peer = PeerId::decode(id).map_err(|_| s(StateError::Contact))?;
                let caps = Caps::from_bits(r.u8().map_err(s)?)
                    .ok_or_else(|| s(StateError::Contact))?
                    .union(Caps::MESSAGE);
                easy.trust
                    .trust_verified(peer, caps)
                    .map_err(|_| s(StateError::Contact))?;
            }
        }
        if r.0.first() == Some(&SEEN) {
            r.take(1).map_err(s)?;
            let count = usize::from(r.u16().map_err(s)?);
            if count > MAX_CONTACTS {
                return Err(s(StateError::Contact));
            }
            for _ in 0..count {
                let id = r.take(PEER_ID_LEN).map_err(s)?;
                let peer = PeerId::decode(id).map_err(|_| s(StateError::Contact))?;
                let time = r.u64().map_err(s)?;
                easy.last_online.insert(peer, time);
            }
        }
        if !r.0.is_empty() {
            return Err(s(StateError::Trailing));
        }
        easy.node.apply_trust(&easy.trust, super::seconds());
        Ok(easy)
    }
}
