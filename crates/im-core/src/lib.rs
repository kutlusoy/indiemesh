#![no_std]
#![forbid(unsafe_code)]

pub mod address;
pub mod identity;
pub mod mac;
pub mod replay;
pub mod trust;

/// The largest plaintext or record body the sessions carry.
pub const MAX_PAYLOAD_LEN: usize = 4096;
