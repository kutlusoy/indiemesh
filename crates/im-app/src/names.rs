//! Readable names without a registry (IM-Applications: programs). A name is only
//! ever a suggestion: an identity may sign the name it likes to be called,
//! anybody who asks that identity gets the signed claim, and the person who
//! asked decides what to do with it. Nothing here makes a name unique or
//! owned, so there is nothing to seize, squat or censor; two identities can
//! claim the same name and the screen shows both. The petnames people give
//! their contacts stay the only names that count (`Easy::add_contact`).

use crate::{ChannelId, Error, Event, Mode, Node, Reason, ServiceId};
use im_core::{
    address::Address,
    identity::{IdentityKey, PeerId, PEER_ID_LEN},
};
use std::collections::HashMap;

pub const SERVICE_NAME: &str = "indiemesh/name/1";
/// Longest name in octets of UTF-8.
pub const MAX_NAME: usize = 32;
const LABEL: &[u8] = b"IndieMesh/IM-0051/v1/name:";
const VERSION: u8 = 1;
const SIGNATURE_LEN: usize = 64;

pub fn service() -> ServiceId {
    ServiceId::from_name(SERVICE_NAME)
}

const SHORT_HEAD: usize = 3;
const SHORT_TAIL: usize = 5;
const SHORT_LEN: usize = SHORT_HEAD + SHORT_TAIL;

/// The first three and the last five characters of the address text. Only
/// 40 bits: a reading and typing aid, never an identity (IM-Identity: address).
pub fn short_key(address: &Address) -> String {
    let text = address.encode();
    let text = String::from_utf8_lossy(&text);
    format!(
        "{}{}",
        &text[..SHORT_HEAD],
        &text[text.len() - SHORT_TAIL..]
    )
}

/// `nick@<short key>.indie`, or `abc..xyz12` for somebody without a nick.
pub fn short_name(nick: Option<&str>, address: &Address) -> String {
    let key = short_key(address);
    match nick {
        Some(nick) => format!("{nick}@{key}.indie"),
        None => format!("{}..{}", &key[..SHORT_HEAD], &key[SHORT_HEAD..]),
    }
}

/// Splits `nick@<short key>.indie` into the nick and the lowercase key.
pub fn parse_short(text: &str) -> Option<(String, String)> {
    let text = text.trim();
    let host = text.get(..text.len().checked_sub(6)?)?;
    if !text[host.len()..].eq_ignore_ascii_case(".indie") {
        return None;
    }
    let (nick, key) = host.rsplit_once('@')?;
    let key = key.to_ascii_lowercase();
    let base32 = |c: char| c.is_ascii_lowercase() || ('2'..='7').contains(&c);
    (valid(nick) && key.len() == SHORT_LEN && key.chars().all(base32))
        .then(|| (nick.to_owned(), key))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NameError {
    /// Empty, longer than `MAX_NAME`, with control characters or with
    /// leading or trailing blanks.
    InvalidName,
    /// The octets are not a claim.
    Malformed,
    /// The signature does not match the identity and the name.
    BadSignature,
}

/// "This identity likes to be called `name`", signed by the identity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NameClaim {
    identity: [u8; PEER_ID_LEN],
    name: String,
    signature: [u8; SIGNATURE_LEN],
}

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name == name.trim()
        && !name.chars().any(char::is_control)
}

impl NameClaim {
    pub fn sign(identity: &IdentityKey, name: &str) -> Result<Self, NameError> {
        if !valid(name) {
            return Err(NameError::InvalidName);
        }
        let peer = identity.peer_id().map_err(|_| NameError::Malformed)?;
        let mut claim = Self {
            identity: *peer.as_bytes(),
            name: name.to_owned(),
            signature: [0; SIGNATURE_LEN],
        };
        claim.signature = identity.sign(&claim.signed());
        Ok(claim)
    }

    fn signed(&self) -> Vec<u8> {
        let mut out = LABEL.to_vec();
        out.extend_from_slice(&self.identity);
        out.extend_from_slice(self.name.as_bytes());
        out
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn peer(&self) -> Result<PeerId, NameError> {
        PeerId::decode(&self.identity).map_err(|_| NameError::Malformed)
    }

    pub fn verify(&self) -> Result<(), NameError> {
        self.peer()?
            .verify(&self.signed(), &self.signature)
            .map_err(|_| NameError::BadSignature)
    }

    /// Version, name length, name, identity, signature.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![VERSION, self.name.len() as u8];
        out.extend_from_slice(self.name.as_bytes());
        out.extend_from_slice(&self.identity);
        out.extend_from_slice(&self.signature);
        out
    }

