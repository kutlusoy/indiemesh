//! Signed firmware updates (IM-Radio: updates over the air). A manifest names one image by its
//! hashes and is signed by release keys that the firmware pins; the image comes in chunks that
//! are checked against a hash list one by one, so any neighbour may serve them. Nothing here
//! touches flash or the radio: it only says whether an image may be installed and whether the
//! bytes that arrive are the ones that were signed.
//!
//! The same for every device, boards and programs alike. The owner decides: with
//! `Policy::auto_update` on the device installs by itself (`Verdict::Install`); off, which is the
//! default everywhere, the manifest is still checked and reported (`Verdict::Notify`) and the
//! owner installs by hand (a confirmation, then `Download` as for an automatic one).

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use im_core::identity::{PeerId, SIGNATURE_LEN};
use sha2::{Digest, Sha256};

const LABEL: &[u8] = b"IndieMesh/IM-0060/v1/update:";
const MAGIC: [u8; 4] = *b"IMUP";
const FORMAT: u8 = 1;
/// The owner-authorized profile: the same header, then a 32 octet HMAC-SHA256 tag instead of
/// signatures (IM-Radio: updates over the air, owner secret).
const FORMAT_OWNER: u8 = 2;
const OWNER_LABEL: &[u8] = b"IndieMesh/IM-0060/v2/update:";
/// Octets of an owner-authorized manifest: the header and the tag.
pub const OWNER_LEN: usize = HEADER_LEN + 32;
/// Octets of the signed part of a manifest.
pub const HEADER_LEN: usize = 4 + 1 + 4 + 1 + 2 + 4 + 1 + 32 + 32;
/// Chunks are 4 KiB: a flash sector, and a record of the sessions carries one.
pub const CHUNK_LOG2: u8 = 12;
pub const CHUNK: usize = 1 << CHUNK_LOG2;
/// The largest image: 64 MiB, 16384 chunks, a 512 KiB hash list. A board checks the size against
/// its image slot first, so it never reads a list larger than that slot allows.
pub const MAX_IMAGE: u32 = 64 << 20;
pub const MAX_SIGNATURES: usize = 3;
pub const MAX_KEYS: usize = 8;

pub const ESP32C2: u8 = 1;
pub const ESP32C3: u8 = 2;
pub const ESP32C5: u8 = 3;
pub const ESP32C6: u8 = 4;
pub const ESP32C61: u8 = 5;
/// Programs of the desktop and the phone: the same manifest, signatures and chunk checks.
pub const LINUX_X86_64: u8 = 16;
pub const LINUX_AARCH64: u8 = 17;
pub const WINDOWS_X86_64: u8 = 18;
pub const MACOS_AARCH64: u8 = 19;
pub const ANDROID: u8 = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The manifest, a chunk or the list is not what the format allows.
    Malformed,
    /// Fewer valid signatures from distinct pinned keys than the threshold.
    Signatures,
    /// The image is for another kind of device (chip or system).
    Target,
    /// The image is for another board.
    Board,
    /// Not newer than the running version, or older than the floor.
    Old,
    /// Larger than the image slot or the format allows.
    TooBig,
    /// No release key is pinned, so no update can be trusted.
    NoKeys,
    /// A chunk or the whole image does not match its hash.
    Hash,
}

/// What a manifest says about one image.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Manifest {
    pub version: u32,
    pub target: u8,
    /// 0 fits every board of the chip.
    pub board: u16,
    pub size: u32,
    /// SHA-256 over the chunk hashes, one after the other.
    pub list_hash: [u8; 32],
    /// SHA-256 over the image.
    pub image_hash: [u8; 32],
}

pub type Signature = (u8, [u8; SIGNATURE_LEN]);

impl Manifest {
    fn header(&self) -> [u8; HEADER_LEN] {
        self.header_of(FORMAT)
    }

    fn header_of(&self, format: u8) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[..4].copy_from_slice(&MAGIC);
        out[4] = format;
        out[5..9].copy_from_slice(&self.version.to_be_bytes());
        out[9] = self.target;
        out[10..12].copy_from_slice(&self.board.to_be_bytes());
        out[12..16].copy_from_slice(&self.size.to_be_bytes());
        out[16] = CHUNK_LOG2;
        out[17..49].copy_from_slice(&self.list_hash);
        out[49..81].copy_from_slice(&self.image_hash);
        out
    }

    /// The bytes a release key signs.
    pub fn signed_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(LABEL.len() + HEADER_LEN);
        out.extend_from_slice(LABEL);
        out.extend_from_slice(&self.header());
        out
    }

    /// Chunks of the image.
    pub fn chunks(&self) -> usize {
        (self.size as usize).div_ceil(CHUNK)
    }

    /// A manifest for `image`, with the hash list the chunks are checked against.
    pub fn for_image(
        image: &[u8],
        version: u32,
        target: u8,
        board: u16,
    ) -> Option<(Self, Vec<u8>)> {
        let size = u32::try_from(image.len())
            .ok()
            .filter(|s| *s > 0 && *s <= MAX_IMAGE)?;
        let mut list = Vec::new();
        for chunk in image.chunks(CHUNK) {
            list.extend_from_slice(&Sha256::digest(chunk));
        }
        Some((
            Self {
                version,
                target,
                board,
                size,
                list_hash: Sha256::digest(&list).into(),
                image_hash: Sha256::digest(image).into(),
            },
            list,
        ))
    }
}

