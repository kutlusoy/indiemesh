#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod datagram;
pub mod fragment;
pub mod open;
pub mod sealed;

use alloc::boxed::Box;
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN, SIGNATURE_LEN};
use snow::{
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
    Builder, HandshakeState, TransportState,
};
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

const SUITE: &str = "Noise_XX_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"IndieMesh/IM-0005/v1";
const STATIC_LABEL: &[u8] = b"IndieMesh/IM-0005/v1/static-key:";
const KEY_LEN: usize = 32;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Profile {
    Ordered,
    Datagram,
    Fragmented,
    Reliable,
}

impl Profile {
    fn prologue(self) -> &'static [u8; PROLOGUE.len()] {
        match self {
            Self::Ordered => b"IndieMesh/IM-0005/v1",
            Self::Datagram => b"IndieMesh/IM-0009/v1",
            Self::Fragmented => b"IndieMesh/IM-0010/v1",
            Self::Reliable => b"IndieMesh/IM-0011/v1",
        }
    }

    fn static_label(self) -> &'static [u8; STATIC_LABEL.len()] {
        match self {
            Self::Ordered => b"IndieMesh/IM-0005/v1/static-key:",
            Self::Datagram => b"IndieMesh/IM-0009/v1/static-key:",
            Self::Fragmented => b"IndieMesh/IM-0010/v1/static-key:",
            Self::Reliable => b"IndieMesh/IM-0011/v1/static-key:",
        }
    }
}
pub const FIRST_LEN: usize = 32;
pub const SECOND_LEN: usize = 160;
pub const THIRD_LEN: usize = 128;
pub const CONFIRM_LEN: usize = 16;
pub const TAG_LEN: usize = 16;
pub const MAX_PLAINTEXT: usize = im_core::MAX_PAYLOAD_LEN - TAG_LEN;
pub const MAX_ORDERED_RECORDS: u64 = 1 << 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntropyError;

/// Trusted platform CSPRNG. It must fill the entire buffer or return an error.
pub type EntropySource = fn(&mut [u8]) -> Result<(), EntropyError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionError {
    InvalidLength,
    BufferTooSmall,
    Authentication,
    Noise,
    Closed,
    SameIdentity,
    SequenceExhausted,
    InvalidPeerPacket,
}

impl From<snow::Error> for SessionError {
    fn from(_: snow::Error) -> Self {
        Self::Noise
    }
}

struct PlatformRandom(EntropySource);

impl Random for PlatformRandom {
    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), snow::Error> {
        (self.0)(out).map_err(|_| snow::Error::Rng)
    }
}

struct CheckedDh(Box<dyn Dh>);

impl Dh for CheckedDh {
    fn name(&self) -> &'static str {
        self.0.name()
    }
    fn pub_len(&self) -> usize {
        self.0.pub_len()
    }
    fn priv_len(&self) -> usize {
        self.0.priv_len()
    }
    fn set(&mut self, key: &[u8]) {
        self.0.set(key);
    }
    fn generate(&mut self, rng: &mut dyn Random) -> Result<(), snow::Error> {
        self.0.generate(rng)
    }
    fn pubkey(&self) -> &[u8] {
        self.0.pubkey()
    }
    fn privkey(&self) -> &[u8] {
        self.0.privkey()
    }
    fn dh(&self, public: &[u8], out: &mut [u8]) -> Result<(), snow::Error> {
        self.0.dh(public, out)?;
        if bool::from(out[..KEY_LEN].ct_eq(&[0; KEY_LEN])) {
            return Err(snow::Error::Dh);
        }
        Ok(())
    }
}

struct Resolver(EntropySource);

impl CryptoResolver for Resolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(PlatformRandom(self.0)))
    }
    fn resolve_dh(&self, choice: &DHChoice) -> Option<Box<dyn Dh>> {
        if *choice != DHChoice::Curve25519 {
            return None;
        }
        Some(Box::new(CheckedDh(DefaultResolver.resolve_dh(choice)?)))
    }
    fn resolve_hash(&self, choice: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(choice)
    }
    fn resolve_cipher(&self, choice: &CipherChoice) -> Option<Box<dyn Cipher>> {
        DefaultResolver.resolve_cipher(choice)
    }
}