    /// Strict: the exact length, a valid name, a valid signature.
    pub fn decode(bytes: &[u8]) -> Result<Self, NameError> {
        let [version, len, rest @ ..] = bytes else {
            return Err(NameError::Malformed);
        };
        let len = usize::from(*len);
        if *version != VERSION || len > MAX_NAME || rest.len() != len + PEER_ID_LEN + SIGNATURE_LEN
        {
            return Err(NameError::Malformed);
        }
        let name = std::str::from_utf8(&rest[..len]).map_err(|_| NameError::Malformed)?;
        if !valid(name) {
            return Err(NameError::InvalidName);
        }
        let mut identity = [0; PEER_ID_LEN];
        identity.copy_from_slice(&rest[len..len + PEER_ID_LEN]);
        let mut signature = [0; SIGNATURE_LEN];
        signature.copy_from_slice(&rest[len + PEER_ID_LEN..]);
        let claim = Self {
            identity,
            name: name.to_owned(),
            signature,
        };
        claim.verify()?;
        Ok(claim)
    }
}

/// Names others suggested for identities, one per identity, bounded. A
/// newer claim of the same identity replaces the older one. These are not
/// contacts: nothing is trusted or allowed because of a suggestion.
pub struct Suggestions {
    max: usize,
    names: HashMap<PeerId, String>,
}

impl Suggestions {
    pub fn new(max: usize) -> Self {
        Self {
            max,
            names: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.names.len()
    }

    pub fn is_empty(&self) -> bool {
        self.names.is_empty()
    }

    /// Stores a verified claim; false when it is invalid or the list is full
    /// of other identities.
    pub fn add(&mut self, claim: &NameClaim) -> bool {
        let Ok(peer) = claim.peer() else {
            return false;
        };
        if claim.verify().is_err() {
            return false;
        }
        if !self.names.contains_key(&peer) && self.names.len() >= self.max {
            return false;
        }
        self.names.insert(peer, claim.name.clone());
        true
    }

    pub fn name_of(&self, peer: &PeerId) -> Option<&str> {
        self.names.get(peer).map(String::as_str)
    }

    /// Every identity that suggested exactly this name. More than one means
    /// the name is ambiguous and must be shown with the addresses.
    pub fn find(&self, name: &str) -> Vec<PeerId> {
        let mut found: Vec<PeerId> = self
            .names
            .iter()
            .filter(|(_, n)| n.as_str() == name)
            .map(|(peer, _)| *peer)
            .collect();
        found.sort_by_key(|p| *p.as_bytes());
        found
    }
}

/// Answers name queries with the own claim. Without a claim every query is
/// refused: a node that does not care to be named says nothing.
pub struct NameServer {
    claim: Option<NameClaim>,
    sending: Vec<(ChannelId, Vec<u8>)>,
}

impl NameServer {
    pub fn new(claim: Option<NameClaim>) -> Self {
        Self {
            claim,
            sending: Vec::new(),
        }
    }

    pub fn set_claim(&mut self, claim: Option<NameClaim>) {
        self.claim = claim;
    }

    /// Call it after every `Node::poll` with that poll's events.
    pub fn poll(&mut self, node: &mut Node, events: &[Event]) {
        let _ = node.listen(service());
        for event in events {
            match event {
                Event::Incoming {
                    channel,
                    service: id,
                    ..
                } if *id == service() => match &self.claim {
                    Some(claim) if node.accept(*channel).is_ok() => {
                        self.sending.push((*channel, claim.encode()));
                    }
                    _ => {
                        let _ = node.reject(*channel, Reason::Refused);
                    }
                },
                Event::Reset(channel) => self.sending.retain(|(c, _)| c != channel),
                _ => {}
            }
        }
        self.sending.retain_mut(|(channel, out)| {
            match node.send(*channel, out) {
                Ok(n) => {
                    out.drain(..n);
                }
                Err(Error::WouldBlock | Error::WrongState) => {}
                Err(_) => return false,
            }
            if out.is_empty() {
                let _ = node.finish(*channel);
                false
            } else {
                true
            }
        });
    }
}

/// Asks one connected peer for its claim.
pub struct NameQuery {
    channel: ChannelId,
    buffer: Vec<u8>,
}

impl NameQuery {
    pub fn peer(&self) -> PeerId {
        self.channel.peer()
    }

    pub fn open(node: &mut Node, peer: PeerId) -> Result<Self, Error> {
        Ok(Self {
            channel: node.open(peer, service(), Mode::Stream)?,
            buffer: Vec::new(),
        })
    }

    /// `Ok(None)` while waiting; the claim once it arrived whole and valid
    /// and names the peer that was asked (a peer cannot name somebody else).
    /// An error ends the query.
    pub fn poll(&mut self, node: &mut Node) -> Result<Option<NameClaim>, NameError> {
        let mut chunk = [0u8; 256];
        loop {
            match node.receive(self.channel, &mut chunk) {
                Ok(0) => break,
                Ok(n) => {
                    self.buffer.extend_from_slice(&chunk[..n]);
                    if self.buffer.len() > 2 + MAX_NAME + PEER_ID_LEN + SIGNATURE_LEN {
                        let _ = node.reset(self.channel);
                        return Err(NameError::Malformed);
                    }
                }
                Err(Error::WouldBlock | Error::WrongState) => return Ok(None),
                Err(_) => return Err(NameError::Malformed),
            }
        }
        let claim = NameClaim::decode(&self.buffer)?;
        if claim.peer()? != self.channel.peer() {
            return Err(NameError::BadSignature);
        }
        Ok(Some(claim))
    }
}

#[cfg(test)]
mod tests;
