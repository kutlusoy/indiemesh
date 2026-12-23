//! Wire formats of routing/routing sections 3, 4 and 6.

use alloc::vec::Vec;
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN, SIGNATURE_LEN};
use sha2::{Digest, Sha256};

pub const DEST_LEN: usize = 16;
pub const HEADER_LEN: usize = 4;
pub const DATA_HEADER_LEN: usize = HEADER_LEN + 2 * DEST_LEN;
pub const ANNOUNCE_BODY_LEN: usize = 2 + PEER_ID_LEN + 4 + 2 + 2 + 8 + SIGNATURE_LEN + 1 + 2 + 2;
pub const ERROR_LEN: usize = HEADER_LEN + DEST_LEN;

const VERSION: u8 = 2;
/// Most leading zero bits an origin may mine for (about 16 million hashes).
pub const MAX_WORK_BITS: u8 = 24;
const KIND_ANNOUNCE: u8 = 1;
const KIND_SERVICES: u8 = 4;
const KIND_TOPIC: u8 = 5;
const TOPIC_LABEL: &[u8] = b"IndieMesh/IM-0051/v1/topic:";
/// Octets of a topic identifier.
pub const TOPIC_LEN: usize = 16;
/// Largest payload of a topic message. A tip (height and block hash) fits,
/// and the frame still fits a 172 octet radio link.
pub const MAX_TOPIC_PAYLOAD: usize = 40;
const SERVICES_LABEL: &[u8] = b"IndieMesh/IM-0051/v1/services:";
/// Octets of a service identifier (applications/interface).
pub const SERVICE_LEN: usize = 16;
/// Most services one record lists. Longer lists use several identities or
/// are looked up on demand.
pub const MAX_SERVICES: usize = 4;
const DEST_LABEL: &[u8] = b"IndieMesh/IM-0034/v1/destination:";
const ANNOUNCE_LABEL: &[u8] = b"IndieMesh/IM-0034/v1/announce:";
const WORK_LABEL: &[u8] = b"IndieMesh/IM-0034/v1/work:";

/// Announcement flags.
pub const FLAG_FORWARDING: u16 = 1;
pub const FLAG_GATEWAY: u16 = 2;
const KNOWN_FLAGS: u16 = FLAG_FORWARDING | FLAG_GATEWAY;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WireError {
    Truncated,
    TrailingBytes,
    UnknownKind,
    /// A kind this version does not implement (path requests).
    Unsupported,
    UnsupportedVersion,
    NonZeroReserved,
    UnknownFlags,
    InvalidIdentity,
    InvalidSignature,
    /// More work was asked for than an origin may mine.
    WorkTooHigh,
    /// A service record lists more services than `MAX_SERVICES`.
    TooManyServices,
    /// A topic payload longer than `MAX_TOPIC_PAYLOAD`.
    PayloadTooLarge,
}

/// Sixteen octet routing handle of an identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct DestId([u8; DEST_LEN]);

impl DestId {
    pub fn of(peer: &PeerId) -> Self {
        Self::of_bytes(peer.as_bytes())
    }

    pub fn of_bytes(peer: &[u8; PEER_ID_LEN]) -> Self {
        let mut hash = Sha256::new();
        hash.update(DEST_LABEL);
        hash.update(peer);
        let mut id = [0; DEST_LEN];
        id.copy_from_slice(&hash.finalize()[..DEST_LEN]);
        Self(id)
    }

    pub fn from_bytes(bytes: [u8; DEST_LEN]) -> Self {
        Self(bytes)
    }