fn hmac(key: &[u8; 32], label: &[u8], header: &[u8]) -> [u8; 32] {
    let mut inner_pad = [0x36; 64];
    let mut outer_pad = [0x5c; 64];
    for (i, byte) in key.iter().enumerate() {
        inner_pad[i] ^= byte;
        outer_pad[i] ^= byte;
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(label);
    inner.update(header);
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner.finalize());
    outer.finalize().into()
}

/// An owner-authorized manifest: the header with format 2 and the tag that the owner secret
/// makes over it (113 octets). Anybody holding the secret can make one.
pub fn authorize(manifest: &Manifest, secret: &[u8; 32]) -> Vec<u8> {
    let header = manifest.header_of(FORMAT_OWNER);
    let mut out = Vec::with_capacity(OWNER_LEN);
    out.extend_from_slice(&header);
    out.extend_from_slice(&hmac(secret, OWNER_LABEL, &header));
    out
}

/// The manifest of either format, with nothing checked yet: a chunk or a list is asked for by
/// what it says, and only `evaluate` trusts it.
pub fn manifest_of(bytes: &[u8]) -> Result<Manifest, Error> {
    if bytes.len() == OWNER_LEN {
        return decode_owner(bytes).map(|(m, _)| m);
    }
    decode(bytes).map(|(m, _)| m)
}

fn parse_header(header: &[u8], format: u8) -> Result<Manifest, Error> {
    if header[..4] != MAGIC || header[4] != format || header[16] != CHUNK_LOG2 {
        return Err(Error::Malformed);
    }
    let manifest = Manifest {
        version: u32::from_be_bytes(header[5..9].try_into().map_err(|_| Error::Malformed)?),
        target: header[9],
        board: u16::from_be_bytes([header[10], header[11]]),
        size: u32::from_be_bytes(header[12..16].try_into().map_err(|_| Error::Malformed)?),
        list_hash: header[17..49].try_into().map_err(|_| Error::Malformed)?,
        image_hash: header[49..81].try_into().map_err(|_| Error::Malformed)?,
    };
    if manifest.size == 0 || manifest.size > MAX_IMAGE {
        return Err(Error::Malformed);
    }
    Ok(manifest)
}

/// Strict: exactly 113 octets, format 2.
pub fn decode_owner(bytes: &[u8]) -> Result<(Manifest, [u8; 32]), Error> {
    if bytes.len() != OWNER_LEN {
        return Err(Error::Malformed);
    }
    let manifest = parse_header(&bytes[..HEADER_LEN], FORMAT_OWNER)?;
    let tag = bytes[HEADER_LEN..]
        .try_into()
        .map_err(|_| Error::Malformed)?;
    Ok((manifest, tag))
}

/// The manifest followed by up to three signatures: a count, then key index and signature each.
pub fn encode(manifest: &Manifest, signatures: &[Signature]) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + 1 + signatures.len() * (1 + SIGNATURE_LEN));
    out.extend_from_slice(&manifest.header());
    let signatures = &signatures[..signatures.len().min(MAX_SIGNATURES)];
    out.push(signatures.len() as u8);
    for (index, signature) in signatures {
        out.push(*index);
        out.extend_from_slice(signature);
    }
    out
}

/// Strict: every octet is accounted for.
pub fn decode(bytes: &[u8]) -> Result<(Manifest, Vec<Signature>), Error> {
    let header = bytes.get(..HEADER_LEN).ok_or(Error::Malformed)?;
    let manifest = parse_header(header, FORMAT)?;
    let count = usize::from(*bytes.get(HEADER_LEN).ok_or(Error::Malformed)?);
    if count == 0
        || count > MAX_SIGNATURES
        || bytes.len() != HEADER_LEN + 1 + count * (1 + SIGNATURE_LEN)
    {
        return Err(Error::Malformed);
    }
    let mut signatures = Vec::with_capacity(count);
    for n in 0..count {
        let at = HEADER_LEN + 1 + n * (1 + SIGNATURE_LEN);
        let signature = bytes[at + 1..at + 1 + SIGNATURE_LEN]
            .try_into()
            .map_err(|_| Error::Malformed)?;
        signatures.push((bytes[at], signature));
    }
    Ok((manifest, signatures))
}

/// What the running board knows and what its owner chose.
#[derive(Clone, Copy, Debug)]
pub struct Policy<'a> {
    /// Install on its own. Off (the default): a valid newer image is only reported and the
    /// owner installs it by hand.
    pub auto_update: bool,
    pub version: u32,
    /// Never accept anything below this, even when it is newer than `version`.
    pub min_version: u32,
    pub target: u8,
    pub board: u16,
    pub slot_size: u32,
    /// The pinned release keys (at most `MAX_KEYS`) and how many distinct ones must sign.
    pub keys: &'a [[u8; 32]],
    pub threshold: usize,
    /// The owner secret of a board that takes only owner-authorized manifests (format 2). With
    /// a secret the keys are not used, and a manifest of format 1 is refused.
    pub secret: Option<&'a [u8; 32]>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// Valid, newer, fits, and the owner allows it: fetch and install.
    Install(Manifest),
    /// Valid and newer, but auto update is off: tell the owner, install nothing.
    Notify(Manifest),
}

