#![no_std]
#![forbid(unsafe_code)]

pub mod agreement;
pub mod identity;

pub use rand_core::TryCryptoRng;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidLength,
    InvalidIdentity,
    InvalidContext,
    InvalidSignature,
    InvalidKey,
    Entropy,
    Signing,
}
