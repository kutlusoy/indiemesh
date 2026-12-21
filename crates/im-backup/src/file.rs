//! The password-protected backup file.
//!
//! Layout (91 octets): magic `IMBK`, format `1`, KDF `1` (Argon2id 0x13),
//! memory in KiB, passes, lanes, 16 octet salt, 12 octet nonce and the
//! ChaCha20-Poly1305 encrypted seed with its tag. Everything before the
//! ciphertext is authenticated as associated data. The file carries no
//! identity or address, so it reveals nothing without the password.

use crate::{Entropy, Error, Seed, SEED_LEN};
use argon2::{Algorithm, Argon2, Version};
use chacha20poly1305::{
    aead::{AeadInOut, KeyInit},
    ChaCha20Poly1305,
};
use zeroize::Zeroizing;

const MAGIC: &[u8; 4] = b"IMBK";
const FORMAT: u8 = 1;
const KDF_ARGON2ID: u8 = 1;
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const TAG_LEN: usize = 16;
const HEADER_LEN: usize = 4 + 1 + 1 + 4 + 4 + 1 + SALT_LEN + NONCE_LEN;
pub const FILE_LEN: usize = HEADER_LEN + SEED_LEN + TAG_LEN;

/// Argon2id cost parameters, stored in the file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Params {
    /// Memory in KiB.
    pub memory_kib: u32,
    pub passes: u32,
    pub lanes: u8,
}

impl Params {
    /// Accepted lower and upper bounds. Import refuses anything outside them
    /// before spending memory or time, so a hostile file cannot exhaust a device.
    pub const MIN: Self = Self {
        memory_kib: 19 * 1024,
        passes: 2,
        lanes: 1,
    };
    pub const MAX: Self = Self {
        memory_kib: 1024 * 1024,
        passes: 10,
        lanes: 8,
    };
    /// Default for new files: 64 MiB, three passes.
    pub const DEFAULT: Self = Self {
        memory_kib: 64 * 1024,
        passes: 3,
        lanes: 1,
    };

    fn check(self) -> Result<(), Error> {
        let ok = (Self::MIN.memory_kib..=Self::MAX.memory_kib).contains(&self.memory_kib)
            && (Self::MIN.passes..=Self::MAX.passes).contains(&self.passes)
            && (Self::MIN.lanes..=Self::MAX.lanes).contains(&self.lanes);
        if ok {
            Ok(())
        } else {
            Err(Error::Parameters)
        }
    }
}

fn derive(password: &[u8], salt: &[u8], params: Params) -> Result<Zeroizing<[u8; 32]>, Error> {
    params.check()?;
    let argon = argon2::Params::new(
        params.memory_kib,
        params.passes,
        u32::from(params.lanes),
        Some(32),
    )
    .map_err(|_| Error::Parameters)?;
    let mut key = Zeroizing::new([0; 32]);
    Argon2::new(Algorithm::Argon2id, Version::V0x13, argon)
        .hash_password_into(password, salt, &mut key[..])
        .map_err(|_| Error::Parameters)?;
    Ok(key)
}

/// Encrypts `seed` under `password`. The password must not be empty; choosing
/// a strong one is up to the caller.
pub fn export(
    seed: &[u8; SEED_LEN],
    password: &[u8],
    params: Params,
    entropy: Entropy,
) -> Result<[u8; FILE_LEN], Error> {
    if password.is_empty() {
        return Err(Error::Parameters);
    }
    let mut file = [0; FILE_LEN];
    file[..4].copy_from_slice(MAGIC);
    file[4] = FORMAT;
    file[5] = KDF_ARGON2ID;
    file[6..10].copy_from_slice(&params.memory_kib.to_be_bytes());
    file[10..14].copy_from_slice(&params.passes.to_be_bytes());
    file[14] = params.lanes;
    entropy(&mut file[15..HEADER_LEN])?;
    let key = derive(password, &file[15..15 + SALT_LEN], params)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key[..]).map_err(|_| Error::Parameters)?;
    let mut body = Zeroizing::new(alloc::vec::Vec::with_capacity(SEED_LEN + TAG_LEN));
    body.extend_from_slice(seed);
    let nonce: [u8; NONCE_LEN] = file[HEADER_LEN - NONCE_LEN..HEADER_LEN]
        .try_into()
        .map_err(|_| Error::InvalidLength)?;
    cipher
        .encrypt_in_place(&nonce.into(), &file[..HEADER_LEN], &mut *body)
        .map_err(|_| Error::Authentication)?;
    file[HEADER_LEN..].copy_from_slice(&body);
    Ok(file)
}

/// Decrypts a backup file. A wrong password and a damaged file give the same error.
pub fn import(file: &[u8], password: &[u8]) -> Result<Seed, Error> {
    if file.len() != FILE_LEN {
        return Err(Error::InvalidLength);
    }
    if &file[..4] != MAGIC {
        return Err(Error::UnsupportedVersion);
    }
    if file[4] != FORMAT || file[5] != KDF_ARGON2ID {
        return Err(Error::UnsupportedVersion);
    }
    let mut word = [0; 4];
    word.copy_from_slice(&file[6..10]);
    let memory_kib = u32::from_be_bytes(word);
    word.copy_from_slice(&file[10..14]);
    let passes = u32::from_be_bytes(word);
    let params = Params {
        memory_kib,
        passes,
        lanes: file[14],
    };
    let key = derive(password, &file[15..15 + SALT_LEN], params)?;
    let cipher = ChaCha20Poly1305::new_from_slice(&key[..]).map_err(|_| Error::Parameters)?;
    let nonce: [u8; NONCE_LEN] = file[HEADER_LEN - NONCE_LEN..HEADER_LEN]
        .try_into()
        .map_err(|_| Error::InvalidLength)?;
    let mut body = Zeroizing::new(file[HEADER_LEN..].to_vec());
    cipher
        .decrypt_in_place(&nonce.into(), &file[..HEADER_LEN], &mut *body)
        .map_err(|_| Error::Authentication)?;
    let mut seed = Zeroizing::new([0; SEED_LEN]);
    if body.len() != SEED_LEN {
        return Err(Error::Authentication);
    }
    seed.copy_from_slice(&body);
    Ok(seed)
}
