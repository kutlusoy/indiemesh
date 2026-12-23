use crate::identity::{IdentityKey, PeerId, PEER_ID_LEN, SIGNATURE_LEN};

const TIME_LEN: usize = 8;
const INVITATION_LABEL: &[u8] = b"IndieMesh/IM-0033/v1/invitation:";
const INTRODUCTION_LABEL: &[u8] = b"IndieMesh/IM-0033/v1/introduction:";
const REVOCATION_LABEL: &[u8] = b"IndieMesh/IM-0033/v1/revocation:";
const MAX_SIGNED: usize = 160;

pub const INVITATION_LEN: usize = 4 + PEER_ID_LEN + 1 + TIME_LEN + SIGNATURE_LEN;
pub const INTRODUCTION_LEN: usize = 4 + 2 * PEER_ID_LEN + 1 + TIME_LEN + SIGNATURE_LEN;
pub const REVOCATION_LEN: usize = 4 + PEER_ID_LEN + SIGNATURE_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrustError {
    InvalidLength,
    InvalidEncoding,
    InvalidSignature,
    Expired,
    SelfReference,
    Blocked,
    Capacity,
    NotAuthorized,
    ClockRegression,
}

/// Capabilities are granted per identity by local policy. They never widen by themselves.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Caps(u8);

impl Caps {
    pub const NONE: Self = Self(0);
    /// Open sessions with and accept sessions from the peer.
    pub const MESSAGE: Self = Self(1);
    /// Use the peer as a forwarder for local traffic.
    pub const RELAY: Self = Self(2);
    /// Use the peer as an internet gateway.
    pub const GATEWAY: Self = Self(4);
    /// Accept introductions signed by the peer.
    pub const INTRODUCE: Self = Self(8);
    const ALL: u8 = 15;

    pub fn from_bits(bits: u8) -> Option<Self> {
        (bits & !Self::ALL == 0).then_some(Self(bits))
    }

    pub fn bits(self) -> u8 {
        self.0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn contains(self, other: Self) -> bool {
        other.0 & !self.0 == 0
    }

    pub fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub fn intersect(self, other: Self) -> Self {
        Self(self.0 & other.0)
    }
}

fn signed_input(label: &[u8], body: &[u8]) -> ([u8; MAX_SIGNED], usize) {
    let mut input = [0; MAX_SIGNED];
    input[..label.len()].copy_from_slice(label);
    input[label.len()..label.len() + body.len()].copy_from_slice(body);
    (input, label.len() + body.len())
}

fn sign(identity: &IdentityKey, label: &[u8], body: &[u8]) -> [u8; SIGNATURE_LEN] {
    let (input, len) = signed_input(label, body);
    identity.sign(&input[..len])
}

fn verify(
    signer: &PeerId,
    label: &[u8],
    body: &[u8],
    signature: &[u8; SIGNATURE_LEN],
) -> Result<(), TrustError> {
    let (input, len) = signed_input(label, body);
    signer
        .verify(&input[..len], signature)
        .map_err(|_| TrustError::InvalidSignature)
}

fn peer_at(bytes: &[u8], offset: usize) -> Result<PeerId, TrustError> {
    PeerId::decode(&bytes[offset..offset + PEER_ID_LEN]).map_err(|_| TrustError::InvalidEncoding)
}

fn time_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_be_bytes(bytes[offset..offset + TIME_LEN].try_into().unwrap())
}

fn signature_at(bytes: &[u8]) -> [u8; SIGNATURE_LEN] {
    bytes[bytes.len() - SIGNATURE_LEN..].try_into().unwrap()
}

fn valid_at(not_after: u64, now: u64) -> bool {
    not_after == 0 || now <= not_after
}

/// Self-signed contact card for out-of-band exchange. The signature proves possession of the
/// key but cannot prove that the card reached the user unchanged; the user must compare the
/// identity through a trusted channel. `offers` is informational for the receiver.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Invitation {
    peer: PeerId,
    offers: Caps,
    not_after: u64,
    signature: [u8; SIGNATURE_LEN],
}

impl Invitation {
    /// A zero `not_after` means no expiry. Otherwise it is a caller-defined time in seconds.
    pub fn create(
        identity: &IdentityKey,
        offers: Caps,
        not_after: u64,
    ) -> Result<Self, TrustError> {
        let peer = identity
            .peer_id()
            .map_err(|_| TrustError::InvalidEncoding)?;
        let mut card = Self {
            peer,
            offers,
            not_after,
            signature: [0; SIGNATURE_LEN],
        };
        let body = card.body();
        card.signature = sign(identity, INVITATION_LABEL, &body);
        Ok(card)
    }

