//! Fetching an update from a neighbour, in small parts so that a 250 octet radio record carries
//! one (IM-Radio: updates over the air). No I/O: the caller moves `Get` and `Reply` octets
//! over whatever link it has and feeds the answers to `Client`. A neighbour that holds an image
//! answers with `serve`. Nothing a neighbour says is believed before the signature and the
//! hashes have been checked, so any neighbour may be asked, and another one when one fails.

use crate::{evaluate, manifest_of, Download, Error, Manifest, Policy, Verdict, CHUNK};
use alloc::vec::Vec;

/// Octets of data in one answer: it fits a radio record with the headers of the session.
pub const PART: usize = 128;
/// A manifest is exactly this long.
pub const MAX_MANIFEST: usize = crate::MANIFEST_LEN;
const GET: u8 = 1;
const DATA: u8 = 2;
const MISSING: u8 = 3;
const HELLO: u8 = 4;

/// What a device tells each neighbour about itself: the version it runs and its kind, so that
/// everybody can see who has the newest one. Nothing is trusted from it but the display.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Hello {
    pub version: u32,
    pub target: u8,
}

impl Hello {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(6);
        out.push(HELLO);
        out.extend_from_slice(&self.version.to_be_bytes());
        out.push(self.target);
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        (bytes.len() == 6 && bytes[0] == HELLO).then(|| Self {
            version: u32::from_be_bytes([bytes[1], bytes[2], bytes[3], bytes[4]]),
            target: bytes[5],
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// The newest manifest the neighbour holds (the image field is zero in the request).
    Manifest = 1,
    List = 2,
    Chunk = 3,
}

impl Kind {
    fn of(byte: u8) -> Option<Self> {
        match byte {
            1 => Some(Self::Manifest),
            2 => Some(Self::List),
            3 => Some(Self::Chunk),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Get {
    pub kind: Kind,
    pub image: [u8; 32],
    pub index: u16,
    pub part: u16,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reply {
    Data {
        kind: Kind,
        image: [u8; 32],
        index: u16,
        part: u16,
        /// Octets of the whole object (manifest, list or chunk).
        total: u32,
        bytes: Vec<u8>,
    },
    Missing(Get),
}

impl Get {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(38);
        out.push(GET);
        out.push(self.kind as u8);
        out.extend_from_slice(&self.image);
        out.extend_from_slice(&self.index.to_be_bytes());
        out.extend_from_slice(&self.part.to_be_bytes());
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != 38 || bytes[0] != GET {
            return None;
        }
        Some(Self {
            kind: Kind::of(bytes[1])?,
            image: bytes[2..34].try_into().ok()?,
            index: u16::from_be_bytes([bytes[34], bytes[35]]),
            part: u16::from_be_bytes([bytes[36], bytes[37]]),
        })
    }
}

impl Reply {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Data {
                kind,
                image,
                index,
                part,
                total,
                bytes,
            } => {
                let mut out = Vec::with_capacity(43 + bytes.len());
                out.push(DATA);
                out.push(*kind as u8);
                out.extend_from_slice(image);
                out.extend_from_slice(&index.to_be_bytes());
                out.extend_from_slice(&part.to_be_bytes());
                out.extend_from_slice(&total.to_be_bytes());
                out.push(bytes.len() as u8);
                out.extend_from_slice(bytes);
                out
            }
            Self::Missing(get) => {
                let mut out = get.encode();
                out[0] = MISSING;
                out
            }
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        match *bytes.first()? {
            MISSING => {
                let mut copy = bytes.to_vec();
                copy[0] = GET;
                Some(Self::Missing(Get::decode(&copy)?))
            }
            DATA => {
                if bytes.len() < 43 {
                    return None;
                }
                let len = usize::from(bytes[42]);
                if len > PART || bytes.len() != 43 + len {
                    return None;
                }
                Some(Self::Data {
                    kind: Kind::of(bytes[1])?,
                    image: bytes[2..34].try_into().ok()?,
                    index: u16::from_be_bytes([bytes[34], bytes[35]]),
                    part: u16::from_be_bytes([bytes[36], bytes[37]]),
                    total: u32::from_be_bytes(bytes[38..42].try_into().ok()?),
                    bytes: bytes[43..].to_vec(),
                })
            }
            _ => None,
        }
    }
}

/// The name of a package in announcements and requests: the SHA-256 of its whole signed manifest
/// (tag included), so that one owner's version for one board cannot be taken for another.
pub fn package_id(manifest: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(manifest).into()
}

/// An image a node holds and offers to its neighbours.
pub struct Held {
    manifest: Vec<u8>,
    package: [u8; 32],
    list: Vec<u8>,
    image: Vec<u8>,
}

impl Held {
    /// `manifest` is the signed manifest of `image`, `list` its chunk hashes. Nothing is
    /// trusted here: a node that serves a bad image only wastes the time of the others.
    pub fn new(manifest: Vec<u8>, list: Vec<u8>, image: Vec<u8>) -> Option<Self> {
        manifest_of(&manifest).ok()?;
        Some(Self {
            package: package_id(&manifest),
            manifest,
            list,
            image,
        })
    }

    /// The package id of the held manifest.
    pub fn package(&self) -> [u8; 32] {
        self.package
    }

    /// What the signed manifest of the held image says.
    pub fn manifest(&self) -> Option<crate::Manifest> {
        manifest_of(&self.manifest).ok()
    }

    pub fn serve(&self, get: &Get) -> Reply {
        // Every request names the package: the hash of the whole signed manifest.
        let object: Option<&[u8]> = match get.kind {
            Kind::Manifest if get.image == self.package => Some(&self.manifest),
            Kind::List if get.image == self.package => Some(&self.list),
            Kind::Chunk if get.image == self.package => {
                let start = usize::from(get.index) * CHUNK;
                (start < self.image.len())
                    .then(|| &self.image[start..self.image.len().min(start + CHUNK)])
            }
            _ => None,
        };
        let Some(object) = object else {
            return Reply::Missing(*get);
        };
        let start = usize::from(get.part) * PART;
        if start >= object.len() {
            return Reply::Missing(*get);
        }
        Reply::Data {
            kind: get.kind,
            image: self.package,
            index: get.index,
            part: get.part,
            total: object.len() as u32,
            bytes: object[start..object.len().min(start + PART)].to_vec(),
        }
    }
}

/// Serves an image that stays in the device's own flash: only the signed manifest is in memory,
/// `read(offset, out)` reads the image, and the hash list is computed from the chunks when a
/// part of it is asked for. Nothing is trusted here either: the answers of a damaged image are
/// refused by whoever asks.
pub fn serve_stored(
    manifest: &[u8],
    get: &Get,
    read: &mut dyn FnMut(u32, &mut [u8]) -> bool,
) -> Reply {
    use sha2::{Digest, Sha256};
    let missing = Reply::Missing(*get);
    let Ok(m) = manifest_of(manifest) else {
        return missing;
    };
    let start = usize::from(get.part) * PART;
    let package = package_id(manifest);
    let (total, bytes) = match get.kind {
        Kind::Manifest if get.image == package => (
            manifest.len(),
            manifest
                .get(start..manifest.len().min(start + PART))
                .map(<[u8]>::to_vec),
        ),
        Kind::List if get.image == package => {
            let total = m.chunks() * 32;
            let mut out = Vec::new();
            let mut at = start;
            while at < total.min(start + PART) {
                let chunk = at / 32;
                let from = chunk * CHUNK;
                let len = CHUNK.min(m.size as usize - from);
                let mut hash = Sha256::new();
                let mut buf = [0u8; 256];
                let mut done = 0;
                while done < len {
                    let n = buf.len().min(len - done);
                    if !read((from + done) as u32, &mut buf[..n]) {
                        return missing;
                    }
                    hash.update(&buf[..n]);
                    done += n;
                }
                out.extend_from_slice(&hash.finalize());
                at += 32;
            }
            (total, (start < total).then_some(out))
        }
        Kind::Chunk if get.image == package => {
            let from = usize::from(get.index) * CHUNK;
            let len = if from < m.size as usize {
                CHUNK.min(m.size as usize - from)
            } else {
                0
            };
            let n = PART.min(len.saturating_sub(start));
            let mut out = alloc::vec![0u8; n];
            let ok = n > 0 && read((from + start) as u32, &mut out);
            (len, ok.then_some(out))
        }
        _ => (0, None),
    };
    let Some(bytes) = bytes.filter(|b| !b.is_empty()) else {
        return missing;
    };
    Reply::Data {
        kind: get.kind,
        image: package,
        index: get.index,
        part: get.part,
        total: total as u32,
        bytes,
    }
}

/// Kinds of device (targets) a device carries images for at most.
pub const MAX_KINDS: usize = 8;

/// Everything a device holds for the neighbours: its own image and the images of other kinds of
/// device that it only carries (a PC that brings an ESP32 image to boards nearby).
#[derive(Default)]
pub struct Carrier {
    held: alloc::vec::Vec<Held>,
}

impl Carrier {
    /// A newer image of the same kind of device replaces the older one; no more than `MAX_KINDS`
    /// kinds are held.
    pub fn add(&mut self, held: Held) {
        let Some(new) = held.manifest() else { return };
        if self.held.len() >= MAX_KINDS
            && !self
                .held
                .iter()
                .any(|h| h.manifest().is_some_and(|m| m.target == new.target))
        {
            return;
        }
        self.held.retain(|h| {
            h.manifest()
                .is_some_and(|m| m.target != new.target || m.version > new.version)
        });
        if !self
            .held
            .iter()
            .any(|h| h.manifest().is_some_and(|m| m.target == new.target))
        {
            self.held.push(held);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }

    pub fn manifests(&self) -> alloc::vec::Vec<crate::Manifest> {
        self.held.iter().filter_map(Held::manifest).collect()
    }

    /// The manifests with their package ids, as announced.
    pub fn packages(&self) -> alloc::vec::Vec<(crate::Manifest, [u8; 32])> {
        self.held
            .iter()
            .filter_map(|h| Some((h.manifest()?, h.package)))
            .collect()
    }

    /// The first holder that has what is asked.
    pub fn serve(&self, get: &Get) -> Reply {
        for held in &self.held {
            let reply = held.serve(get);
            if !matches!(reply, Reply::Missing(_)) {
                return reply;
            }
        }
        Reply::Missing(*get)
    }
}

/// What the client reports after an answer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Progress {
    /// Keep going: ask `Client::request` next.
    More,
    /// A newer image is signed and valid but auto update is off: tell the owner. `Client::approve`
    /// goes on after the owner confirms.
    Available(Manifest),
    /// Every chunk and the whole image match the signed hashes. The caller has written the chunks
    /// (taken from `Client::take_chunk`) and may now mark the new slot bootable.
    Complete(Manifest),
}

enum Phase {
    Manifest { buf: Vec<u8> },
    Waiting(Manifest),
    List { manifest: Manifest, buf: Vec<u8> },
    Chunks { download: Download, buf: Vec<u8> },
    Done,
}

pub struct Client<'a> {
    policy: Policy<'a>,
    phase: Phase,
    image: [u8; 32],
    manifest: Vec<u8>,
    list: Vec<u8>,
    /// The chunk that was finished and not yet taken for writing.
    ready: Option<Vec<u8>>,
}

impl<'a> Client<'a> {
    /// Asks for the package `package` (`package_id` of its manifest, as announced): the manifest
    /// that arrives must hash to it, and the list and the chunks are asked for under it.
    pub fn new(policy: Policy<'a>, package: [u8; 32]) -> Self {
        Self {
            policy,
            phase: Phase::Manifest { buf: Vec::new() },
            image: package,
            manifest: Vec::new(),
            list: Vec::new(),
            ready: None,
        }
    }

    /// Goes on with an interrupted download: the signed manifest and the hash list that were
    /// kept and the chunks written so far. Everything is checked again (signatures, the policy,
    /// every chunk), so damaged or stale files simply give `None`. The last chunk is always asked
    /// for again, so that the end of a download goes through the normal path. Returns the client
    /// and the octets of `image` that are taken (a whole number of chunks).
    pub fn resume(
        policy: Policy<'a>,
        manifest: &[u8],
        list: &[u8],
        image: &[u8],
    ) -> Option<(Self, usize)> {
        let verdict = evaluate(
            manifest,
            &Policy {
                auto_update: true,
                ..policy
            },
        )
        .ok()?;
        let Verdict::Install(m) = verdict else {
            return None;
        };
        let mut download = Download::new(m, list).ok()?;
        let mut taken = 0;
        while let Some(index) = download.wanted() {
            let len = download.chunk_len(index);
            if index + 1 == m.chunks() || image.len() < taken + len {
                break;
            }
            download.accept(&image[taken..taken + len]).ok()?;
            taken += len;
        }
        Some((
            Self {
                policy,
                phase: Phase::Chunks {
                    download,
                    buf: Vec::new(),
                },
                image: package_id(manifest),
                manifest: manifest.to_vec(),
                list: list.to_vec(),
                ready: None,
            },
            taken,
        ))
    }

    /// Goes on with an interrupted download of a board, which keeps only the signed manifest: the
    /// list is asked for again (it is checked against the manifest), then `skip_stored` takes
    /// the chunks that are already in the slot. Checked like a fresh start; `None` when the
    /// manifest is not worth installing any more.
    pub fn resume_list(policy: Policy<'a>, manifest: &[u8]) -> Option<Self> {
        let verdict = evaluate(
            manifest,
            &Policy {
                auto_update: true,
                ..policy
            },
        )
        .ok()?;
        let Verdict::Install(m) = verdict else {
            return None;
        };
        Some(Self {
            policy,
            phase: Phase::List {
                manifest: m,
                buf: Vec::new(),
            },
            image: package_id(manifest),
            manifest: manifest.to_vec(),
            list: Vec::new(),
            ready: None,
        })
    }

    /// The hash list is in and the chunks are next.
    pub fn in_chunks(&self) -> bool {
        matches!(self.phase, Phase::Chunks { .. })
    }

    /// Takes the chunks that the slot already holds, read through `read(offset, out)`: every
    /// whole chunk that matches its signed hash, the last one never (it goes the normal way).
    /// Returns the octets taken. Only at the start of the chunks.
    pub fn skip_stored(&mut self, read: &mut dyn FnMut(u32, &mut [u8]) -> bool) -> usize {
        let Phase::Chunks { download, .. } = &mut self.phase else {
            return 0;
        };
        let mut taken = 0;
        let mut chunk = alloc::vec![0u8; CHUNK];
        while let Some(index) = download.wanted() {
            let len = download.chunk_len(index);
            if index + 1 == download.manifest().chunks()
                || !read(taken as u32, &mut chunk[..len])
                || download.accept(&chunk[..len]).is_err()
            {
                break;
            }
            taken += len;
        }
        taken
    }

    /// The package this client is fetching (the hash of its signed manifest).
    pub fn package(&self) -> [u8; 32] {
        self.image
    }

    /// The hash list of the image once it is known, to keep for a later resume.
    pub fn list_bytes(&self) -> &[u8] {
        &self.list
    }

    /// The signed manifest once it is known, for serving the image on to others.
    pub fn manifest_bytes(&self) -> &[u8] {
        &self.manifest
    }

    /// The next question for a neighbour, `None` while waiting for the owner or when done.
    pub fn request(&self) -> Option<Get> {
        let (kind, image, index, part) = match &self.phase {
            Phase::Manifest { buf } => (Kind::Manifest, self.image, 0, buf.len() / PART),
            Phase::List { buf, .. } => (Kind::List, self.image, 0, buf.len() / PART),
            Phase::Chunks { download, buf } => {
                if self.ready.is_some() {
                    return None;
                }
                (
                    Kind::Chunk,
                    self.image,
                    download.wanted()?,
                    buf.len() / PART,
                )
            }
            Phase::Waiting(..) | Phase::Done => return None,
        };
        Some(Get {
            kind,
            image,
            index: u16::try_from(index).ok()?,
            part: u16::try_from(part).ok()?,
        })
    }

    /// Up to `n` questions in a row for the object that is being fetched, the one `request`
    /// gives first: a link with delay does not wait for every part. Answers are taken in order
    /// (`on_reply` drops the others), so a lost part costs one wait and the window is asked
    /// again. The manifest is short and its size is not known before its first part: one question.
    pub fn window(&self, n: usize) -> Vec<Get> {
        let Some(first) = self.request() else {
            return Vec::new();
        };
        let total = match &self.phase {
            Phase::List { manifest, .. } => Some(manifest.chunks() * 32),
            Phase::Chunks { download, .. } => {
                download.wanted().map(|index| download.chunk_len(index))
            }
            _ => None,
        };
        let parts = total.map_or(usize::from(first.part) + 1, |t| t.div_ceil(PART));
        let last = parts.min(usize::from(first.part) + n.max(1));
        (usize::from(first.part)..last)
            .filter_map(|part| {
                Some(Get {
                    part: u16::try_from(part).ok()?,
                    ..first
                })
            })
            .collect()
    }

    /// The owner confirmed the image that `Progress::Available` announced.
    pub fn approve(&mut self) {
        if let Phase::Waiting(manifest) = &self.phase {
            let manifest = *manifest;
            self.phase = Phase::List {
                manifest,
                buf: Vec::new(),
            };
        }
    }

    /// The finished chunk, to be written to the new slot; call it after every `Progress::More`
    /// that follows a chunk. The next request is only given once it was taken.
    pub fn take_chunk(&mut self) -> Option<Vec<u8>> {
        self.ready.take()
    }

    pub fn on_reply(&mut self, asked: &Get, reply: &Reply) -> Result<Progress, Error> {
        let Reply::Data {
            kind,
            image,
            index,
            part,
            total,
            bytes,
        } = reply
        else {
            return Err(Error::Malformed);
        };
        // The answer must be the one that was asked for, with the right amount of data.
        if *kind != asked.kind
            || *index != asked.index
            || *part != asked.part
            || *image != asked.image
        {
            return Err(Error::Malformed);
        }
        let next = self.request().ok_or(Error::Malformed)?;
        if asked.kind != next.kind || asked.index != next.index || asked.image != next.image {
            return Err(Error::Malformed);
        }
        // An answer to a question of the window that is not the next part (it came early, or
        // twice) is dropped; the part that is missing is asked for again after a wait.
        if asked.part != next.part {
            return Ok(Progress::More);
        }
        let total = *total as usize;
        let offset = usize::from(*part) * PART;
        if offset >= total || bytes.len() != PART.min(total - offset) {
            return Err(Error::Malformed);
        }
        match &mut self.phase {
            Phase::Manifest { buf } => {
                if total > MAX_MANIFEST {
                    return Err(Error::Malformed);
                }
                buf.extend_from_slice(bytes);
                if buf.len() < total {
                    return Ok(Progress::More);
                }
                let whole = core::mem::take(buf);
                // Only the package that was asked for counts, whoever answers.
                if package_id(&whole) != self.image {
                    return Err(Error::Malformed);
                }
                match evaluate(&whole, &self.policy) {
                    Ok(verdict) => {
                        let (Verdict::Install(manifest) | Verdict::Notify(manifest)) = verdict;
                        self.manifest = whole.clone();
                        if matches!(verdict, Verdict::Install(_)) {
                            self.phase = Phase::List {
                                manifest,
                                buf: Vec::new(),
                            };
                            Ok(Progress::More)
                        } else {
                            self.phase = Phase::Waiting(manifest);
                            Ok(Progress::Available(manifest))
                        }
                    }
                    Err(e) => Err(e),
                }
            }
            Phase::List { manifest, buf } => {
                if total != manifest.chunks() * 32 {
                    return Err(Error::Malformed);
                }
                buf.extend_from_slice(bytes);
                if buf.len() < total {
                    return Ok(Progress::More);
                }
                let list = core::mem::take(buf);
                match Download::new(*manifest, &list) {
                    Ok(download) => {
                        self.list = list;
                        self.phase = Phase::Chunks {
                            download,
                            buf: Vec::new(),
                        };
                        Ok(Progress::More)
                    }
                    // A list that does not match the signed hash: ask again, from the start.
                    Err(e) => Err(e),
                }
            }
            Phase::Chunks { download, buf } => {
                let index = download.wanted().ok_or(Error::Malformed)?;
                if total != download.chunk_len(index) {
                    return Err(Error::Malformed);
                }
                buf.extend_from_slice(bytes);
                if buf.len() < total {
                    return Ok(Progress::More);
                }
                let chunk = core::mem::take(buf);
                // A chunk that does not match its hash is dropped and asked for again.
                download.accept(&chunk)?;
                self.ready = Some(chunk);
                if download.wanted().is_some() {
                    return Ok(Progress::More);
                }
                let manifest = download.manifest();
                match core::mem::replace(&mut self.phase, Phase::Done) {
                    Phase::Chunks { download, .. } => download.finish()?,
                    _ => return Err(Error::Malformed),
                }
                Ok(Progress::Complete(manifest))
            }
            Phase::Waiting(..) | Phase::Done => Err(Error::Malformed),
        }
    }
}
