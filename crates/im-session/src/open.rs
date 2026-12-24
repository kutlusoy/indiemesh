//! Open link handshake (IM-Links: open handshake): peers need not know each other in advance.

use super::{exact, next_psk, EntropySource, Psk, Resolver, Session, SessionError, TAG_LEN};
use alloc::boxed::Box;
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN, SIGNATURE_LEN};
use snow::{Builder, HandshakeState, TransportState};
use zeroize::Zeroizing;

pub mod cookie;
pub mod datagram;

const SUITE: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const SUITE_PSK: &str = "Noise_XXpsk2_25519_ChaChaPoly_SHA256";
const HINT_LABEL: &[u8] = b"IndieMesh/IM-0053/v1/psk-hint:";
const PROLOGUE: &[u8] = b"IndieMesh/IM-0036/v1";
const LABEL: &[u8] = b"IndieMesh/IM-0036/v1/channel-binding:";
const HASH_LEN: usize = 32;
pub(crate) const INITIATOR_ROLE: u8 = 1;
pub(crate) const RESPONDER_ROLE: u8 = 2;
pub(crate) const PROOF_LEN: usize = PEER_ID_LEN + SIGNATURE_LEN;

pub const FIRST_LEN: usize = 32;
/// The octet in front of a first message on a stream that tells the suite.
pub const PLAIN_SUITE: u8 = 0;
pub const PSK_SUITE: u8 = 1;
/// `e`, then a nonce and a tag that name the shared secret without showing it, sealed with the tag of the payload.
pub const FIRST_PSK_LEN: usize = 32 + HINT_LEN + TAG_LEN;
pub(crate) const HINT_LEN: usize = 8;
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
    build_with(entropy, initiator, prologue, None)
}

pub(crate) fn build_with(
    entropy: EntropySource,
    initiator: bool,
    prologue: &[u8],
    psk: Option<&Psk>,
) -> Result<HandshakeState, SessionError> {
    let suite = if psk.is_some() { SUITE_PSK } else { SUITE };
    let builder = Builder::with_resolver(suite.parse()?, Box::new(Resolver(entropy)));
    let keys = builder.generate_keypair()?;
    let private = Zeroizing::new(keys.private);
    let mut builder = builder.local_private_key(&private)?.prologue(prologue)?;
    if let Some(psk) = psk {
        builder = builder.psk(2, psk)?;
    }
    Ok(if initiator {
        builder.build_initiator()?
    } else {
        builder.build_responder()?
    })
}

pub(crate) fn hint_tag(psk: &Psk, nonce: &[u8]) -> [u8; HINT_LEN / 2] {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(HINT_LABEL);
    hash.update(psk);
    hash.update(nonce);
    let digest = hash.finalize();
    let mut tag = [0; HINT_LEN / 2];
    tag.copy_from_slice(&digest[..HINT_LEN / 2]);
    tag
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
    psk: Option<Psk>,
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
                psk: None,
            },
            message,
        ))
    }

    /// Like `start`, under a secret shared with the responder. The first
    /// message names the secret with a nonce and a tag only the holder of the
    /// secret can check.
    pub fn start_psk(
        local: &IdentityKey,
        expected: Option<PeerId>,
        psk: Psk,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_PSK_LEN]), SessionError> {
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        let mut noise = build_with(entropy, true, PROLOGUE, Some(&psk))?;
        let mut hint = [0; HINT_LEN];
        entropy(&mut hint[..HINT_LEN / 2]).map_err(|_| SessionError::Noise)?;
        let tag = hint_tag(&psk, &hint[..HINT_LEN / 2]);
        hint[HINT_LEN / 2..].copy_from_slice(&tag);
        let mut message = [0; FIRST_PSK_LEN];
        exact(noise.write_message(&hint, &mut message)?, FIRST_PSK_LEN)?;
        Ok((
            Self {
                noise,
                local,
                expected,
                psk: Some(psk),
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
        let next = self.psk.map(|psk| next_psk(&psk, &hash));
        Ok((
            AwaitProof {
                noise,
                hash,
                local: self.local,
                expected: self.expected,
                next,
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
    next: Option<Psk>,
}

impl AwaitProof {
    /// The secret for the next session with this peer, when one was used.
    pub fn next_psk(&self) -> Option<Psk> {
        self.next
    }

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
    psk: Option<Psk>,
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
        Ok((
            Self {
                noise,
                local,
                psk: None,
            },
            response,
        ))
    }

    /// Answers a first message of the secret suite. `secrets` are the secrets
    /// of all contacts; the one the message names is used, and a message that
    /// names none is refused.
    pub fn accept_psk(
        local: &IdentityKey,
        entropy: EntropySource,
        message: &[u8],
        secrets: &[Psk],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        use subtle::ConstantTimeEq;
        exact(message.len(), FIRST_PSK_LEN)?;
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        // The first message does not depend on the secret: read it once to
        // find which secret it names, and again under that secret.
        let mut hint = [0; HINT_LEN];
        let mut probe = build_with(entropy, false, PROLOGUE, Some(&[0; 32]))?;
        exact(probe.read_message(message, &mut hint)?, HINT_LEN)?;
        let (nonce, tag) = hint.split_at(HINT_LEN / 2);
        let psk = secrets
            .iter()
            .find(|psk| bool::from(hint_tag(psk, nonce).ct_eq(tag)))
            .ok_or(SessionError::Authentication)?;
        let mut noise = build_with(entropy, false, PROLOGUE, Some(psk))?;
        exact(noise.read_message(message, &mut hint)?, HINT_LEN)?;
        let mut response = [0; SECOND_LEN];
        exact(noise.write_message(&[], &mut response)?, SECOND_LEN)?;
        Ok((
            Self {
                noise,
                local,
                psk: Some(*psk),
            },
            response,
        ))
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
        let next = self.psk.map(|psk| next_psk(&psk, &hash));
        Ok(PendingResponder {
            noise,
            hash,
            local: self.local,
            peer,
            next,
            used: self.psk,
        })
    }
}

/// The initiator is authenticated; the caller decides whether to admit it.
pub struct PendingResponder {
    noise: TransportState,
    hash: [u8; HASH_LEN],
    local: PeerId,
    peer: PeerId,
    next: Option<Psk>,
    used: Option<Psk>,
}

impl PendingResponder {
    /// The secret for the next session with this peer, when one was used.
    pub fn next_psk(&self) -> Option<Psk> {
        self.next
    }

    /// The secret the session runs under, when there is one.
    pub fn used_psk(&self) -> Option<Psk> {
        self.used
    }

    /// Whether the session runs under a shared secret.
    pub fn uses_psk(&self) -> bool {
        self.next.is_some()
    }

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
