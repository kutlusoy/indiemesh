#![no_std]
#![forbid(unsafe_code)]

#[cfg(any(feature = "admission", feature = "lifecycle"))]
extern crate std;
#[cfg(feature = "tcp-transport")]
pub mod tcp;

#[cfg(feature = "udp")]
pub mod udp;

#[cfg(feature = "admission")]
pub mod admission;

#[cfg(feature = "lifecycle")]
pub mod lifecycle;