    pub fn as_bytes(&self) -> &[u8; DEST_LEN] {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Announcement {
    /// The encoded identity. Decoding checks the length only: the key is
    /// validated when the signature is verified, so frames that fail the
    /// cheap checks cost no public key operation.
    pub identity: [u8; PEER_ID_LEN],
    pub sequence: u32,
    /// Seconds the information stays valid, counted from receipt.
    pub lifetime: u16,
    pub flags: u16,
    /// Chosen by the origin so that `work` reaches the bits it wants.
    pub nonce: u64,
    pub signature: [u8; SIGNATURE_LEN],
    pub hops: u8,
    pub metric: u16,
    pub path_mtu: u16,
}

impl Announcement {
    /// A fresh announcement of the signer's own identity at distance zero.
    pub fn sign(
        identity: &IdentityKey,
        sequence: u32,
        lifetime: u16,
        flags: u16,
    ) -> Result<Self, WireError> {
        Self::sign_with_work(identity, sequence, lifetime, flags, 0)
    }

    /// Like `sign`, after searching a nonce whose work is at least `bits`
    /// (routing/routing section 8.1). The search takes about `2^bits` hashes.
    pub fn sign_with_work(
        identity: &IdentityKey,
        sequence: u32,
        lifetime: u16,
        flags: u16,
        bits: u8,
    ) -> Result<Self, WireError> {
        if bits > MAX_WORK_BITS {
            return Err(WireError::WorkTooHigh);
        }
        let peer = identity.peer_id().map_err(|_| WireError::InvalidIdentity)?;
        let mut announcement = Self {
            identity: *peer.as_bytes(),
            sequence,
            lifetime,
            flags,
            nonce: 0,
            signature: [0; SIGNATURE_LEN],
            hops: 0,
            metric: 0,
            path_mtu: u16::MAX,
        };
        while announcement.work() < bits {
            announcement.nonce += 1;
        }
        announcement.signature = identity.sign(&announcement.signed_bytes());
        Ok(announcement)
    }

    /// Leading zero bits of the hash over the signed fields: the work the
    /// origin spent on this announcement. Anyone can check it with one hash.
    pub fn work(&self) -> u8 {
        let mut hash = Sha256::new();
        hash.update(WORK_LABEL);
        hash.update(&self.signed_bytes()[ANNOUNCE_LABEL.len()..]);
        let digest = hash.finalize();
        let mut bits = 0u8;
        for byte in digest.iter() {
            if *byte == 0 {
                bits = bits.saturating_add(8);
            } else {
                bits = bits.saturating_add(byte.leading_zeros() as u8);
                break;
            }
        }
        bits
    }

    fn signed_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(ANNOUNCE_LABEL.len() + 2 + PEER_ID_LEN + 8);
        out.extend_from_slice(ANNOUNCE_LABEL);
        out.extend_from_slice(&[VERSION, KIND_ANNOUNCE]);
        out.extend_from_slice(&self.identity);
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&self.lifetime.to_be_bytes());
        out.extend_from_slice(&self.flags.to_be_bytes());
        out.extend_from_slice(&self.nonce.to_be_bytes());
        out
    }

    /// Checks the signature of the destination's own key. This is the only
    /// public key operation of the routing layer.
    pub fn verify(&self) -> Result<(), WireError> {
        let peer = PeerId::decode(&self.identity).map_err(|_| WireError::InvalidIdentity)?;
        peer.verify(&self.signed_bytes(), &self.signature)
            .map_err(|_| WireError::InvalidSignature)
    }