    fn body(&self) -> [u8; INVITATION_LEN - SIGNATURE_LEN] {
        let mut body = [0; INVITATION_LEN - SIGNATURE_LEN];
        body[..4].copy_from_slice(b"IMI1");
        body[4..4 + PEER_ID_LEN].copy_from_slice(self.peer.as_bytes());
        body[4 + PEER_ID_LEN] = self.offers.bits();
        body[5 + PEER_ID_LEN..].copy_from_slice(&self.not_after.to_be_bytes());
        body
    }

    pub fn encode(&self) -> [u8; INVITATION_LEN] {
        let mut out = [0; INVITATION_LEN];
        out[..INVITATION_LEN - SIGNATURE_LEN].copy_from_slice(&self.body());
        out[INVITATION_LEN - SIGNATURE_LEN..].copy_from_slice(&self.signature);
        out
    }

    /// Decoding verifies the self-signature and rejects any non-canonical field.
    pub fn decode(bytes: &[u8]) -> Result<Self, TrustError> {
        if bytes.len() != INVITATION_LEN {
            return Err(TrustError::InvalidLength);
        }
        if bytes[..4] != *b"IMI1" {
            return Err(TrustError::InvalidEncoding);
        }
        let card = Self {
            peer: peer_at(bytes, 4)?,
            offers: Caps::from_bits(bytes[4 + PEER_ID_LEN]).ok_or(TrustError::InvalidEncoding)?,
            not_after: time_at(bytes, 5 + PEER_ID_LEN),
            signature: signature_at(bytes),
        };
        verify(&card.peer, INVITATION_LABEL, &card.body(), &card.signature)?;
        Ok(card)
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn offers(&self) -> Caps {
        self.offers
    }

    pub fn not_after(&self) -> u64 {
        self.not_after
    }

    pub fn is_valid_at(&self, now: u64) -> bool {
        valid_at(self.not_after, now)
    }
}

/// Statement by a verified peer that `introduced` may be used for sessions.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Introduction {
    introducer: PeerId,
    introduced: PeerId,
    caps: Caps,
    not_after: u64,
    signature: [u8; SIGNATURE_LEN],
}

impl Introduction {
    pub fn create(
        introducer: &IdentityKey,
        introduced: PeerId,
        caps: Caps,
        not_after: u64,
    ) -> Result<Self, TrustError> {
        let introducer_id = introducer
            .peer_id()
            .map_err(|_| TrustError::InvalidEncoding)?;
        if introducer_id == introduced {
            return Err(TrustError::SelfReference);
        }
        let mut statement = Self {
            introducer: introducer_id,
            introduced,
            caps,
            not_after,
            signature: [0; SIGNATURE_LEN],
        };
        let body = statement.body();
        statement.signature = sign(introducer, INTRODUCTION_LABEL, &body);
        Ok(statement)
    }

    fn body(&self) -> [u8; INTRODUCTION_LEN - SIGNATURE_LEN] {
        let mut body = [0; INTRODUCTION_LEN - SIGNATURE_LEN];
        body[..4].copy_from_slice(b"IMN1");
        body[4..4 + PEER_ID_LEN].copy_from_slice(self.introducer.as_bytes());
        body[4 + PEER_ID_LEN..4 + 2 * PEER_ID_LEN].copy_from_slice(self.introduced.as_bytes());
        body[4 + 2 * PEER_ID_LEN] = self.caps.bits();
        body[5 + 2 * PEER_ID_LEN..].copy_from_slice(&self.not_after.to_be_bytes());
        body
    }

    pub fn encode(&self) -> [u8; INTRODUCTION_LEN] {
        let mut out = [0; INTRODUCTION_LEN];
        out[..INTRODUCTION_LEN - SIGNATURE_LEN].copy_from_slice(&self.body());
        out[INTRODUCTION_LEN - SIGNATURE_LEN..].copy_from_slice(&self.signature);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, TrustError> {
        if bytes.len() != INTRODUCTION_LEN {
            return Err(TrustError::InvalidLength);
        }
        if bytes[..4] != *b"IMN1" {
            return Err(TrustError::InvalidEncoding);
        }
        let statement = Self {
            introducer: peer_at(bytes, 4)?,
            introduced: peer_at(bytes, 4 + PEER_ID_LEN)?,
            caps: Caps::from_bits(bytes[4 + 2 * PEER_ID_LEN]).ok_or(TrustError::InvalidEncoding)?,
            not_after: time_at(bytes, 5 + 2 * PEER_ID_LEN),
            signature: signature_at(bytes),
        };
        if statement.introducer == statement.introduced {
            return Err(TrustError::SelfReference);
        }
        verify(
            &statement.introducer,
            INTRODUCTION_LABEL,
            &statement.body(),
            &statement.signature,
        )?;
        Ok(statement)
    }

    pub fn introducer(&self) -> PeerId {
        self.introducer
    }

    pub fn introduced(&self) -> PeerId {
        self.introduced
    }

    pub fn caps(&self) -> Caps {
        self.caps
    }

    pub fn not_after(&self) -> u64 {
        self.not_after
    }

    pub fn is_valid_at(&self, now: u64) -> bool {
        valid_at(self.not_after, now)
    }
}

/// Self-revocation by the key holder. Only the holder can create it, so accepting it can at
/// most deny service to an identity whose owner asked for exactly that.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Revocation {
    peer: PeerId,
    signature: [u8; SIGNATURE_LEN],
}

