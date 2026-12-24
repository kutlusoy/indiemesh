//! Open handshake over datagrams (IM-Links: open handshake sections 4 to 6).
//!
//! Message 1 is answered by a stateless Retry (see `cookie`) before any state
//! exists. The identity proofs are the first stateless records (nonce 0).

use super::{build_with, hint_tag, FIRST_PSK_LEN, HINT_LEN};
use super::{handshake_hash, same_identity, PROOF_LEN, PROOF_RECORD_LEN};
use super::{FIRST_LEN, INITIATOR_ROLE, RESPONDER_ROLE, SECOND_LEN, THIRD_LEN};
use crate::datagram::{discardable, Flight, Session};
use crate::{exact, EntropySource, Profile, SessionError};
use crate::{next_psk, Psk};
use alloc::vec::Vec;
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN, SIGNATURE_LEN};
use snow::{HandshakeState, StatelessTransportState};

const HASH_LEN: usize = 32;
const INPUT_MAX: usize = 96;

/// Which datagram session layer the handshake opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Datagram,
    Fragmented,
    Reliable,
}

impl Mode {
    fn profile(self) -> Profile {
        match self {
            Self::Datagram => Profile::Datagram,
            Self::Fragmented => Profile::Fragmented,
            Self::Reliable => Profile::Reliable,
        }
    }

    fn prologue(self) -> &'static [u8] {
        match self {
            Self::Datagram => b"IndieMesh/IM-0036/v1/datagram",
            Self::Fragmented => b"IndieMesh/IM-0036/v1/fragmented",
            Self::Reliable => b"IndieMesh/IM-0036/v1/reliable",
        }
    }

    fn label(self) -> &'static [u8] {
        match self {
            Self::Datagram => b"IndieMesh/IM-0036/v1/datagram/channel-binding:",
            Self::Fragmented => b"IndieMesh/IM-0036/v1/fragmented/channel-binding:",
            Self::Reliable => b"IndieMesh/IM-0036/v1/reliable/channel-binding:",
        }
    }
}

fn proof_input(mode: Mode, role: u8, hash: &[u8; HASH_LEN]) -> ([u8; INPUT_MAX], usize) {
    let label = mode.label();
    let mut input = [0; INPUT_MAX];
    input[..label.len()].copy_from_slice(label);
    input[label.len()] = role;
    input[label.len() + 1..label.len() + 1 + HASH_LEN].copy_from_slice(hash);
    (input, label.len() + 1 + HASH_LEN)
}

fn seal_proof(
    noise: &StatelessTransportState,
    local: &IdentityKey,
    mode: Mode,
    role: u8,
    hash: &[u8; HASH_LEN],
) -> Result<[u8; PROOF_RECORD_LEN], SessionError> {
    let identity = local.peer_id().map_err(|_| SessionError::Authentication)?;
    let (input, n) = proof_input(mode, role, hash);
    let mut plain = [0; PROOF_LEN];
    plain[..PEER_ID_LEN].copy_from_slice(identity.as_bytes());
    plain[PEER_ID_LEN..].copy_from_slice(&local.sign(&input[..n]));
    let mut record = [0; PROOF_RECORD_LEN];
    exact(
        noise.write_message(0, &plain, &mut record)?,
        PROOF_RECORD_LEN,
    )?;
    Ok(record)
}

enum Reject {
    Discard(SessionError),
    Fatal(SessionError),
}

impl Reject {
    fn into_flight<T, S>(self, state: S) -> Flight<T, S> {
        match self {
            Self::Discard(error) => Flight::Discard(state, error),
            Self::Fatal(error) => Flight::Fatal(error),
        }
    }
}