    pub fn dest(&self) -> DestId {
        DestId::of_bytes(&self.identity)
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&[VERSION, KIND_ANNOUNCE]);
        out.extend_from_slice(&self.identity);
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&self.lifetime.to_be_bytes());
        out.extend_from_slice(&self.flags.to_be_bytes());
        out.extend_from_slice(&self.nonce.to_be_bytes());
        out.extend_from_slice(&self.signature);
        out.push(self.hops);
        out.extend_from_slice(&self.metric.to_be_bytes());
        out.extend_from_slice(&self.path_mtu.to_be_bytes());
    }

    fn decode_body(body: &[u8]) -> Result<Self, WireError> {
        if body.len() < ANNOUNCE_BODY_LEN {
            return Err(WireError::Truncated);
        }
        if body.len() > ANNOUNCE_BODY_LEN {
            return Err(WireError::TrailingBytes);
        }
        if body[0] != VERSION {
            return Err(WireError::UnsupportedVersion);
        }
        if body[1] != KIND_ANNOUNCE {
            return Err(WireError::UnknownKind);
        }
        let mut at = 2;
        let mut identity = [0; PEER_ID_LEN];
        identity.copy_from_slice(&body[at..at + PEER_ID_LEN]);
        at += PEER_ID_LEN;
        let sequence = u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        at += 4;
        let lifetime = u16::from_be_bytes([body[at], body[at + 1]]);
        at += 2;
        let flags = u16::from_be_bytes([body[at], body[at + 1]]);
        at += 2;
        if flags & !KNOWN_FLAGS != 0 {
            return Err(WireError::UnknownFlags);
        }
        let mut nonce = [0; 8];
        nonce.copy_from_slice(&body[at..at + 8]);
        let nonce = u64::from_be_bytes(nonce);
        at += 8;
        let mut signature = [0; SIGNATURE_LEN];
        signature.copy_from_slice(&body[at..at + SIGNATURE_LEN]);
        at += SIGNATURE_LEN;
        let hops = body[at];
        let metric = u16::from_be_bytes([body[at + 1], body[at + 2]]);
        let path_mtu = u16::from_be_bytes([body[at + 3], body[at + 4]]);
        Ok(Self {
            identity,
            sequence,
            lifetime,
            flags,
            nonce,
            signature,
            hops,
            metric,
            path_mtu,
        })
    }
}

/// A signed list of the services an identity offers (applications/programs section 3):
/// hashed service identifiers only, so a name can be tested but not listed.
/// It is separate from the announcement so that a link too small for it
/// still carries the routing announcement.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ServiceRecord {
    pub identity: [u8; PEER_ID_LEN],
    pub sequence: u32,
    /// Seconds the record stays valid, counted from receipt.
    pub lifetime: u16,
    pub count: u8,
    pub services: [[u8; SERVICE_LEN]; MAX_SERVICES],
    pub signature: [u8; SIGNATURE_LEN],
    pub hops: u8,
}

impl ServiceRecord {
    /// Octets of the frame for `count` services.
    pub fn frame_len(count: usize) -> usize {
        HEADER_LEN + 2 + PEER_ID_LEN + 4 + 2 + 1 + count * SERVICE_LEN + SIGNATURE_LEN + 1
    }

    /// Signs the record of the signer's own identity at distance zero.
    pub fn sign(
        identity: &IdentityKey,
        sequence: u32,
        lifetime: u16,
        services: &[[u8; SERVICE_LEN]],
    ) -> Result<Self, WireError> {
        if services.len() > MAX_SERVICES {
            return Err(WireError::TooManyServices);
        }
        let peer = identity.peer_id().map_err(|_| WireError::InvalidIdentity)?;
        let mut list = [[0; SERVICE_LEN]; MAX_SERVICES];
        list[..services.len()].copy_from_slice(services);
        let mut record = Self {
            identity: *peer.as_bytes(),
            sequence,
            lifetime,
            count: services.len() as u8,
            services: list,
            signature: [0; SIGNATURE_LEN],
            hops: 0,
        };
        record.signature = identity.sign(&record.signed_bytes());
        Ok(record)
    }

    pub fn dest(&self) -> DestId {
        DestId::of_bytes(&self.identity)
    }

    pub fn offered(&self) -> &[[u8; SERVICE_LEN]] {
        &self.services[..usize::from(self.count)]
    }

