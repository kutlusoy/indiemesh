//! Open link handshake (IM-Links: open handshake): peers need not know each other in advance.

use super::{exact, EntropySource, Resolver, Session, SessionError, TAG_LEN};
use alloc::boxed::Box;
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN, SIGNATURE_LEN};
use snow::{Builder, HandshakeState, TransportState};
use zeroize::Zeroizing;

pub mod cookie;
pub mod datagram;

const SUITE: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"IndieMesh/IM-0036/v1";
const LABEL: &[u8] = b"IndieMesh/IM-0036/v1/channel-binding:";
const HASH_LEN: usize = 32;
pub(crate) const INITIATOR_ROLE: u8 = 1;
pub(crate) const RESPONDER_ROLE: u8 = 2;
pub(crate) const PROOF_LEN: usize = PEER_ID_LEN + SIGNATURE_LEN;

pub const FIRST_LEN: usize = 32;
pub const SECOND_LEN: usize = 96;
pub const THIRD_LEN: usize = 64;
pub const PROOF_RECORD_LEN: usize = PROOF_LEN + TAG_LEN;

fn proof_input(role: u8, hash: &[u8; HASH_LEN]) -> [u8; LABEL.len() + 1 + HASH_LEN] {
    let mut input = [0; LABEL.len() + 1 + HASH_LEN];
    input[..LABEL.len()].copy_from_slice(LABEL);
    input[LABEL.len()] = role;
    input[LABEL.len() + 1..].copy_from_slice(hash);
    input
}

pub(crate) fn handshake_hash(noise: &HandshakeState) -> Result<[u8; HASH_LEN], SessionError> {
    noise
        .get_handshake_hash()
        .try_into()
        .map_err(|_| SessionError::Noise)
}

pub(crate) fn same_identity(key: &IdentityKey, expected: PeerId) -> Result<(), SessionError> {
    match key.peer_id() {
        Ok(id) if id == expected => Ok(()),
        _ => Err(SessionError::Authentication),
    }
}

pub(crate) fn build(
    entropy: EntropySource,
    initiator: bool,
    prologue: &[u8],
) -> Result<HandshakeState, SessionError> {
    let builder = Builder::with_resolver(SUITE.parse()?, Box::new(Resolver(entropy)));
    let keys = builder.generate_keypair()?;
    let private = Zeroizing::new(keys.private);
    let builder = builder.local_private_key(&private)?.prologue(prologue)?;
    Ok(if initiator {
        builder.build_initiator()?
    } else {
        builder.build_responder()?
    })
}

fn seal_proof(
    noise: &mut TransportState,
    local: &IdentityKey,
    role: u8,
    hash: &[u8; HASH_LEN],
) -> Result<[u8; PROOF_RECORD_LEN], SessionError> {
    let identity = local.peer_id().map_err(|_| SessionError::Authentication)?;
    let mut plain = [0; PROOF_LEN];
    plain[..PEER_ID_LEN].copy_from_slice(identity.as_bytes());
    plain[PEER_ID_LEN..].copy_from_slice(&local.sign(&proof_input(role, hash)));
    let mut record = [0; PROOF_RECORD_LEN];
    exact(noise.write_message(&plain, &mut record)?, PROOF_RECORD_LEN)?;
    Ok(record)
}

fn open_proof(
    noise: &mut TransportState,
    local: PeerId,
    role: u8,
    hash: &[u8; HASH_LEN],
    record: &[u8],
) -> Result<PeerId, SessionError> {
    exact(record.len(), PROOF_RECORD_LEN)?;
    let mut plain = [0; PROOF_LEN];
    exact(noise.read_message(record, &mut plain)?, PROOF_LEN)?;
    let peer = PeerId::decode(&plain[..PEER_ID_LEN]).map_err(|_| SessionError::Authentication)?;
    if peer == local {
        return Err(SessionError::SameIdentity);
    }
    let signature: [u8; SIGNATURE_LEN] = plain[PEER_ID_LEN..]
        .try_into()
        .map_err(|_| SessionError::InvalidLength)?;
    peer.verify(&proof_input(role, hash), &signature)
        .map_err(|_| SessionError::Authentication)?;
    Ok(peer)
}

pub struct Initiator {
    noise: HandshakeState,
    local: PeerId,
    expected: Option<PeerId>,
}

