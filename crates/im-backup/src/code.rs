//! The recovery code: the seed as text that can be written on paper.
//!
//! Binary record (40 octets): type `0x81`, format `0x01`, the seed and a
//! 6 octet checksum. The text is its 64 character base32 form, shown in
//! groups of four separated by hyphens.

use crate::{base32, checksum, matches, Error, Seed, SEED_LEN};
use zeroize::Zeroizing;

pub const TEXT_LEN: usize = 64;
pub const DISPLAY_LEN: usize = TEXT_LEN + TEXT_LEN / 4 - 1;
const RECORD_LEN: usize = 40;
const TYPE: u8 = 0x81;
const FORMAT: u8 = 1;
const LABEL: &[u8] = b"IndieMesh/IM-0039/v1/recovery:";
const SUM_LEN: usize = 6;

/// The canonical lowercase text without separators.
pub fn encode(seed: &[u8; SEED_LEN]) -> Zeroizing<[u8; TEXT_LEN]> {
    let mut record = Zeroizing::new([0u8; RECORD_LEN]);
    record[0] = TYPE;
    record[1] = FORMAT;
    record[2..2 + SEED_LEN].copy_from_slice(seed);
    let sum: [u8; SUM_LEN] = checksum(LABEL, &record[..2 + SEED_LEN]);
    record[2 + SEED_LEN..].copy_from_slice(&sum);
    let mut text = Zeroizing::new([0; TEXT_LEN]);
    base32::encode(&record[..], &mut text[..]);
    text
}

/// The form to write down: groups of four characters.
pub fn display(seed: &[u8; SEED_LEN]) -> Zeroizing<[u8; DISPLAY_LEN]> {
    Zeroizing::new(base32::group::<TEXT_LEN, DISPLAY_LEN>(&encode(seed)))
}

/// Accepts either case and ignores hyphens and spaces.
pub fn decode(input: &[u8]) -> Result<Seed, Error> {
    let mut stripped = Zeroizing::new([0u8; TEXT_LEN]);
    let text = base32::strip(input, &mut stripped[..])?;
    let mut record = Zeroizing::new([0u8; RECORD_LEN]);
    base32::decode(text, &mut record[..])?;
    let sum: [u8; SUM_LEN] = checksum(LABEL, &record[..2 + SEED_LEN]);
    if !matches(&sum, &record[2 + SEED_LEN..]) {
        return Err(Error::Checksum);
    }
    if record[0] != TYPE || record[1] != FORMAT {
        return Err(Error::UnsupportedVersion);
    }
    let mut seed = Zeroizing::new([0; SEED_LEN]);
    seed.copy_from_slice(&record[2..2 + SEED_LEN]);
    Ok(seed)
}