    fn signed_bytes(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(
            SERVICES_LABEL.len() + 2 + PEER_ID_LEN + 7 + MAX_SERVICES * SERVICE_LEN,
        );
        out.extend_from_slice(SERVICES_LABEL);
        out.extend_from_slice(&[VERSION, KIND_SERVICES]);
        out.extend_from_slice(&self.identity);
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&self.lifetime.to_be_bytes());
        out.push(self.count);
        for service in self.offered() {
            out.extend_from_slice(service);
        }
        out
    }

    /// Checks the signature of the offering identity's own key.
    pub fn verify(&self) -> Result<(), WireError> {
        let peer = PeerId::decode(&self.identity).map_err(|_| WireError::InvalidIdentity)?;
        peer.verify(&self.signed_bytes(), &self.signature)
            .map_err(|_| WireError::InvalidSignature)
    }

    fn encode_body(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&[VERSION, KIND_SERVICES]);
        out.extend_from_slice(&self.identity);
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.extend_from_slice(&self.lifetime.to_be_bytes());
        out.push(self.count);
        for service in self.offered() {
            out.extend_from_slice(service);
        }
        out.extend_from_slice(&self.signature);
        out.push(self.hops);
    }

    fn decode_body(body: &[u8]) -> Result<Self, WireError> {
        let fixed = 2 + PEER_ID_LEN + 4 + 2 + 1;
        if body.len() < fixed + SIGNATURE_LEN + 1 {
            return Err(WireError::Truncated);
        }
        if body[0] != VERSION {
            return Err(WireError::UnsupportedVersion);
        }
        if body[1] != KIND_SERVICES {
            return Err(WireError::UnknownKind);
        }
        let mut at = 2;
        let mut identity = [0; PEER_ID_LEN];
        identity.copy_from_slice(&body[at..at + PEER_ID_LEN]);
        at += PEER_ID_LEN;
        let sequence = u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        at += 4;
        let lifetime = u16::from_be_bytes([body[at], body[at + 1]]);
        at += 2;
        let count = usize::from(body[at]);
        at += 1;
        if count > MAX_SERVICES {
            return Err(WireError::TooManyServices);
        }
        let need = fixed + count * SERVICE_LEN + SIGNATURE_LEN + 1;
        if body.len() < need {
            return Err(WireError::Truncated);
        }
        if body.len() > need {
            return Err(WireError::TrailingBytes);
        }
        let mut services = [[0; SERVICE_LEN]; MAX_SERVICES];
        for service in services.iter_mut().take(count) {
            service.copy_from_slice(&body[at..at + SERVICE_LEN]);
            at += SERVICE_LEN;
        }
        let mut signature = [0; SIGNATURE_LEN];
        signature.copy_from_slice(&body[at..at + SIGNATURE_LEN]);
        at += SIGNATURE_LEN;
        Ok(Self {
            identity,
            sequence,
            lifetime,
            count: count as u8,
            services,
            signature,
            hops: body[at],
        })
    }
}

/// A signed message on a topic (applications/programs section 6). The publisher's own
/// key signs it, so relays and subscribers can check who published it and
/// that it was not changed; the hop limit is the only unsigned field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TopicMessage {
    pub publisher: [u8; PEER_ID_LEN],
    pub topic: [u8; TOPIC_LEN],
    pub sequence: u32,
    pub len: u8,
    pub payload: [u8; MAX_TOPIC_PAYLOAD],
    pub signature: [u8; SIGNATURE_LEN],
}

impl TopicMessage {
    pub fn frame_len(payload: usize) -> usize {
        HEADER_LEN + 2 + PEER_ID_LEN + TOPIC_LEN + 4 + 1 + payload + SIGNATURE_LEN
    }

    pub fn sign(
        identity: &IdentityKey,
        topic: [u8; TOPIC_LEN],
        sequence: u32,
        payload: &[u8],
    ) -> Result<Self, WireError> {
        if payload.len() > MAX_TOPIC_PAYLOAD {
            return Err(WireError::PayloadTooLarge);
        }
        let peer = identity.peer_id().map_err(|_| WireError::InvalidIdentity)?;
        let mut data = [0; MAX_TOPIC_PAYLOAD];
        data[..payload.len()].copy_from_slice(payload);
        let mut message = Self {
            publisher: *peer.as_bytes(),
            topic,
            sequence,
            len: payload.len() as u8,
            payload: data,
            signature: [0; SIGNATURE_LEN],
        };
        message.signature = identity.sign(&message.signed_bytes());
        Ok(message)
    }

