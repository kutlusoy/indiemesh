//! Bounded application messages over explicitly associated authenticated paths.

use super::{group::Group, Fragment, FragmentError, Layout, Progress, Reassembler, HEADER_LEN};
use im_core::identity::PeerId;

const MARKER: [u8; 4] = *b"IMP1";
pub const GROUP_LEN: usize = 16;
pub const GROUP_HEADER_LEN: usize = MARKER.len() + GROUP_LEN;
pub const MAX_CHUNK: usize = crate::MAX_PLAINTEXT - GROUP_HEADER_LEN - HEADER_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct GroupId([u8; GROUP_LEN]);

impl GroupId {
    /// The caller provisions a fresh random identifier per direction and group lifetime.
    pub fn new(bytes: [u8; GROUP_LEN]) -> Result<Self, FragmentError> {
        if bytes == [0; GROUP_LEN] {
            return Err(FragmentError::InvalidHeader);
        }
        Ok(Self(bytes))
    }

    pub fn generate(entropy: crate::EntropySource) -> Result<Self, crate::EntropyError> {
        let mut bytes = [0; GROUP_LEN];
        entropy(&mut bytes)?;
        Self::new(bytes).map_err(|_| crate::EntropyError)
    }

    pub fn as_bytes(&self) -> &[u8; GROUP_LEN] {
        &self.0
    }
}

pub struct Sender {
    group: GroupId,
    last_id: u64,
}

impl Sender {
    pub fn new(group: GroupId) -> Self {
        Self { group, last_id: 0 }
    }

    /// The group must not be reused after discarding the sender's counter.
    pub fn start<'s, 'm>(
        &'s mut self,
        message: &'m [u8],
        chunk_budget: usize,
    ) -> Result<Outbound<'s, 'm>, FragmentError> {
        if chunk_budget == 0 || chunk_budget > MAX_CHUNK {
            return Err(FragmentError::InvalidLength);
        }
        let id = self
            .last_id
            .checked_add(1)
            .ok_or(FragmentError::IdExhausted)?;
        let layout = Layout::new(id, message.len(), message.len().min(chunk_budget))?;
        self.last_id = id;
        Ok(Outbound {
            group: &self.group,
            message,
            layout,
        })
    }
}

/// Encoded fragments are plaintext until sealed by the selected authenticated carrier.
pub struct Outbound<'s, 'm> {
    group: &'s GroupId,
    message: &'m [u8],
    layout: Layout,
}

impl Outbound<'_, '_> {
    pub fn id(&self) -> u64 {
        self.layout.id
    }

    pub fn count(&self) -> usize {
        self.layout.count()
    }

    pub fn encode(&self, index: usize, output: &mut [u8]) -> Result<usize, FragmentError> {
        let data = &self.message[self.layout.range(index)?];
        let size = GROUP_HEADER_LEN + HEADER_LEN + data.len();
        if output.len() < size {
            return Err(FragmentError::BufferTooSmall);
        }
        let fragment = Fragment {
            layout: self.layout,
            index,
            data,
        };
        output[..MARKER.len()].copy_from_slice(&MARKER);
        output[MARKER.len()..GROUP_HEADER_LEN].copy_from_slice(self.group.as_bytes());
        let n = fragment.encode(&mut output[GROUP_HEADER_LEN..])?;
        Ok(GROUP_HEADER_LEN + n)
    }
}

/// Validate an authenticated record's canonical layout and directional group.
pub fn validate_record(record: &[u8], group: GroupId) -> Result<(), FragmentError> {
    if record.len() < GROUP_HEADER_LEN + HEADER_LEN || record.len() > crate::MAX_PLAINTEXT {
        return Err(FragmentError::InvalidLength);
    }
    if record[..MARKER.len()] != MARKER || record[MARKER.len()..GROUP_HEADER_LEN] != group.0 {
        return Err(FragmentError::InvalidHeader);
    }
    if Fragment::decode(&record[GROUP_HEADER_LEN..])?.layout.chunk > MAX_CHUNK {
        return Err(FragmentError::InvalidHeader);
    }
    Ok(())
}

/// Only pass records authenticated on paths explicitly assigned to this inbound group.
pub struct Receiver<'a> {
    group: GroupId,
    inner: Reassembler<'a>,
}

impl<'a> Receiver<'a> {
    pub fn new(
        group: GroupId,
        buffer: &'a mut [u8],
        timeout_ms: u64,
    ) -> Result<Self, FragmentError> {
        Ok(Self {
            group,
            inner: Reassembler::new(buffer, timeout_ms)?,
        })
    }

