//! The announcement (IM-Radio: updates over the air): a device that holds a newer image
//! publishes 39 octets on the topic of its kind of device, so that devices of that kind know
//! whom to ask. It is only a hint. Anybody may publish one; it names nothing that is trusted,
//! and what the asker then fetches is checked as always (`Client`), so a false hint costs one
//! request and nothing else.

use crate::Policy;
use alloc::{format, vec::Vec};
use sha2::{Digest, Sha256};

pub const LEN: usize = 4 + 1 + 2 + 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Announcement {
    pub version: u32,
    pub target: u8,
    /// 0 for every board of the target.
    pub board: u16,
    /// The package: the hash of the whole signed manifest (`fetch::package_id`), which the asker
    /// names in every request.
    pub image: [u8; 32],
}

/// The topic of a kind of device, the same 16 octets as `im_app::TopicId::from_name` of
/// `indiemesh/update/<target>`, so that radio relays need no other crate for it.
pub fn topic(target: u8) -> [u8; 16] {
    let mut hash = Sha256::new();
    hash.update(b"IndieMesh/IM-0051/v1/topic-id:");
    hash.update(format!("indiemesh/update/{target}").as_bytes());
    let mut id = [0u8; 16];
    id.copy_from_slice(&hash.finalize()[..16]);
    id
}

impl Announcement {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(LEN);
        out.extend_from_slice(&self.version.to_be_bytes());
        out.push(self.target);
        out.extend_from_slice(&self.board.to_be_bytes());
        out.extend_from_slice(&self.image);
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != LEN {
            return None;
        }
        Some(Self {
            version: u32::from_be_bytes(bytes[..4].try_into().ok()?),
            target: bytes[4],
            board: u16::from_be_bytes(bytes[5..7].try_into().ok()?),
            image: bytes[7..].try_into().ok()?,
        })
    }

    /// Worth asking for: this kind of device, this board (or any), and newer than what runs and
    /// than the floor.
    pub fn worth_asking(&self, policy: &Policy<'_>) -> bool {
        self.target == policy.target
            && (self.board == 0 || self.board == policy.board)
            && self.version > policy.version
            && self.version >= policy.min_version
    }
}