/// Decryption failures leave the state untouched and can be discarded; a
/// record that decrypts but carries a bad identity or signature is fatal.
fn open_proof(
    noise: &StatelessTransportState,
    local: PeerId,
    mode: Mode,
    role: u8,
    hash: &[u8; HASH_LEN],
    record: &[u8],
) -> Result<PeerId, Reject> {
    if record.len() != PROOF_RECORD_LEN {
        return Err(Reject::Discard(SessionError::InvalidLength));
    }
    let mut plain = [0; PROOF_LEN];
    match noise.read_message(0, record, &mut plain) {
        Ok(PROOF_LEN) => {}
        Ok(_) => return Err(Reject::Fatal(SessionError::InvalidLength)),
        Err(error) if discardable(&error) => return Err(Reject::Discard(error.into())),
        Err(error) => return Err(Reject::Fatal(error.into())),
    }
    let peer = PeerId::decode(&plain[..PEER_ID_LEN])
        .map_err(|_| Reject::Fatal(SessionError::Authentication))?;
    if peer == local {
        return Err(Reject::Fatal(SessionError::SameIdentity));
    }
    let signature: [u8; SIGNATURE_LEN] = plain[PEER_ID_LEN..]
        .try_into()
        .map_err(|_| Reject::Fatal(SessionError::InvalidLength))?;
    let (input, n) = proof_input(mode, role, hash);
    peer.verify(&input[..n], &signature)
        .map_err(|_| Reject::Fatal(SessionError::Authentication))?;
    Ok(peer)
}

pub struct Initiator {
    noise: HandshakeState,
    local: PeerId,
    expected: Option<PeerId>,
    mode: Mode,
    first: Vec<u8>,
    psk: Option<Psk>,
}

impl Initiator {
    pub fn start(
        local: &IdentityKey,
        expected: Option<PeerId>,
        mode: Mode,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        let mut noise = super::build(entropy, true, mode.prologue())?;
        let mut first = [0; FIRST_LEN];
        exact(noise.write_message(&[], &mut first)?, FIRST_LEN)?;
        Ok((
            Self {
                noise,
                local,
                expected,
                mode,
                first: first.to_vec(),
                psk: None,
            },
            first,
        ))
    }

    /// Like `start`, under a secret shared with the responder: the first
    /// message names the secret with a nonce and a tag (see the stream handshake).
    pub fn start_psk(
        local: &IdentityKey,
        expected: Option<PeerId>,
        mode: Mode,
        psk: Psk,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_PSK_LEN]), SessionError> {
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        let mut noise = build_with(entropy, true, mode.prologue(), Some(&psk))?;
        let mut hint = [0; HINT_LEN];
        entropy(&mut hint[..HINT_LEN / 2]).map_err(|_| SessionError::Noise)?;
        let tag = hint_tag(&psk, &hint[..HINT_LEN / 2]);
        hint[HINT_LEN / 2..].copy_from_slice(&tag);
        let mut first = [0; FIRST_PSK_LEN];
        exact(noise.write_message(&hint, &mut first)?, FIRST_PSK_LEN)?;
        Ok((
            Self {
                noise,
                local,
                expected,
                mode,
                first: first.to_vec(),
                psk: Some(psk),
            },
            first,
        ))
    }

    /// The first message again, preceded by the cookie of a Retry.
    pub fn with_cookie(&self, prefix: &[u8; super::cookie::PREFIX_LEN]) -> Vec<u8> {
        let mut packet = Vec::with_capacity(super::cookie::PREFIX_LEN + self.first.len());
        packet.extend_from_slice(prefix);
        packet.extend_from_slice(&self.first);
        packet
    }

    /// Returns message 3 and the initiator proof record, to be sent as two datagrams.
    #[allow(clippy::type_complexity)]
    pub fn receive_flight(
        mut self,
        local: &IdentityKey,
        message: &[u8],
    ) -> Flight<(AwaitProof, [u8; THIRD_LEN], [u8; PROOF_RECORD_LEN]), Self> {
        if message.len() != SECOND_LEN {
            return Flight::Discard(self, SessionError::InvalidLength);
        }
        if let Err(error) = same_identity(local, self.local) {
            return Flight::Fatal(error);
        }
        match self.noise.read_message(message, &mut []) {
            Ok(0) => {}
            Ok(_) => return Flight::Fatal(SessionError::InvalidLength),
            Err(error) if discardable(&error) => return Flight::Discard(self, error.into()),
            Err(error) => return Flight::Fatal(error.into()),
        }
        let mut third = [0; THIRD_LEN];
        match self.noise.write_message(&[], &mut third) {
            Ok(THIRD_LEN) => {}
            Ok(_) => return Flight::Fatal(SessionError::InvalidLength),
            Err(error) => return Flight::Fatal(error.into()),
        }
        let hash = match handshake_hash(&self.noise) {
            Ok(hash) => hash,
            Err(error) => return Flight::Fatal(error),
        };
        let noise = match self.noise.into_stateless_transport_mode() {
            Ok(noise) => noise,
            Err(error) => return Flight::Fatal(error.into()),
        };
        match seal_proof(&noise, local, self.mode, INITIATOR_ROLE, &hash) {
            Ok(record) => Flight::Accepted((
                AwaitProof {
                    noise,
                    hash,
                    local: self.local,
                    expected: self.expected,
                    mode: self.mode,
                    psk: self.psk,
                },
                third,
                record,
            )),
            Err(error) => Flight::Fatal(error),
        }
    }
}

