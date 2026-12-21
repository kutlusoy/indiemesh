use crate::Error;

const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// `bytes.len()` must be a multiple of five so that no padding is needed.
pub(crate) fn encode(bytes: &[u8], out: &mut [u8]) {
    debug_assert!(bytes.len().is_multiple_of(5) && out.len() == bytes.len() / 5 * 8);
    let mut buffer = 0u16;
    let mut bits = 0;
    let mut at = 0;
    for byte in bytes {
        buffer = (buffer << 8) | u16::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out[at] = ALPHABET[usize::from((buffer >> bits) & 31)];
            at += 1;
        }
    }
}

/// Case-insensitive; `text.len()` must be exactly `out.len() / 5 * 8`.
pub(crate) fn decode(text: &[u8], out: &mut [u8]) -> Result<(), Error> {
    if !out.len().is_multiple_of(5) || text.len() != out.len() / 5 * 8 {
        return Err(Error::InvalidLength);
    }
    let mut buffer = 0u16;
    let mut bits = 0;
    let mut at = 0;
    for &character in text {
        let value = match character.to_ascii_lowercase() {
            c @ b'a'..=b'z' => c - b'a',
            c @ b'2'..=b'7' => c - b'2' + 26,
            _ => return Err(Error::InvalidCharacter),
        };
        buffer = (buffer << 5) | u16::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out[at] = (buffer >> bits) as u8;
            at += 1;
        }
    }
    Ok(())
}

/// Removes hyphens and spaces typed or printed for readability.
pub(crate) fn strip<'a>(input: &[u8], out: &'a mut [u8]) -> Result<&'a [u8], Error> {
    let mut n = 0;
    for &c in input {
        if c == b'-' || c == b' ' {
            continue;
        }
        if n == out.len() {
            return Err(Error::InvalidLength);
        }
        out[n] = c;
        n += 1;
    }
    Ok(&out[..n])
}

/// Inserts a hyphen after every four characters.
pub(crate) fn group<const N: usize, const M: usize>(text: &[u8; N]) -> [u8; M] {
    let mut out = [b'-'; M];
    let mut at = 0;
    for (i, c) in text.iter().enumerate() {
        if i > 0 && i % 4 == 0 {
            at += 1;
        }
        out[at] = *c;
        at += 1;
    }
    out
}