impl Revocation {
    pub fn create(identity: &IdentityKey) -> Result<Self, TrustError> {
        let peer = identity
            .peer_id()
            .map_err(|_| TrustError::InvalidEncoding)?;
        let signature = sign(identity, REVOCATION_LABEL, &Self::body(&peer));
        Ok(Self { peer, signature })
    }

    fn body(peer: &PeerId) -> [u8; REVOCATION_LEN - SIGNATURE_LEN] {
        let mut body = [0; REVOCATION_LEN - SIGNATURE_LEN];
        body[..4].copy_from_slice(b"IMR1");
        body[4..].copy_from_slice(peer.as_bytes());
        body
    }

    pub fn encode(&self) -> [u8; REVOCATION_LEN] {
        let mut out = [0; REVOCATION_LEN];
        out[..REVOCATION_LEN - SIGNATURE_LEN].copy_from_slice(&Self::body(&self.peer));
        out[REVOCATION_LEN - SIGNATURE_LEN..].copy_from_slice(&self.signature);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, TrustError> {
        if bytes.len() != REVOCATION_LEN {
            return Err(TrustError::InvalidLength);
        }
        if bytes[..4] != *b"IMR1" {
            return Err(TrustError::InvalidEncoding);
        }
        let peer = peer_at(bytes, 4)?;
        let signature = signature_at(bytes);
        verify(&peer, REVOCATION_LABEL, &Self::body(&peer), &signature)?;
        Ok(Self { peer, signature })
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Level {
    /// Established by the user through an out-of-band exchange or provisioning.
    Verified,
    /// Vouched for by a verified introducer. Limited to sessions and never transitive.
    Introduced,
    /// Refused. Kept so that rediscovery cannot silently re-add the identity.
    Blocked,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry {
    peer: PeerId,
    level: Level,
    caps: Caps,
    introducer: Option<PeerId>,
    not_after: u64,
}

impl Entry {
    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn level(&self) -> Level {
        self.level
    }

    pub fn caps(&self) -> Caps {
        self.caps
    }

    pub fn introducer(&self) -> Option<PeerId> {
        self.introducer
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Added,
    Unchanged,
}

/// Bounded local trust table. Trust is a local, explicit, per-identity decision; discovery,
/// network position and relays never create it. Persistence is the platform's responsibility.
pub struct TrustStore<const N: usize> {
    local: PeerId,
    entries: [Option<Entry>; N],
    now: u64,
}

impl<const N: usize> TrustStore<N> {
    pub fn new(local: PeerId) -> Self {
        Self {
            local,
            entries: [None; N],
            now: 0,
        }
    }

    /// Moves the store clock forward and drops expired introductions. A platform that accepts
    /// introductions MUST call this regularly; `admitted` and `admits` use this clock.
    pub fn advance(&mut self, now: u64) -> Result<usize, TrustError> {
        if now < self.now {
            return Err(TrustError::ClockRegression);
        }
        self.now = now;
        Ok(self.expire(now))
    }

    /// Whether the peer may open sessions, judged at the store clock.
    pub fn admits(&self, peer: &PeerId) -> bool {
        self.authorized(peer, Caps::MESSAGE, self.now)
    }

    /// Looks up raw advertised identity bytes without decoding them, so that unknown
    /// identities are rejected before any public-key operation.
    pub fn admitted(&self, advertised: &[u8]) -> Option<PeerId> {
        self.entries
            .iter()
            .flatten()
            .find(|entry| entry.peer.as_bytes().as_slice() == advertised)
            .filter(|entry| self.admits(&entry.peer))
            .map(|entry| entry.peer)
    }

    pub fn len(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// All entries, including blocked ones.
    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().flatten()
    }

    pub fn get(&self, peer: &PeerId) -> Option<&Entry> {
        self.entries
            .iter()
            .flatten()
            .find(|entry| entry.peer == *peer)
    }

    fn slot(&mut self, peer: &PeerId) -> Result<&mut Option<Entry>, TrustError> {
        let index = self
            .entries
            .iter()
            .position(|e| e.as_ref().is_some_and(|e| e.peer == *peer))
            .or_else(|| self.entries.iter().position(Option::is_none))
            .ok_or(TrustError::Capacity)?;
        Ok(&mut self.entries[index])
    }

    fn drop_introduced_by(&mut self, introducer: &PeerId) {
        for entry in &mut self.entries {
            if entry
                .is_some_and(|e| e.level == Level::Introduced && e.introducer == Some(*introducer))
            {
                *entry = None;
            }
        }
    }

    /// Records a user decision after an out-of-band verification.
    pub fn trust_verified(&mut self, peer: PeerId, granted: Caps) -> Result<(), TrustError> {
        if peer == self.local {
            return Err(TrustError::SelfReference);
        }
        if self.get(&peer).is_some_and(|e| e.level == Level::Blocked) {
            return Err(TrustError::Blocked);
        }
        *self.slot(&peer)? = Some(Entry {
            peer,
            level: Level::Verified,
            caps: granted,
            introducer: None,
            not_after: 0,
        });
        Ok(())
    }

    pub fn block(&mut self, peer: PeerId) -> Result<(), TrustError> {
        if peer == self.local {
            return Err(TrustError::SelfReference);
        }
        *self.slot(&peer)? = Some(Entry {
            peer,
            level: Level::Blocked,
            caps: Caps::NONE,
            introducer: None,
            not_after: 0,
        });
        self.drop_introduced_by(&peer);
        Ok(())
    }

    /// Removes a block. The identity is untrusted afterwards, not restored.
    pub fn unblock(&mut self, peer: &PeerId) -> bool {
        self.remove_where(peer, Level::Blocked)
    }

    /// Removes a verified or introduced entry and everything it introduced.
    /// A repeated introduction can re-add an introduced peer; use `block` to prevent that.
    pub fn remove(&mut self, peer: &PeerId) -> bool {
        let removed =
            self.remove_where(peer, Level::Verified) || self.remove_where(peer, Level::Introduced);
        if removed {
            self.drop_introduced_by(peer);
        }
        removed
    }

    fn remove_where(&mut self, peer: &PeerId, level: Level) -> bool {
        for entry in &mut self.entries {
            if entry.is_some_and(|e| e.peer == *peer && e.level == level) {
                *entry = None;
                return true;
            }
        }
        false
    }

    pub fn accept_introduction(
        &mut self,
        introduction: &Introduction,
        now: u64,
    ) -> Result<Outcome, TrustError> {
        if !introduction.is_valid_at(now) {
            return Err(TrustError::Expired);
        }
        let introducer = self
            .get(&introduction.introducer)
            .ok_or(TrustError::NotAuthorized)?;
        if introducer.level != Level::Verified || !introducer.caps.contains(Caps::INTRODUCE) {
            return Err(TrustError::NotAuthorized);
        }
        let peer = introduction.introduced;
        if peer == self.local {
            return Err(TrustError::SelfReference);
        }
        let caps = introduction.caps.intersect(Caps::MESSAGE);
        if caps.is_empty() {
            return Err(TrustError::NotAuthorized);
        }
        match self.get(&peer).map(|e| e.level) {
            Some(Level::Blocked) => return Err(TrustError::Blocked),
            Some(Level::Verified) => return Ok(Outcome::Unchanged),
            _ => {}
        }
        *self.slot(&peer)? = Some(Entry {
            peer,
            level: Level::Introduced,
            caps,
            introducer: Some(introduction.introducer),
            not_after: introduction.not_after,
        });
        Ok(Outcome::Added)
    }

    /// Returns whether an existing entry was blocked. Revocations for unknown identities are
    /// ignored so that they cannot fill the table.
    pub fn apply_revocation(&mut self, revocation: &Revocation) -> bool {
        let peer = revocation.peer;
        let Some(entry) = self.get(&peer) else {
            return false;
        };
        if entry.level == Level::Blocked {
            return false;
        }
        self.block(peer).is_ok()
    }

    /// Drops expired introduced entries and returns how many were removed.
    pub fn expire(&mut self, now: u64) -> usize {
        let mut removed = 0;
        for entry in &mut self.entries {
            if entry.is_some_and(|e| e.level == Level::Introduced && !valid_at(e.not_after, now)) {
                *entry = None;
                removed += 1;
            }
        }
        removed
    }

    pub fn authorized(&self, peer: &PeerId, capability: Caps, now: u64) -> bool {
        if capability.is_empty() {
            return false;
        }
        self.get(peer).is_some_and(|e| match e.level {
            Level::Verified => e.caps.contains(capability),
            Level::Introduced => valid_at(e.not_after, now) && e.caps.contains(capability),
            Level::Blocked => false,
        })
    }
}

#[cfg(test)]
mod tests;