    pub fn payload(&self) -> &[u8] {
        &self.payload[..usize::from(self.len)]
    }

    pub fn publisher_id(&self) -> DestId {
        DestId::of_bytes(&self.publisher)
    }

    /// Identifies the message for duplicate suppression: the start of its
    /// signature, which differs for every publisher, topic, sequence and payload.
    pub fn id(&self) -> [u8; 16] {
        let mut id = [0; 16];
        id.copy_from_slice(&self.signature[..16]);
        id
    }

    fn signed_bytes(&self) -> Vec<u8> {
        let mut out =
            Vec::with_capacity(TOPIC_LABEL.len() + 2 + PEER_ID_LEN + 21 + MAX_TOPIC_PAYLOAD);
        out.extend_from_slice(TOPIC_LABEL);
        out.extend_from_slice(&[VERSION, KIND_TOPIC]);
        out.extend_from_slice(&self.publisher);
        out.extend_from_slice(&self.topic);
        out.extend_from_slice(&self.sequence.to_be_bytes());
        out.push(self.len);
        out.extend_from_slice(self.payload());
        out
    }

    pub fn verify(&self) -> Result<(), WireError> {
        let peer = PeerId::decode(&self.publisher).map_err(|_| WireError::InvalidIdentity)?;
        peer.verify(&self.signed_bytes(), &self.signature)
            .map_err(|_| WireError::InvalidSignature)
    }