fn proof_input(
    profile: Profile,
    key: &[u8],
) -> Result<[u8; STATIC_LABEL.len() + KEY_LEN], SessionError> {
    if key.len() != KEY_LEN {
        return Err(SessionError::InvalidLength);
    }
    let mut input = [0; STATIC_LABEL.len() + KEY_LEN];
    input[..STATIC_LABEL.len()].copy_from_slice(profile.static_label());
    input[STATIC_LABEL.len()..].copy_from_slice(key);
    Ok(input)
}

fn create_handshake(
    local: &IdentityKey,
    expected: PeerId,
    entropy: EntropySource,
    initiator: bool,
    profile: Profile,
) -> Result<(HandshakeState, [u8; SIGNATURE_LEN]), SessionError> {
    let identity = local.peer_id().map_err(|_| SessionError::Authentication)?;
    if identity == expected {
        return Err(SessionError::SameIdentity);
    }
    let (first, second) = if initiator {
        (identity, expected)
    } else {
        (expected, identity)
    };
    let mut prologue = [0; PROLOGUE.len() + 2 * PEER_ID_LEN];
    prologue[..PROLOGUE.len()].copy_from_slice(profile.prologue());
    prologue[PROLOGUE.len()..PROLOGUE.len() + PEER_ID_LEN].copy_from_slice(first.as_bytes());
    prologue[PROLOGUE.len() + PEER_ID_LEN..].copy_from_slice(second.as_bytes());
    let params = SUITE.parse()?;
    let builder = Builder::with_resolver(params, Box::new(Resolver(entropy)));
    let keys = builder.generate_keypair()?;
    let private = Zeroizing::new(keys.private);
    let proof = local.sign(&proof_input(profile, &keys.public)?);
    let builder = builder.local_private_key(&private)?.prologue(&prologue)?;
    let handshake = if initiator {
        builder.build_initiator()?
    } else {
        builder.build_responder()?
    };
    Ok((handshake, proof))
}

fn verify_peer(
    handshake: &HandshakeState,
    expected: PeerId,
    proof: &[u8; SIGNATURE_LEN],
    profile: Profile,
) -> Result<(), SessionError> {
    let key = handshake
        .get_remote_static()
        .ok_or(SessionError::Authentication)?;
    expected
        .verify(&proof_input(profile, key)?, proof)
        .map_err(|_| SessionError::Authentication)
}

fn exact(actual: usize, expected: usize) -> Result<(), SessionError> {
    if actual == expected {
        Ok(())
    } else {
        Err(SessionError::InvalidLength)
    }
}

pub struct Initiator {
    noise: HandshakeState,
    expected: PeerId,
    proof: [u8; SIGNATURE_LEN],
}

impl Initiator {
    pub fn start(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        let (mut noise, proof) =
            create_handshake(local, expected, entropy, true, Profile::Ordered)?;
        let mut message = [0; FIRST_LEN];
        exact(noise.write_message(&[], &mut message)?, FIRST_LEN)?;
        Ok((
            Self {
                noise,
                expected,
                proof,
            },
            message,
        ))
    }

    pub fn receive(
        mut self,
        message: &[u8],
    ) -> Result<(AwaitConfirmation, [u8; THIRD_LEN]), SessionError> {
        exact(message.len(), SECOND_LEN)?;
        let mut proof = [0; SIGNATURE_LEN];
        exact(self.noise.read_message(message, &mut proof)?, SIGNATURE_LEN)?;
        verify_peer(&self.noise, self.expected, &proof, Profile::Ordered)?;
        let mut response = [0; THIRD_LEN];
        exact(
            self.noise.write_message(&self.proof, &mut response)?,
            THIRD_LEN,
        )?;
        let noise = self.noise.into_transport_mode()?;
        Ok((
            AwaitConfirmation {
                noise,
                peer: self.expected,
            },
            response,
        ))
    }
}