pub struct AwaitProof {
    noise: StatelessTransportState,
    hash: [u8; HASH_LEN],
    local: PeerId,
    expected: Option<PeerId>,
    mode: Mode,
    psk: Option<Psk>,
}

impl AwaitProof {
    /// The secret for the next session, when this one runs under a secret.
    pub fn next_psk(&self) -> Option<Psk> {
        self.psk.map(|psk| next_psk(&psk, &self.hash))
    }

    /// The caller applies its admission policy to `Session::peer`.
    pub fn finish_flight(self, record: &[u8]) -> Flight<Session, Self> {
        let peer = match open_proof(
            &self.noise,
            self.local,
            self.mode,
            RESPONDER_ROLE,
            &self.hash,
            record,
        ) {
            Ok(peer) => peer,
            Err(reject) => return reject.into_flight(self),
        };
        if self.expected.is_some_and(|expected| expected != peer) {
            return Flight::Fatal(SessionError::Authentication);
        }
        Flight::Accepted(Session::new(self.noise, peer, self.mode.profile()))
    }
}

pub struct Responder {
    noise: HandshakeState,
    local: PeerId,
    mode: Mode,
    psk: Option<Psk>,
}

impl Responder {
    /// `message` must come from an address whose cookie was verified.
    pub fn accept(
        local: &IdentityKey,
        mode: Mode,
        entropy: EntropySource,
        message: &[u8],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        exact(message.len(), FIRST_LEN)?;
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        let mut noise = super::build(entropy, false, mode.prologue())?;
        exact(noise.read_message(message, &mut [])?, 0)?;
        let mut response = [0; SECOND_LEN];
        let written = noise.write_message(&[], &mut response).map_err(|error| {
            if matches!(error, snow::Error::Dh) {
                SessionError::InvalidPeerPacket
            } else {
                error.into()
            }
        })?;
        exact(written, SECOND_LEN)?;
        Ok((
            Self {
                noise,
                local,
                mode,
                psk: None,
            },
            response,
        ))
    }