    fn decode_body(body: &[u8]) -> Result<Self, WireError> {
        let fixed = 2 + PEER_ID_LEN + TOPIC_LEN + 4 + 1;
        if body.len() < fixed + SIGNATURE_LEN {
            return Err(WireError::Truncated);
        }
        if body[0] != VERSION {
            return Err(WireError::UnsupportedVersion);
        }
        if body[1] != KIND_TOPIC {
            return Err(WireError::UnknownKind);
        }
        let mut at = 2;
        let mut publisher = [0; PEER_ID_LEN];
        publisher.copy_from_slice(&body[at..at + PEER_ID_LEN]);
        at += PEER_ID_LEN;
        let mut topic = [0; TOPIC_LEN];
        topic.copy_from_slice(&body[at..at + TOPIC_LEN]);
        at += TOPIC_LEN;
        let sequence = u32::from_be_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        at += 4;
        let len = usize::from(body[at]);
        at += 1;
        if len > MAX_TOPIC_PAYLOAD {
            return Err(WireError::PayloadTooLarge);
        }
        if body.len() < at + len + SIGNATURE_LEN {
            return Err(WireError::Truncated);
        }
        if body.len() > at + len + SIGNATURE_LEN {
            return Err(WireError::TrailingBytes);
        }
        let mut payload = [0; MAX_TOPIC_PAYLOAD];
        payload[..len].copy_from_slice(&body[at..at + len]);
        at += len;
        let mut signature = [0; SIGNATURE_LEN];
        signature.copy_from_slice(&body[at..]);
        Ok(Self {
            publisher,
            topic,
            sequence,
            len: len as u8,
            payload,
            signature,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Frame<'a> {
    Data {
        hop_limit: u8,
        destination: DestId,
        source: DestId,
        payload: &'a [u8],
    },
    /// `hop_limit` bounds how far the announcement is flooded.
    Announce {
        hop_limit: u8,
        announcement: Announcement,
    },
    /// The destination has no feasible route at the sender of this frame.
    Error { destination: DestId },
    /// `hop_limit` bounds how far the record is flooded (applications/programs).
    Services {
        hop_limit: u8,
        record: ServiceRecord,
    },
    Topic {
        hop_limit: u8,
        message: TopicMessage,
    },
}

pub fn encode_data(
    hop_limit: u8,
    destination: &DestId,
    source: &DestId,
    payload: &[u8],
) -> Vec<u8> {
    let mut out = Vec::with_capacity(DATA_HEADER_LEN + payload.len());
    out.extend_from_slice(&[0, hop_limit, 0, 0]);
    out.extend_from_slice(destination.as_bytes());
    out.extend_from_slice(source.as_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn encode_announce(hop_limit: u8, announcement: &Announcement) -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER_LEN + ANNOUNCE_BODY_LEN);
    out.extend_from_slice(&[KIND_ANNOUNCE, hop_limit, 0, 0]);
    announcement.encode_body(&mut out);
    out
}

pub fn encode_services(hop_limit: u8, record: &ServiceRecord) -> Vec<u8> {
    let mut out = Vec::with_capacity(ServiceRecord::frame_len(usize::from(record.count)));
    out.extend_from_slice(&[KIND_SERVICES, hop_limit, 0, 0]);
    record.encode_body(&mut out);
    out
}

pub fn encode_topic(hop_limit: u8, message: &TopicMessage) -> Vec<u8> {
    let mut out = Vec::with_capacity(TopicMessage::frame_len(message.payload().len()));
    out.extend_from_slice(&[KIND_TOPIC, hop_limit, 0, 0, VERSION, KIND_TOPIC]);
    out.extend_from_slice(&message.publisher);
    out.extend_from_slice(&message.topic);
    out.extend_from_slice(&message.sequence.to_be_bytes());
    out.push(message.len);
    out.extend_from_slice(message.payload());
    out.extend_from_slice(&message.signature);
    out
}

pub fn encode_error(destination: &DestId) -> Vec<u8> {
    let mut out = Vec::with_capacity(ERROR_LEN);
    out.extend_from_slice(&[3, 1, 0, 0]);
    out.extend_from_slice(destination.as_bytes());
    out
}

fn dest_at(bytes: &[u8], at: usize) -> DestId {
    let mut id = [0; DEST_LEN];
    id.copy_from_slice(&bytes[at..at + DEST_LEN]);
    DestId(id)
}

pub fn decode(frame: &[u8]) -> Result<Frame<'_>, WireError> {
    if frame.len() < HEADER_LEN {
        return Err(WireError::Truncated);
    }
    if frame[2] != 0 || frame[3] != 0 {
        return Err(WireError::NonZeroReserved);
    }
    let hop_limit = frame[1];
    match frame[0] {
        0 => {
            if frame.len() < DATA_HEADER_LEN {
                return Err(WireError::Truncated);
            }
            Ok(Frame::Data {
                hop_limit,
                destination: dest_at(frame, HEADER_LEN),
                source: dest_at(frame, HEADER_LEN + DEST_LEN),
                payload: &frame[DATA_HEADER_LEN..],
            })
        }
        KIND_ANNOUNCE => Ok(Frame::Announce {
            hop_limit,
            announcement: Announcement::decode_body(&frame[HEADER_LEN..])?,
        }),
        2 => Err(WireError::Unsupported),
        3 => {
            if frame.len() < ERROR_LEN {
                return Err(WireError::Truncated);
            }
            if frame.len() > ERROR_LEN {
                return Err(WireError::TrailingBytes);
            }
            Ok(Frame::Error {
                destination: dest_at(frame, HEADER_LEN),
            })
        }
        KIND_SERVICES => Ok(Frame::Services {
            hop_limit,
            record: ServiceRecord::decode_body(&frame[HEADER_LEN..])?,
        }),
        KIND_TOPIC => Ok(Frame::Topic {
            hop_limit,
            message: TopicMessage::decode_body(&frame[HEADER_LEN..])?,
        }),
        _ => Err(WireError::UnknownKind),
    }
}

#[cfg(test)]
mod tests;