    pub fn accept_authenticated(
        &mut self,
        record: &[u8],
        now_ms: u64,
    ) -> Result<Progress<'_>, FragmentError> {
        validate_record(record, self.group)?;
        self.inner.accept(&record[GROUP_HEADER_LEN..], now_ms)
    }

    /// Like `accept_authenticated`, but also requires that the carrying path is the one
    /// bound to this receiver's inbound group.
    pub fn accept_on_path(
        &mut self,
        group: &Group,
        path: (PeerId, PeerId),
        record: &[u8],
        now_ms: u64,
    ) -> Result<Progress<'_>, FragmentError> {
        if group.inbound() != self.group || group.binding() != path {
            return Err(FragmentError::WrongPath);
        }
        self.accept_authenticated(record, now_ms)
    }

    pub fn expire(&mut self, now_ms: u64) -> Result<bool, FragmentError> {
        self.inner.expire(now_ms)
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;

    #[test]
    fn reversed_fragments_and_duplicates_across_paths() {
        let group = GroupId::new([1; GROUP_LEN]).unwrap();
        let mut sender = Sender::new(group);
        let mut storage = [0; 32];
        let mut receiver = Receiver::new(group, &mut storage, 100).unwrap();
        let outbound = sender.start(b"abcdefghij", 4).unwrap();
        let mut record = [0; crate::MAX_PLAINTEXT];
        assert_eq!(outbound.count(), 3);
        let n = outbound.encode(2, &mut record).unwrap();
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 0),
            Ok(Progress::Pending {
                received: 1,
                total: 3
            })
        );
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 1),
            Ok(Progress::Duplicate)
        );
        let n = outbound.encode(0, &mut record).unwrap();
        assert!(matches!(
            receiver.accept_authenticated(&record[..n], 2),
            Ok(Progress::Pending { received: 2, .. })
        ));
        let n = outbound.encode(1, &mut record).unwrap();
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 3),
            Ok(Progress::Complete {
                id: 1,
                message: b"abcdefghij"
            })
        );
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 4),
            Err(FragmentError::Stale)
        );
    }

    #[test]
    fn records_are_accepted_only_on_the_group_path() {
        use crate::fragment::group::{negotiate, ControlPath};
        use im_core::identity::IdentityKey;
        use std::{sync::mpsc::channel, thread, time::Duration, vec::Vec};

        struct Pipe {
            binding: (PeerId, PeerId),
            tx: std::sync::mpsc::Sender<Vec<u8>>,
            rx: std::sync::mpsc::Receiver<Vec<u8>>,
        }
        impl ControlPath for Pipe {
            type Error = ();
            fn binding(&self) -> (PeerId, PeerId) {
                self.binding
            }
            fn send_control(&mut self, data: &[u8]) -> Result<(), ()> {
                self.tx.send(data.to_vec()).map_err(|_| ())
            }
            fn receive_control(&mut self, output: &mut [u8]) -> Result<usize, ()> {
                let data = self
                    .rx
                    .recv_timeout(Duration::from_secs(2))
                    .map_err(|_| ())?;
                output[..data.len()].copy_from_slice(&data);
                Ok(data.len())
            }
        }
        fn entropy(output: &mut [u8]) -> Result<(), crate::EntropyError> {
            static NEXT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
            output.fill(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
            Ok(())
        }

        let id = |seed| {
            IdentityKey::from_seed(&[seed; 32])
                .unwrap()
                .peer_id()
                .unwrap()
        };
        let (a, b, c) = (id(1), id(2), id(3));
        let (to_b, from_a) = channel();
        let (to_a, from_b) = channel();
        let mut left = Pipe {
            binding: (a, b),
            tx: to_b,
            rx: from_b,
        };
        let mut right = Pipe {
            binding: (b, a),
            tx: to_a,
            rx: from_a,
        };
        let responder = thread::spawn(move || negotiate(&mut right, true, None, entropy));
        let sender_group = negotiate(&mut left, false, None, entropy).unwrap();
        let receiver_group = responder.join().unwrap().unwrap();

        let mut sender = Sender::new(sender_group.outbound());
        let outbound = sender.start(b"abcd", 4).unwrap();
        let mut record = [0; crate::MAX_PLAINTEXT];
        let n = outbound.encode(0, &mut record).unwrap();

        let mut storage = [0; 8];
        let mut receiver = Receiver::new(receiver_group.inbound(), &mut storage, 100).unwrap();
        assert_eq!(
            receiver.accept_on_path(&receiver_group, (b, c), &record[..n], 0),
            Err(FragmentError::WrongPath)
        );
        assert_eq!(
            receiver.accept_on_path(&sender_group, (a, b), &record[..n], 0),
            Err(FragmentError::WrongPath)
        );
        assert_eq!(
            receiver.accept_on_path(&receiver_group, (b, a), &record[..n], 0),
            Ok(Progress::Complete {
                id: 1,
                message: b"abcd"
            })
        );
    }

    #[test]
    fn wrong_group_conflict_and_expiry_do_not_deliver() {
        let group = GroupId::new([1; GROUP_LEN]).unwrap();
        let mut sender = Sender::new(group);
        let mut storage = [0; 16];
        let mut receiver = Receiver::new(group, &mut storage, 10).unwrap();
        let outbound = sender.start(b"abcdefgh", 4).unwrap();
        let mut record = [0; crate::MAX_PLAINTEXT];
        let n = outbound.encode(0, &mut record).unwrap();
        record[MARKER.len()] ^= 1;
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 0),
            Err(FragmentError::InvalidHeader)
        );
        record[MARKER.len()] ^= 1;
        assert!(matches!(
            receiver.accept_authenticated(&record[..n], 1),
            Ok(Progress::Pending { .. })
        ));
        record[n - 1] ^= 1;
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 2),
            Err(FragmentError::Conflict)
        );
        let n = outbound.encode(1, &mut record).unwrap();
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 3),
            Err(FragmentError::Stale)
        );
        let second = sender.start(b"12345678", 4).unwrap();
        let n = second.encode(0, &mut record).unwrap();
        assert!(matches!(
            receiver.accept_authenticated(&record[..n], 4),
            Ok(Progress::Pending { .. })
        ));
        assert_eq!(receiver.expire(14), Ok(true));
        let n = second.encode(1, &mut record).unwrap();
        assert_eq!(
            receiver.accept_authenticated(&record[..n], 15),
            Err(FragmentError::Stale)
        );
        drop(receiver);
        assert_eq!(storage, [0; 16]);
    }

    #[test]
    fn short_final_fragment_cannot_adopt_an_oversized_chunk_layout() {
        let group = GroupId::new([2; GROUP_LEN]).unwrap();
        let mut storage = [0; 8];
        let mut receiver = Receiver::new(group, &mut storage, 100).unwrap();
        let mut record = [0; GROUP_HEADER_LEN + HEADER_LEN + 1];
        record[..MARKER.len()].copy_from_slice(&MARKER);
        record[MARKER.len()..GROUP_HEADER_LEN].copy_from_slice(group.as_bytes());
        let layout = Layout::new(1, MAX_CHUNK + 2, MAX_CHUNK + 1).unwrap();
        Fragment {
            layout,
            index: 1,
            data: &[3],
        }
        .encode(&mut record[GROUP_HEADER_LEN..])
        .unwrap();
        assert_eq!(
            receiver.accept_authenticated(&record, 0),
            Err(FragmentError::InvalidHeader)
        );
    }

    #[test]
    fn entropy_failure_and_zero_group_are_rejected() {
        fn fail(_: &mut [u8]) -> Result<(), crate::EntropyError> {
            Err(crate::EntropyError)
        }
        fn zero(output: &mut [u8]) -> Result<(), crate::EntropyError> {
            output.fill(0);
            Ok(())
        }
        assert_eq!(GroupId::generate(fail), Err(crate::EntropyError));
        assert_eq!(GroupId::generate(zero), Err(crate::EntropyError));
    }

    #[test]
    fn canonical_budget_and_header() {
        assert_eq!(MAX_CHUNK, 4044);
        assert_eq!(
            GroupId::new([0; GROUP_LEN]),
            Err(FragmentError::InvalidHeader)
        );
        let group = GroupId::new([7; GROUP_LEN]).unwrap();
        let mut sender = Sender::new(group);
        let data = [42; MAX_CHUNK];
        assert!(matches!(
            sender.start(&data, MAX_CHUNK + 1),
            Err(FragmentError::InvalidLength)
        ));
        let outbound = sender.start(&data, MAX_CHUNK).unwrap();
        let mut record = [0; crate::MAX_PLAINTEXT];
        assert_eq!(outbound.encode(0, &mut record), Ok(record.len()));
        assert_eq!(&record[..4], b"IMP1");
        assert_eq!(&record[4..20], &[7; 16]);
        assert_eq!(&record[20..22], &[b'I', 1]);
    }
}
