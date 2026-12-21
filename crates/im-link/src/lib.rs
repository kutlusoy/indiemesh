#![no_std]
#![forbid(unsafe_code)]

#[cfg(any(feature = "tcp", feature = "udp"))]
extern crate std;
#[cfg(feature = "tcp")]
pub mod tcp;

#[cfg(feature = "udp")]
pub mod udp;
