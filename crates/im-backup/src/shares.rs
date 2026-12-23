//! Threshold sharing of the seed (Shamir over GF(256)).
//!
//! `split` produces `count` shares of which any `threshold` rebuild the seed
//! and fewer reveal nothing. Share record (40 octets): type `0x82`, threshold,
//! index, 32 octets of share data and a 5 octet checksum.

use crate::{base32, checksum, matches, Entropy, Error, Seed, SEED_LEN};
use alloc::vec::Vec;
use zeroize::Zeroizing;

pub const TEXT_LEN: usize = 64;
pub const DISPLAY_LEN: usize = TEXT_LEN + TEXT_LEN / 4 - 1;
const RECORD_LEN: usize = 40;
const TYPE: u8 = 0x82;
const LABEL: &[u8] = b"IndieMesh/IM-0039/v1/share:";
const SUM_LEN: usize = 5;

fn mul(mut a: u8, mut b: u8) -> u8 {
    let mut product = 0;
    for _ in 0..8 {
        product ^= a & 0u8.wrapping_sub(b & 1);
        a = (a << 1) ^ (0x1b & 0u8.wrapping_sub(a >> 7));
        b >>= 1;
    }
    product
}

fn inverse(a: u8) -> u8 {
    // a^254 in GF(256); the inverse of zero is defined as zero.
    let mut result = 1;
    let mut power = a;
    let mut exponent = 254u8;
    while exponent > 0 {
        if exponent & 1 == 1 {
            result = mul(result, power);
        }
        power = mul(power, power);
        exponent >>= 1;
    }
    result
}

/// Lagrange interpolation at `x` through the points `(xs[i], ys[i])`.
fn interpolate(xs: &[u8], ys: &[u8], x: u8) -> u8 {
    let mut total = 0;
    for i in 0..xs.len() {
        let mut numerator = 1;
        let mut denominator = 1;
        for j in 0..xs.len() {
            if i != j {
                numerator = mul(numerator, x ^ xs[j]);
                denominator = mul(denominator, xs[i] ^ xs[j]);
            }
        }
        total ^= mul(ys[i], mul(numerator, inverse(denominator)));
    }
    total
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Share {
    threshold: u8,
    index: u8,
    value: Zeroizing<[u8; SEED_LEN]>,
}

impl Share {
    pub fn threshold(&self) -> u8 {
        self.threshold
    }

    pub fn index(&self) -> u8 {
        self.index
    }

    pub fn encode(&self) -> Zeroizing<[u8; TEXT_LEN]> {
        let mut record = Zeroizing::new([0u8; RECORD_LEN]);
        record[0] = TYPE;
        record[1] = self.threshold;
        record[2] = self.index;
        record[3..3 + SEED_LEN].copy_from_slice(&self.value[..]);
        let sum: [u8; SUM_LEN] = checksum(LABEL, &record[..3 + SEED_LEN]);
        record[3 + SEED_LEN..].copy_from_slice(&sum);
        let mut text = Zeroizing::new([0; TEXT_LEN]);
        base32::encode(&record[..], &mut text[..]);
        text
    }

    /// The form to write down: groups of four characters.
    pub fn display(&self) -> Zeroizing<[u8; DISPLAY_LEN]> {
        Zeroizing::new(base32::group::<TEXT_LEN, DISPLAY_LEN>(&self.encode()))
    }

    pub fn decode(input: &[u8]) -> Result<Self, Error> {
        let mut stripped = Zeroizing::new([0u8; TEXT_LEN]);
        let text = base32::strip(input, &mut stripped[..])?;
        let mut record = Zeroizing::new([0u8; RECORD_LEN]);
        base32::decode(text, &mut record[..])?;
        let sum: [u8; SUM_LEN] = checksum(LABEL, &record[..3 + SEED_LEN]);
        if !matches(&sum, &record[3 + SEED_LEN..]) {
            return Err(Error::Checksum);
        }
        if record[0] != TYPE {
            return Err(Error::UnsupportedVersion);
        }
        if record[1] < 2 || record[2] == 0 {
            return Err(Error::Shares);
        }
        let mut value = Zeroizing::new([0; SEED_LEN]);
        value.copy_from_slice(&record[3..3 + SEED_LEN]);
        Ok(Self {
            threshold: record[1],
            index: record[2],
            value,
        })
    }
}

/// Splits `seed` into `count` shares, any `threshold` of which restore it.
/// `2 <= threshold <= count <= 255`.
pub fn split(
    seed: &[u8; SEED_LEN],
    threshold: u8,
    count: u8,
    entropy: Entropy,
) -> Result<Vec<Share>, Error> {
    if threshold < 2 || count < threshold {
        return Err(Error::Parameters);
    }
    let degree = usize::from(threshold) - 1;
    let mut coefficients = Zeroizing::new(alloc::vec![0u8; degree * SEED_LEN]);
    entropy(&mut coefficients[..])?;
    let mut shares = Vec::with_capacity(usize::from(count));
    for index in 1..=count {
        let mut value = Zeroizing::new([0u8; SEED_LEN]);
        for (position, out) in value.iter_mut().enumerate() {
            // Horner evaluation of seed[position] + c1 x + c2 x^2 + ...
            let mut acc = 0;
            for power in (0..degree).rev() {
                acc = mul(acc, index) ^ coefficients[power * SEED_LEN + position];
            }
            *out = mul(acc, index) ^ seed[position];
        }
        shares.push(Share {
            threshold,
            index,
            value,
        });
    }
    Ok(shares)
}

/// Rebuilds the seed. At least `threshold` distinct shares of one split are
/// needed; extra shares are checked for consistency, so a wrong share is
/// reported instead of silently producing a wrong seed.
pub fn combine(shares: &[Share]) -> Result<Seed, Error> {
    let first = shares.first().ok_or(Error::Shares)?;
    let threshold = usize::from(first.threshold);
    if shares.len() < threshold || shares.iter().any(|s| s.threshold != first.threshold) {
        return Err(Error::Shares);
    }
    for (i, share) in shares.iter().enumerate() {
        if shares[..i].iter().any(|other| other.index == share.index) {
            return Err(Error::Shares);
        }
    }
    let xs: Vec<u8> = shares.iter().map(|s| s.index).collect();
    let mut seed = Zeroizing::new([0; SEED_LEN]);
    let mut column = Zeroizing::new(alloc::vec![0u8; shares.len()]);
    for position in 0..SEED_LEN {
        for (slot, share) in column.iter_mut().zip(shares) {
            *slot = share.value[position];
        }
        seed[position] = interpolate(&xs[..threshold], &column[..threshold], 0);
        for extra in threshold..shares.len() {
            let expected = interpolate(&xs[..threshold], &column[..threshold], xs[extra]);
            if expected != column[extra] {
                return Err(Error::Shares);
            }
        }
    }
    Ok(seed)
}
