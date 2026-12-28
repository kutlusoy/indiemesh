//! Application interface of an IndieMesh node (IM-Applications: interface).
//!
//! First slice: an in-process node over direct open-profile TCP links, with
//! the channel layer (streams, messages, datagrams, credit flow control).

pub mod book;
pub mod bridge;
pub mod chat;
pub mod easy;
pub mod file;
mod frame;
pub mod gateway;
mod link;
pub mod lrip;
pub mod mail;
pub mod names;
mod node;
pub mod radio;
pub mod request;
pub mod room;
mod routed;
mod served;
pub mod socks;
#[cfg(test)]
mod vectors;
pub mod who;

/// Entries in one service record (IM-Applications: programs).
pub(crate) const MAX_SERVICE_ENTRIES: usize = im_route::wire::MAX_SERVICES;

pub use frame::{FrameError, MAX_BODY};
pub use im_route::{router::RouterConfig, wire::DestId};
pub use node::{ChannelId, Config, Error, Event, LinkKind, Node, Provider, TopicMessage};

use sha2::{Digest, Sha256};

pub const SERVICE_LEN: usize = 16;

/// Sixteen octet service identifier, derived from a readable name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ServiceId([u8; SERVICE_LEN]);

impl ServiceId {
    pub fn from_name(name: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"IndieMesh/IM-0037/v1/service:");
        hash.update(name.as_bytes());
        let mut id = [0; SERVICE_LEN];
        id.copy_from_slice(&hash.finalize()[..SERVICE_LEN]);
        Self(id)
    }

    pub fn from_bytes(bytes: [u8; SERVICE_LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; SERVICE_LEN] {
        &self.0
    }
}

/// Sixteen octet topic identifier, derived from a readable name.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct TopicId([u8; SERVICE_LEN]);

impl TopicId {
    pub fn from_name(name: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"IndieMesh/IM-0051/v1/topic-id:");
        hash.update(name.as_bytes());
        let mut id = [0; SERVICE_LEN];
        id.copy_from_slice(&hash.finalize()[..SERVICE_LEN]);
        Self(id)
    }

    pub fn from_bytes(bytes: [u8; SERVICE_LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; SERVICE_LEN] {
        &self.0
    }
}

/// How a channel delivers data.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum Mode {
    /// Reliable bounded messages; boundaries are preserved.
    Message,
    /// Reliable ordered bytes.
    Stream,
}

impl Mode {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::Message => 1,
            Self::Stream => 2,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Message),
            2 => Some(Self::Stream),
            _ => None,
        }
    }
}

/// Why a channel request was refused.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    NoService,
    Busy,
    Refused,
}

impl Reason {
    pub(crate) fn code(self) -> u8 {
        match self {
            Self::NoService => 1,
            Self::Busy => 2,
            Self::Refused => 3,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::NoService),
            2 => Some(Self::Busy),
            3 => Some(Self::Refused),
            _ => None,
        }
    }
}

/// Entry point for the fuzz target of the frame decoder.
#[doc(hidden)]
pub fn fuzz_frame(bytes: &[u8]) {
    let _ = frame::decode(bytes);
}
