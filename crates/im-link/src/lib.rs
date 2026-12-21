#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "tcp")]
extern crate std;
#[cfg(feature = "tcp")]
pub mod tcp;