/// Checks a manifest against the policy. The signatures come first, so nothing about an
/// unsigned manifest is acted on.
pub fn evaluate(bytes: &[u8], policy: &Policy<'_>) -> Result<Verdict, Error> {
    let manifest = match policy.secret {
        Some(secret) => verify_owner(bytes, secret)?,
        None => verify_signed(bytes, policy)?,
    };
    if manifest.target != policy.target {
        return Err(Error::Target);
    }
    if manifest.board != 0 && manifest.board != policy.board {
        return Err(Error::Board);
    }
    if manifest.version <= policy.version || manifest.version < policy.min_version {
        return Err(Error::Old);
    }
    if manifest.size > policy.slot_size {
        return Err(Error::TooBig);
    }
    Ok(if policy.auto_update {
        Verdict::Install(manifest)
    } else {
        Verdict::Notify(manifest)
    })
}

/// The manifest is of format 2 and its tag is the one the secret makes. A board with a secret
/// takes nothing else, and no secret is no way to take this format.
fn verify_owner(bytes: &[u8], secret: &[u8; 32]) -> Result<Manifest, Error> {
    use subtle::ConstantTimeEq;
    let (manifest, tag) = decode_owner(bytes)?;
    let expected = hmac(secret, OWNER_LABEL, &bytes[..HEADER_LEN]);
    if bool::from(expected.ct_eq(&tag)) {
        Ok(manifest)
    } else {
        Err(Error::Signatures)
    }
}

fn verify_signed(bytes: &[u8], policy: &Policy<'_>) -> Result<Manifest, Error> {
    let (manifest, signatures) = decode(bytes)?;
    if policy.keys.is_empty() || policy.keys.len() > MAX_KEYS || policy.threshold == 0 {
        return Err(Error::NoKeys);
    }
    let signed = manifest.signed_bytes();
    let mut used = [false; MAX_KEYS];
    let mut valid = 0;
    for (index, signature) in &signatures {
        let index = usize::from(*index);
        let Some(key) = policy.keys.get(index) else {
            continue;
        };
        if used[index] {
            continue;
        }
        let ok = PeerId::from_public_key(key)
            .ok()
            .is_some_and(|peer| peer.verify(&signed, signature).is_ok());
        if ok {
            used[index] = true;
            valid += 1;
        }
    }
    if valid < policy.threshold {
        return Err(Error::Signatures);
    }
    Ok(manifest)
}

/// The chunks of one image arriving in order, each checked before it is written.
pub struct Download {
    manifest: Manifest,
    list: Vec<[u8; 32]>,
    next: usize,
    image: Sha256,
}

impl Download {
    /// `list` is the hash list the manifest commits to.
    pub fn new(manifest: Manifest, list: &[u8]) -> Result<Self, Error> {
        if list.len() != manifest.chunks() * 32 || Sha256::digest(list)[..] != manifest.list_hash {
            return Err(Error::Hash);
        }
        let list = list.as_chunks::<32>().0.to_vec();
        Ok(Self {
            manifest,
            list,
            next: 0,
            image: Sha256::new(),
        })
    }

    /// Octets of chunk `index`: a whole chunk, or the rest for the last.
    pub fn chunk_len(&self, index: usize) -> usize {
        if index + 1 == self.list.len() {
            self.manifest.size as usize - index * CHUNK
        } else {
            CHUNK
        }
    }

    pub fn manifest(&self) -> Manifest {
        self.manifest
    }

    /// The index of the chunk wanted next, `None` when all are in.
    pub fn wanted(&self) -> Option<usize> {
        (self.next < self.list.len()).then_some(self.next)
    }

    /// Takes the chunk that was asked for. A wrong length or hash leaves the state unchanged,
    /// so the same chunk can be asked from another neighbour.
    pub fn accept(&mut self, data: &[u8]) -> Result<(), Error> {
        let index = self.wanted().ok_or(Error::Malformed)?;
        if data.len() != self.chunk_len(index) {
            return Err(Error::Malformed);
        }
        if Sha256::digest(data)[..] != self.list[index] {
            return Err(Error::Hash);
        }
        self.image.update(data);
        self.next += 1;
        Ok(())
    }

    /// After the last chunk: the whole image matches the signed hash. Only then is the new
    /// slot marked bootable.
    pub fn finish(self) -> Result<(), Error> {
        if self.next != self.list.len() {
            return Err(Error::Malformed);
        }
        if self.image.finalize()[..] == self.manifest.image_hash {
            Ok(())
        } else {
            Err(Error::Hash)
        }
    }
}

pub mod announce;
pub mod fetch;

#[cfg(test)]
mod tests;
