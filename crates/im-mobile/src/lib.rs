//! The thin native layer of the mobile apps: the simple mode of
//! `im-simple`/`im-desktop` as a C ABI (IM-Clients: android). No logic of its own.

use im_core::identity::{IdentityError, IdentityKey, PEER_ID_LEN};

pub fn peer_id(seed: &[u8; 32]) -> Result<[u8; PEER_ID_LEN], IdentityError> {
    Ok(*IdentityKey::from_seed(seed)?.peer_id()?.as_bytes())
}

#[cfg(feature = "ffi")]
#[allow(unsafe_code)]
mod ffi;
pub mod simple;
