//! Self-certifying textual addresses (IM-Identity: address).

use crate::identity::{IdentityError, PeerId, PUBLIC_KEY_LEN};
use sha2::{Digest, Sha256};

pub const PAYLOAD_LEN: usize = 32;
pub const CHECKSUM_LEN: usize = 2;
pub const BINARY_LEN: usize = PAYLOAD_LEN + CHECKSUM_LEN + 1;
/// Base32 characters of an address; 35 octets fill 56 characters exactly.
pub const TEXT_LEN: usize = 56;
pub const HOST_SUFFIX: &[u8] = b".indie";
pub const MAX_LABEL_LEN: usize = 63;
pub const VERSION_ED25519: u8 = 1;
const LABEL: &[u8] = b"IndieMesh/IM-0038/v1/address:";
const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressError {
    InvalidLength,
    InvalidCharacter,
    Checksum,
    UnsupportedVersion,
    InvalidKey,
    InvalidHost,
    InvalidService,
}

impl From<IdentityError> for AddressError {
    fn from(_: IdentityError) -> Self {
        Self::InvalidKey
    }
}

/// A version octet and a 32 octet payload. Version 1 carries an Ed25519
/// public key; the key is therefore recoverable from the address itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Address {
    version: u8,
    payload: [u8; PAYLOAD_LEN],
}

fn checksum(version: u8, payload: &[u8; PAYLOAD_LEN]) -> [u8; CHECKSUM_LEN] {
    let mut hash = Sha256::new();
    hash.update(LABEL);
    hash.update([version]);
    hash.update(payload);
    let digest = hash.finalize();
    [digest[0], digest[1]]
}

impl Address {
    pub fn from_peer_id(peer: &PeerId) -> Self {
        Self {
            version: VERSION_ED25519,
            payload: peer.public_key(),
        }
    }

    pub fn version(&self) -> u8 {
        self.version
    }

    pub fn to_peer_id(&self) -> Result<PeerId, AddressError> {
        if self.version != VERSION_ED25519 {
            return Err(AddressError::UnsupportedVersion);
        }
        let key: [u8; PUBLIC_KEY_LEN] = self.payload;
        Ok(PeerId::from_public_key(&key)?)
    }

    /// Canonical lowercase text without suffix.
    pub fn encode(&self) -> [u8; TEXT_LEN] {
        let mut binary = [0; BINARY_LEN];
        binary[..PAYLOAD_LEN].copy_from_slice(&self.payload);
        binary[PAYLOAD_LEN..PAYLOAD_LEN + CHECKSUM_LEN]
            .copy_from_slice(&checksum(self.version, &self.payload));
        binary[BINARY_LEN - 1] = self.version;
        let mut text = [0; TEXT_LEN];
        let mut buffer = 0u16;
        let mut bits = 0;
        let mut at = 0;
        for byte in binary {
            buffer = (buffer << 8) | u16::from(byte);
            bits += 8;
            while bits >= 5 {
                bits -= 5;
                text[at] = ALPHABET[usize::from((buffer >> bits) & 31)];
                at += 1;
            }
        }
        text
    }

    /// Case-insensitive; the text must be exactly 56 characters.
    pub fn decode(text: &[u8]) -> Result<Self, AddressError> {
        if text.len() != TEXT_LEN {
            return Err(AddressError::InvalidLength);
        }
        let mut binary = [0; BINARY_LEN];
        let mut buffer = 0u16;
        let mut bits = 0;
        let mut at = 0;
        for &character in text {
            let value = match character.to_ascii_lowercase() {
                c @ b'a'..=b'z' => c - b'a',
                c @ b'2'..=b'7' => c - b'2' + 26,
                _ => return Err(AddressError::InvalidCharacter),
            };
            buffer = (buffer << 5) | u16::from(value);
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                binary[at] = (buffer >> bits) as u8;
                at += 1;
            }
        }
        let version = binary[BINARY_LEN - 1];
        let mut payload = [0; PAYLOAD_LEN];
        payload.copy_from_slice(&binary[..PAYLOAD_LEN]);
        if binary[PAYLOAD_LEN..PAYLOAD_LEN + CHECKSUM_LEN] != checksum(version, &payload) {
            return Err(AddressError::Checksum);
        }
        if version != VERSION_ED25519 {
            return Err(AddressError::UnsupportedVersion);
        }
        let address = Self { version, payload };
        address.to_peer_id()?;
        Ok(address)
    }
}

/// A parsed host name: an optional service label and an address.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Host<'a> {
    pub service: Option<&'a [u8]>,
    pub address: Address,
}

fn valid_service(label: &[u8]) -> bool {
    !label.is_empty()
        && label.len() <= MAX_LABEL_LEN
        && label[0] != b'-'
        && label[label.len() - 1] != b'-'
        && label
            .iter()
            .all(|c| matches!(c, b'a'..=b'z' | b'0'..=b'9' | b'-'))
}

/// Parses `[service.]<address>.indie`, case-insensitive, with an optional
/// trailing dot. The service label is returned as given and must be lowercase.
pub fn parse_host(host: &[u8]) -> Result<Host<'_>, AddressError> {
    let host = host.strip_suffix(b".").unwrap_or(host);
    if host.len() < HOST_SUFFIX.len()
        || !host[host.len() - HOST_SUFFIX.len()..].eq_ignore_ascii_case(HOST_SUFFIX)
    {
        return Err(AddressError::InvalidHost);
    }
    let name = &host[..host.len() - HOST_SUFFIX.len()];
    let (service, text) = match name.iter().rposition(|c| *c == b'.') {
        Some(dot) => (Some(&name[..dot]), &name[dot + 1..]),
        None => (None, name),
    };
    if let Some(label) = service {
        if !valid_service(label) {
            return Err(AddressError::InvalidService);
        }
    }
    Ok(Host {
        service,
        address: Address::decode(text)?,
    })
}

#[cfg(test)]
extern crate std;

#[cfg(test)]
mod tests;
