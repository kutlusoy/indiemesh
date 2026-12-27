//! Updates over the air (IM-Radio: updates over the air, owner secret). A manifest names one
//! image by its hashes and carries the HMAC tag that the owner's secret makes over it; the image
//! comes in chunks that are checked against a hash list one by one, so any neighbour may serve
//! them. Nothing here touches flash or the radio: it only says whether an image may be installed
//! and whether the bytes that arrive are the ones the owner authorized.
//!
//! The same for every device, boards and programs alike. The owner decides: with
//! `Policy::auto_update` on the device installs by itself (`Verdict::Install`); off, which is the
//! default everywhere, the manifest is still checked and reported (`Verdict::Notify`) and the
//! owner installs by hand (a confirmation, then `Download` as for an automatic one). A device
//! without the owner secret takes nothing.

#![no_std]

extern crate alloc;

use alloc::vec::Vec;
use sha2::{Digest, Sha256};

const LABEL: &[u8] = b"IndieMesh/IM-0060/v2/update:";
const MAGIC: [u8; 4] = *b"IMUP";
const FORMAT: u8 = 2;
/// Octets of the header of a manifest, which the tag covers.
pub const HEADER_LEN: usize = 4 + 1 + 4 + 1 + 2 + 4 + 1 + 32 + 32;
/// Octets of a manifest: the header and the 32 octet tag.
pub const MANIFEST_LEN: usize = HEADER_LEN + 32;
/// Chunks are 4 KiB: a flash sector, and a record of the sessions carries one.
pub const CHUNK_LOG2: u8 = 12;
pub const CHUNK: usize = 1 << CHUNK_LOG2;
/// The largest image: 64 MiB, 16384 chunks, a 512 KiB hash list. A board checks the size against
/// its image slot first, so it never reads a list larger than that slot allows.
pub const MAX_IMAGE: u32 = 64 << 20;

pub const ESP32C2: u8 = 1;
pub const ESP32C3: u8 = 2;
pub const ESP32C5: u8 = 3;
pub const ESP32C6: u8 = 4;
pub const ESP32C61: u8 = 5;
pub const ESP32S3: u8 = 6;
/// Programs of the desktop and the phone: the same manifest, tag and chunk checks.
pub const LINUX_X86_64: u8 = 16;
pub const LINUX_AARCH64: u8 = 17;
pub const WINDOWS_X86_64: u8 = 18;
pub const MACOS_AARCH64: u8 = 19;
pub const ANDROID: u8 = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The manifest, a chunk or the list is not what the format allows.
    Malformed,
    /// The tag is not the one the owner secret makes.
    Tag,
    /// The image is for another kind of device (chip or system).
    Target,
    /// The image is for another board.
    Board,
    /// Not newer than the running version, or older than the floor.
    Old,
    /// Larger than the image slot or the format allows.
    TooBig,
    /// The device has no owner secret, so no update can be trusted.
    NoSecret,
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

impl Manifest {
    fn header(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[..4].copy_from_slice(&MAGIC);
        out[4] = FORMAT;
        out[5..9].copy_from_slice(&self.version.to_be_bytes());
        out[9] = self.target;
        out[10..12].copy_from_slice(&self.board.to_be_bytes());
        out[12..16].copy_from_slice(&self.size.to_be_bytes());
        out[16] = CHUNK_LOG2;
        out[17..49].copy_from_slice(&self.list_hash);
        out[49..81].copy_from_slice(&self.image_hash);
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

fn hmac(key: &[u8; 32], header: &[u8]) -> [u8; 32] {
    im_core::mac::hmac_sha256(key, &[LABEL, header])
}

/// The manifest as the owner authorizes it: the header and the tag that the owner secret makes
/// over it (113 octets). Anybody holding the secret can make one.
pub fn authorize(manifest: &Manifest, secret: &[u8; 32]) -> Vec<u8> {
    let header = manifest.header();
    let mut out = Vec::with_capacity(MANIFEST_LEN);
    out.extend_from_slice(&header);
    out.extend_from_slice(&hmac(secret, &header));
    out
}

/// Strict: exactly 113 octets. Nothing is checked yet but the shape: a chunk or a list is asked
/// for by what the manifest says, and only `evaluate` trusts it.
pub fn manifest_of(bytes: &[u8]) -> Result<Manifest, Error> {
    if bytes.len() != MANIFEST_LEN {
        return Err(Error::Malformed);
    }
    let header = &bytes[..HEADER_LEN];
    if header[..4] != MAGIC || header[4] != FORMAT || header[16] != CHUNK_LOG2 {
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

/// What the running device knows and what its owner chose.
#[derive(Clone, Copy)]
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
    /// The owner secret. Without it nothing is accepted.
    pub secret: Option<&'a [u8; 32]>,
}

// The owner secret never goes into a log.
impl core::fmt::Debug for Policy<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Policy")
            .field("auto_update", &self.auto_update)
            .field("version", &self.version)
            .field("min_version", &self.min_version)
            .field("target", &self.target)
            .field("board", &self.board)
            .field("slot_size", &self.slot_size)
            .field("secret", &self.secret.map(|_| "<set>"))
            .finish()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Verdict {
    /// Valid, newer, fits, and the owner allows it: fetch and install.
    Install(Manifest),
    /// Valid and newer, but auto update is off: tell the owner, install nothing.
    Notify(Manifest),
}

/// Checks a manifest against the policy. The tag comes first, so nothing about an
/// unauthorized manifest is acted on.
pub fn evaluate(bytes: &[u8], policy: &Policy<'_>) -> Result<Verdict, Error> {
    use subtle::ConstantTimeEq;
    let secret = policy.secret.ok_or(Error::NoSecret)?;
    let manifest = manifest_of(bytes)?;
    let expected = hmac(secret, &bytes[..HEADER_LEN]);
    if !bool::from(expected.ct_eq(&bytes[HEADER_LEN..])) {
        return Err(Error::Tag);
    }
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
