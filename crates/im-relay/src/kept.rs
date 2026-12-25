//! The signed manifest of the image that runs, kept in flash by the update that brought it. With
//! the manifest and the image in its own slot a board can serve the image to its neighbours
//! (`update::Sink::kept`); the hash list is computed from the slot when asked for.

use alloc::vec::Vec;
use sha2::{Digest, Sha256};

/// A whole record: magic, length, the manifest (at most 277 octets), a check, padded to 4 octets.
pub const LEN: usize = 292;
const MAGIC: [u8; 4] = *b"IMM1";

pub fn encode(manifest: &[u8]) -> Option<[u8; LEN]> {
    if manifest.is_empty() || manifest.len() > LEN - 10 {
        return None;
    }
    let mut out = [0xFFu8; LEN];
    out[..4].copy_from_slice(&MAGIC);
    out[4..6].copy_from_slice(&(manifest.len() as u16).to_be_bytes());
    out[6..6 + manifest.len()].copy_from_slice(manifest);
    let end = 6 + manifest.len();
    let check = Sha256::digest(&out[..end]);
    out[end..end + 4].copy_from_slice(&check[..4]);
    Some(out)
}

pub fn decode(raw: &[u8]) -> Option<Vec<u8>> {
    if raw.len() != LEN || raw[..4] != MAGIC {
        return None;
    }
    let len = usize::from(u16::from_be_bytes([raw[4], raw[5]]));
    let end = 6usize.checked_add(len)?;
    if len == 0 || end + 4 > LEN || Sha256::digest(&raw[..end])[..4] != raw[end..end + 4] {
        return None;
    }
    Some(raw[6..end].to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_survives_the_flash_and_damage_is_noticed() {
        let manifest: Vec<u8> = (0..277u32).map(|i| i as u8).collect();
        let raw = encode(&manifest).unwrap();
        assert_eq!(decode(&raw), Some(manifest.clone()));
        let mut bad = raw;
        bad[100] ^= 1;
        assert_eq!(decode(&bad), None);
        assert_eq!(decode(&[0xFF; LEN]), None);
        assert!(encode(&[]).is_none());
        assert!(encode(&[0; 283]).is_none());
    }
}
