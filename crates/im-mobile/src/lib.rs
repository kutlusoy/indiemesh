#![cfg_attr(not(feature = "host"), no_std)]
#![deny(unsafe_code)]

use im_core::identity::{IdentityError, IdentityKey, PEER_ID_LEN};

pub fn peer_id(seed: &[u8; 32]) -> Result<[u8; PEER_ID_LEN], IdentityError> {
    Ok(*IdentityKey::from_seed(seed)?.peer_id()?.as_bytes())
}

#[cfg(feature = "ffi")]
#[allow(unsafe_code)]
mod ffi;
#[cfg(feature = "host")]
pub mod host;
#[cfg(feature = "host")]
pub mod policy;
#[cfg(feature = "host")]
pub mod quality;
#[cfg(feature = "simple")]
pub mod simple;
#[cfg(feature = "host")]
pub mod supervisor;
#[cfg(feature = "host")]
pub mod tcp;