    /// Answers a first message of the secret suite: the secret it names is
    /// found among `secrets`, a message that names none is refused.
    pub fn accept_psk(
        local: &IdentityKey,
        mode: Mode,
        entropy: EntropySource,
        message: &[u8],
        secrets: &[Psk],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        use subtle::ConstantTimeEq;
        exact(message.len(), FIRST_PSK_LEN)?;
        let local = local.peer_id().map_err(|_| SessionError::Authentication)?;
        let mut hint = [0; HINT_LEN];
        let mut probe = build_with(entropy, false, mode.prologue(), Some(&[0; 32]))?;
        exact(probe.read_message(message, &mut hint)?, HINT_LEN)?;
        let (nonce, tag) = hint.split_at(HINT_LEN / 2);
        let psk = secrets
            .iter()
            .find(|psk| bool::from(hint_tag(psk, nonce).ct_eq(tag)))
            .ok_or(SessionError::Authentication)?;
        let mut noise = build_with(entropy, false, mode.prologue(), Some(psk))?;
        exact(noise.read_message(message, &mut hint)?, HINT_LEN)?;
        let mut response = [0; SECOND_LEN];
        let written = noise.write_message(&[], &mut response).map_err(|error| {
            if matches!(error, snow::Error::Dh) {
                SessionError::InvalidPeerPacket
            } else {
                error.into()
            }
        })?;
        exact(written, SECOND_LEN)?;
        Ok((
            Self {
                noise,
                local,
                mode,
                psk: Some(*psk),
            },
            response,
        ))
    }

    pub fn receive_flight(mut self, message: &[u8]) -> Flight<AwaitInitiatorProof, Self> {
        if message.len() != THIRD_LEN {
            return Flight::Discard(self, SessionError::InvalidLength);
        }
        match self.noise.read_message(message, &mut []) {
            Ok(0) => {}
            Ok(_) => return Flight::Fatal(SessionError::InvalidLength),
            Err(error) if discardable(&error) => return Flight::Discard(self, error.into()),
            Err(error) => return Flight::Fatal(error.into()),
        }
        let hash = match handshake_hash(&self.noise) {
            Ok(hash) => hash,
            Err(error) => return Flight::Fatal(error),
        };
        match self.noise.into_stateless_transport_mode() {
            Ok(noise) => Flight::Accepted(AwaitInitiatorProof {
                noise,
                hash,
                local: self.local,
                mode: self.mode,
                psk: self.psk,
            }),
            Err(error) => Flight::Fatal(error.into()),
        }
    }
}

pub struct AwaitInitiatorProof {
    noise: StatelessTransportState,
    hash: [u8; HASH_LEN],
    local: PeerId,
    mode: Mode,
    psk: Option<Psk>,
}

impl AwaitInitiatorProof {
    /// Verifies the initiator proof. No signature is produced yet.
    pub fn receive_flight(self, record: &[u8]) -> Flight<PendingResponder, Self> {
        match open_proof(
            &self.noise,
            self.local,
            self.mode,
            INITIATOR_ROLE,
            &self.hash,
            record,
        ) {
            Ok(peer) => Flight::Accepted(PendingResponder {
                noise: self.noise,
                hash: self.hash,
                local: self.local,
                mode: self.mode,
                peer,
                psk: self.psk,
            }),
            Err(reject) => reject.into_flight(self),
        }
    }
}

/// The initiator is authenticated; the caller decides whether to admit it.
pub struct PendingResponder {
    noise: StatelessTransportState,
    hash: [u8; HASH_LEN],
    local: PeerId,
    mode: Mode,
    peer: PeerId,
    psk: Option<Psk>,
}

impl PendingResponder {
    /// The secret the session runs under, when there is one.
    pub fn used_psk(&self) -> Option<Psk> {
        self.psk
    }

    /// The secret for the next session, when this one runs under a secret.
    pub fn next_psk(&self) -> Option<Psk> {
        self.psk.map(|psk| next_psk(&psk, &self.hash))
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }

    /// Signs the responder proof. `local` must be the identity passed to `accept`.
    pub fn admit(
        self,
        local: &IdentityKey,
    ) -> Result<(Session, [u8; PROOF_RECORD_LEN]), SessionError> {
        same_identity(local, self.local)?;
        let record = seal_proof(&self.noise, local, self.mode, RESPONDER_ROLE, &self.hash)?;
        Ok((
            Session::new(self.noise, self.peer, self.mode.profile()),
            record,
        ))
    }
}

#[cfg(test)]
pub(crate) mod tests;
