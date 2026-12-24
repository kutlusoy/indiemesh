#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod compact;
pub mod datagram;
pub mod fragment;
pub mod open;
pub mod sealed;

use alloc::boxed::Box;
use im_core::identity::PeerId;
use snow::{
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
    TransportState,
};
use subtle::ConstantTimeEq;
use zeroize::Zeroize;

const KEY_LEN: usize = 32;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Profile {
    Datagram,
    Fragmented,
    Reliable,
}

pub const FIRST_LEN: usize = 32;

/// A secret two contacts share. It enters the handshake next to the key
/// exchange, so recorded sessions stay closed to a quantum computer.
pub type Psk = [u8; 32];

const PSK_NEXT: &[u8] = b"IndieMesh/IM-0053/v1/psk-next:";

/// The secret for the next session: one way, so a leaked secret does not
/// open earlier sessions.
pub fn next_psk(psk: &Psk, handshake_hash: &[u8]) -> Psk {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    hash.update(PSK_NEXT);
    hash.update(psk);
    hash.update(handshake_hash);
    hash.finalize().into()
}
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

fn exact(actual: usize, expected: usize) -> Result<(), SessionError> {
    if actual == expected {
        Ok(())
    } else {
        Err(SessionError::InvalidLength)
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
