//! Stateless address validation for the open datagram handshake (links/open-handshake section 6).

use crate::{EntropyError, EntropySource};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

pub const COOKIE_LEN: usize = 16;
pub const BUCKET_LEN: usize = 4;
/// Bucket plus cookie, prepended to the first handshake message by the initiator.
pub const PREFIX_LEN: usize = BUCKET_LEN + COOKIE_LEN;
const RETRY_TAG: u8 = 1;
pub const RETRY_LEN: usize = 1 + PREFIX_LEN;
pub const BUCKET_MS: u64 = 60_000;
const LABEL: &[u8] = b"IndieMesh/IM-0036/v1/cookie:";
const BLOCK: usize = 64;

fn hmac(key: &[u8; 32], parts: &[&[u8]]) -> [u8; 32] {
    let mut inner_pad = [0x36; BLOCK];
    let mut outer_pad = [0x5c; BLOCK];
    for (i, byte) in key.iter().enumerate() {
        inner_pad[i] ^= byte;
        outer_pad[i] ^= byte;
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    for part in parts {
        inner.update(part);
    }
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// Issues and checks retry cookies without per-source state. The cookie binds
/// the source address bytes chosen by the caller and a one-minute time bucket;
/// a cookie is valid for the current and the previous bucket.
pub struct CookieGate {
    secret: Zeroizing<[u8; 32]>,
}

impl CookieGate {
    pub fn new(secret: [u8; 32]) -> Self {
        Self {
            secret: Zeroizing::new(secret),
        }
    }

    pub fn from_entropy(entropy: EntropySource) -> Result<Self, EntropyError> {
        let mut secret = [0; 32];
        entropy(&mut secret)?;
        Ok(Self::new(secret))
    }

    fn cookie(&self, address: &[u8], bucket: u32) -> [u8; COOKIE_LEN] {
        let length = (address.len() as u64).to_be_bytes();
        let mac = hmac(
            &self.secret,
            &[LABEL, &bucket.to_be_bytes(), &length, address],
        );
        let mut cookie = [0; COOKIE_LEN];
        cookie.copy_from_slice(&mac[..COOKIE_LEN]);
        cookie
    }

    fn bucket(now_ms: u64) -> u32 {
        (now_ms / BUCKET_MS) as u32
    }

    /// The Retry reply. It is never longer than the smallest first message.
    pub fn retry(&self, address: &[u8], now_ms: u64) -> [u8; RETRY_LEN] {
        let bucket = Self::bucket(now_ms);
        let mut packet = [0; RETRY_LEN];
        packet[0] = RETRY_TAG;
        packet[1..1 + BUCKET_LEN].copy_from_slice(&bucket.to_be_bytes());
        packet[1 + BUCKET_LEN..].copy_from_slice(&self.cookie(address, bucket));
        packet
    }

    pub fn verify(&self, address: &[u8], now_ms: u64, prefix: &[u8]) -> bool {
        if prefix.len() != PREFIX_LEN {
            return false;
        }
        let mut bytes = [0; BUCKET_LEN];
        bytes.copy_from_slice(&prefix[..BUCKET_LEN]);
        let bucket = u32::from_be_bytes(bytes);
        let current = Self::bucket(now_ms);
        if bucket != current && bucket != current.wrapping_sub(1) {
            return false;
        }
        bool::from(self.cookie(address, bucket)[..].ct_eq(&prefix[BUCKET_LEN..]))
    }
}

/// The prefix carried by a Retry packet, if the packet is one.
pub fn parse_retry(packet: &[u8]) -> Option<[u8; PREFIX_LEN]> {
    if packet.len() != RETRY_LEN || packet[0] != RETRY_TAG {
        return None;
    }
    let mut prefix = [0; PREFIX_LEN];
    prefix.copy_from_slice(&packet[1..]);
    Some(prefix)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate() -> CookieGate {
        CookieGate::new([9; 32])
    }

    #[test]
    fn hmac_matches_rfc_4231_case_1() {
        // RFC 4231 case 1 with the 20-byte key zero extended, which HMAC treats as identical.
        let mut key = [0; 32];
        key[..20].fill(0x0b);
        let mac = hmac(&key, &[b"Hi There"]);
        let expected = [
            0xb0, 0x34, 0x4c, 0x61, 0xd8, 0xdb, 0x38, 0x53, 0x5c, 0xa8, 0xaf, 0xce, 0xaf, 0x0b,
            0xf1, 0x2b, 0x88, 0x1d, 0xc2, 0x00, 0xc9, 0x83, 0x3d, 0xa7, 0x26, 0xe9, 0x37, 0x6c,
            0x2e, 0x32, 0xcf, 0xf7,
        ];
        assert_eq!(mac, expected);
    }

    #[test]
    fn retry_is_never_longer_than_the_first_message() {
        const { assert!(RETRY_LEN <= crate::FIRST_LEN) };
    }

    #[test]
    fn cookie_verifies_for_the_same_address_and_recent_buckets() {
        let gate = gate();
        let now = 10 * BUCKET_MS + 5;
        let retry = gate.retry(b"192.0.2.1:7", now);
        let prefix = parse_retry(&retry).unwrap();
        assert!(gate.verify(b"192.0.2.1:7", now, &prefix));
        assert!(gate.verify(b"192.0.2.1:7", now + BUCKET_MS, &prefix));
        assert!(!gate.verify(b"192.0.2.1:7", now + 2 * BUCKET_MS, &prefix));
    }

    #[test]
    fn cookie_is_bound_to_address_secret_and_content() {
        let now = 3 * BUCKET_MS;
        let prefix = parse_retry(&gate().retry(b"a", now)).unwrap();
        assert!(!gate().verify(b"b", now, &prefix));
        assert!(!CookieGate::new([8; 32]).verify(b"a", now, &prefix));
        let mut forged = prefix;
        forged[PREFIX_LEN - 1] ^= 1;
        assert!(!gate().verify(b"a", now, &forged));
        let mut other_bucket = prefix;
        other_bucket[BUCKET_LEN - 1] ^= 1;
        assert!(!gate().verify(b"a", now, &other_bucket));
        assert!(!gate().verify(b"a", now, &prefix[..PREFIX_LEN - 1]));
    }

    #[test]
    fn future_bucket_is_rejected() {
        let gate = gate();
        let prefix = parse_retry(&gate.retry(b"a", 9 * BUCKET_MS)).unwrap();
        assert!(!gate.verify(b"a", 7 * BUCKET_MS, &prefix));
    }

    #[test]
    fn only_exact_retries_are_parsed() {
        let retry = gate().retry(b"a", 0);
        assert!(parse_retry(&retry).is_some());
        assert!(parse_retry(&retry[..RETRY_LEN - 1]).is_none());
        let mut wrong = retry;
        wrong[0] = 2;
        assert!(parse_retry(&wrong).is_none());
    }
}
