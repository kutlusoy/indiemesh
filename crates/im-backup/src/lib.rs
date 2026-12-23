//! Portable identity backup and recovery (IM-Identity: backup).
//!
//! Three independent ways to keep the 32 octet identity seed: a recovery code
//! to write down, a password-protected file and a threshold split into shares.
//! The formats are identical on every platform.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod base32;
pub mod code;
pub mod file;
pub mod shares;

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const SEED_LEN: usize = 32;

/// A 32 octet identity seed that is wiped when dropped.
pub type Seed = Zeroizing<[u8; SEED_LEN]>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EntropyError;

/// Trusted platform CSPRNG. It must fill the whole buffer or fail.
pub type Entropy = fn(&mut [u8]) -> Result<(), EntropyError>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidLength,
    InvalidCharacter,
    /// A checksum did not match: a typing or storage error.
    Checksum,
    UnsupportedVersion,
    /// Wrong password or damaged file; the two are indistinguishable.
    Authentication,
    /// Parameters outside the accepted bounds.
    Parameters,
    /// Share set that cannot be combined.
    Shares,
    Entropy,
}

impl From<EntropyError> for Error {
    fn from(_: EntropyError) -> Self {
        Self::Entropy
    }
}

pub(crate) fn checksum<const N: usize>(label: &[u8], body: &[u8]) -> [u8; N] {
    let mut hash = Sha256::new();
    hash.update(label);
    hash.update(body);
    let digest = hash.finalize();
    let mut out = [0; N];
    out.copy_from_slice(&digest[..N]);
    out
}

pub(crate) fn matches(expected: &[u8], actual: &[u8]) -> bool {
    bool::from(expected.ct_eq(actual))
}

#[cfg(test)]
mod tests;