impl Initiator {
    /// `expected` optionally pins the responder; `None` accepts any identity.
    pub fn start(
        local: &IdentityKey,
        expected: Option<PeerId>,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        let mut noise = build(entropy, true, PROLOGUE)?;
        let mut message = [0; FIRST_LEN];
        exact(noise.write_message(&[], &mut message)?, FIRST_LEN)?;
        Ok((
            Self {
                noise,
                local,
                expected,
            },
            message,
        ))
    }

    /// Returns the third handshake message and the initiator proof record.
    /// `local` must be the identity passed to `start`.
    pub fn receive(
        mut self,
        local: &IdentityKey,
        message: &[u8],
    ) -> Result<(AwaitProof, [u8; THIRD_LEN], [u8; PROOF_RECORD_LEN]), SessionError> {
        exact(message.len(), SECOND_LEN)?;
        same_identity(local, self.local)?;
        exact(self.noise.read_message(message, &mut [])?, 0)?;
        let mut third = [0; THIRD_LEN];
        exact(self.noise.write_message(&[], &mut third)?, THIRD_LEN)?;
        let hash = handshake_hash(&self.noise)?;
        let mut noise = self.noise.into_transport_mode()?;
        let record = seal_proof(&mut noise, local, INITIATOR_ROLE, &hash)?;
        Ok((
            AwaitProof {
                noise,
                hash,
                local: self.local,
                expected: self.expected,
            },
            third,
            record,
        ))
    }
}

pub struct AwaitProof {
    noise: TransportState,
    hash: [u8; HASH_LEN],
    local: PeerId,
    expected: Option<PeerId>,
}

impl AwaitProof {
    /// Verifies the responder proof. The caller applies its admission policy
    /// to `Session::peer` before using the session.
    pub fn finish(mut self, record: &[u8]) -> Result<Session, SessionError> {
        let peer = open_proof(
            &mut self.noise,
            self.local,
            RESPONDER_ROLE,
            &self.hash,
            record,
        )?;
        if self.expected.is_some_and(|expected| expected != peer) {
            return Err(SessionError::Authentication);
        }
        Ok(Session {
            noise: Some(self.noise),
            peer,
            sent: 1,
            received: 1,
        })
    }
}

pub struct Responder {
    noise: HandshakeState,
    local: PeerId,
}

impl Responder {
    pub fn accept(
        local: &IdentityKey,
        entropy: EntropySource,
        message: &[u8],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        exact(message.len(), FIRST_LEN)?;
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        let mut noise = build(entropy, false, PROLOGUE)?;
        exact(noise.read_message(message, &mut [])?, 0)?;
        let mut response = [0; SECOND_LEN];
        exact(noise.write_message(&[], &mut response)?, SECOND_LEN)?;
        Ok((Self { noise, local }, response))
    }

    /// Verifies the initiator proof. No signature is produced yet.
    pub fn receive(
        mut self,
        local: &IdentityKey,
        third: &[u8],
        record: &[u8],
    ) -> Result<PendingResponder, SessionError> {
        exact(third.len(), THIRD_LEN)?;
        same_identity(local, self.local)?;
        exact(self.noise.read_message(third, &mut [])?, 0)?;
        let hash = handshake_hash(&self.noise)?;
        let mut noise = self.noise.into_transport_mode()?;
        let peer = open_proof(&mut noise, self.local, INITIATOR_ROLE, &hash, record)?;
        Ok(PendingResponder {
            noise,
            hash,
            local: self.local,
            peer,
        })
    }
}

/// The initiator is authenticated; the caller decides whether to admit it.
pub struct PendingResponder {
    noise: TransportState,
    hash: [u8; HASH_LEN],
    local: PeerId,
    peer: PeerId,
}

impl PendingResponder {
    pub fn peer(&self) -> PeerId {
        self.peer
    }

    /// Signs the responder proof and returns the session. `local` must be the
    /// identity passed to `accept`.
    pub fn admit(
        mut self,
        local: &IdentityKey,
    ) -> Result<(Session, [u8; PROOF_RECORD_LEN]), SessionError> {
        same_identity(local, self.local)?;
        let record = seal_proof(&mut self.noise, local, RESPONDER_ROLE, &self.hash)?;
        Ok((
            Session {
                noise: Some(self.noise),
                peer: self.peer,
                sent: 1,
                received: 1,
            },
            record,
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests;