pub struct Responder {
    noise: HandshakeState,
    expected: PeerId,
}

impl Responder {
    pub fn accept(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
        message: &[u8],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        exact(message.len(), FIRST_LEN)?;
        let (mut noise, proof) =
            create_handshake(local, expected, entropy, false, Profile::Ordered)?;
        exact(noise.read_message(message, &mut [])?, 0)?;
        let mut response = [0; SECOND_LEN];
        exact(noise.write_message(&proof, &mut response)?, SECOND_LEN)?;
        Ok((Self { noise, expected }, response))
    }

    pub fn finish(mut self, message: &[u8]) -> Result<(Session, [u8; CONFIRM_LEN]), SessionError> {
        exact(message.len(), THIRD_LEN)?;
        let mut proof = [0; SIGNATURE_LEN];
        exact(self.noise.read_message(message, &mut proof)?, SIGNATURE_LEN)?;
        verify_peer(&self.noise, self.expected, &proof, Profile::Ordered)?;
        let mut noise = self.noise.into_transport_mode()?;
        let mut confirmation = [0; CONFIRM_LEN];
        exact(noise.write_message(&[], &mut confirmation)?, CONFIRM_LEN)?;
        Ok((
            Session {
                noise: Some(noise),
                peer: self.expected,
                sent: 0,
                received: 0,
            },
            confirmation,
        ))
    }
}

pub struct AwaitConfirmation {
    noise: TransportState,
    peer: PeerId,
}

impl AwaitConfirmation {
    pub fn finish(mut self, message: &[u8]) -> Result<Session, SessionError> {
        exact(message.len(), CONFIRM_LEN)?;
        exact(self.noise.read_message(message, &mut [])?, 0)?;
        Ok(Session {
            noise: Some(self.noise),
            peer: self.peer,
            sent: 0,
            received: 0,
        })
    }
}

/// Ordered, reliable transport only. Any record error closes both directions.
pub struct Session {
    noise: Option<TransportState>,
    peer: PeerId,
    sent: u64,
    received: u64,
}

impl Session {
    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn seal(&mut self, plaintext: &[u8], output: &mut [u8]) -> Result<usize, SessionError> {
        let mut noise = self.noise.take().ok_or(SessionError::Closed)?;
        if self.sent >= MAX_ORDERED_RECORDS {
            return Err(SessionError::SequenceExhausted);
        }
        if plaintext.len() > MAX_PLAINTEXT {
            return Err(SessionError::InvalidLength);
        }
        let length = plaintext.len() + TAG_LEN;
        if output.len() < length {
            return Err(SessionError::BufferTooSmall);
        }
        let result = noise
            .write_message(plaintext, &mut output[..length])
            .map_err(SessionError::from)
            .and_then(|n| {
                exact(n, length)?;
                Ok(n)
            });
        match result {
            Ok(n) => {
                self.sent += 1;
                self.noise = Some(noise);
                Ok(n)
            }
            Err(error) => {
                output[..length].zeroize();
                Err(error)
            }
        }
    }

    pub fn open(&mut self, ciphertext: &[u8], output: &mut [u8]) -> Result<usize, SessionError> {
        let mut noise = self.noise.take().ok_or(SessionError::Closed)?;
        if self.received >= MAX_ORDERED_RECORDS {
            return Err(SessionError::SequenceExhausted);
        }
        if ciphertext.len() < TAG_LEN || ciphertext.len() > MAX_PLAINTEXT + TAG_LEN {
            return Err(SessionError::InvalidLength);
        }
        let length = ciphertext.len() - TAG_LEN;
        if output.len() < length {
            return Err(SessionError::BufferTooSmall);
        }
        let result = noise
            .read_message(ciphertext, &mut output[..length])
            .map_err(SessionError::from)
            .and_then(|n| {
                exact(n, length)?;
                Ok(n)
            });
        match result {
            Ok(n) => {
                self.received += 1;
                self.noise = Some(noise);
                Ok(n)
            }
            Err(error) => {
                output[..length].zeroize();
                Err(error)
            }
        }
    }
}

#[cfg(test)]
mod tests;
