//! Multi-hop routing (IM-Routing: routing): signed destination announcements, a
//! loop-free route table and bounded forwarding. The crate does no I/O and
//! reads no clock; callers pass the time and move frames.

#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

pub mod directory;
pub mod router;
pub mod table;
pub mod wire;

#[cfg(any(test, feature = "sim"))]
pub mod sim;

pub use router::{Output, Router, RouterConfig, SendError};
pub use table::{NeighbourId, RouteTable};
pub use wire::{Announcement, DestId, ServiceRecord, TopicMessage};
