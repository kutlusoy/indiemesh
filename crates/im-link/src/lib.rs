#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "admission")]
extern crate std;
#[cfg(any(feature = "tcp-transport", feature = "udp"))]
pub mod rules;
#[cfg(any(feature = "tcp-transport", feature = "udp"))]
pub use rules::PskRules;

#[cfg(feature = "tcp-transport")]
pub mod tcp;

#[cfg(feature = "udp")]
pub mod udp;

#[cfg(feature = "admission")]
pub mod admission;
