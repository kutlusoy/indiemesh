use crate::datagram::{self, DatagramError, Session};
use im_core::identity::PeerId;
use zeroize::Zeroize;

pub mod group;
pub mod multipath;
pub mod reliable;

pub const HEADER_LEN: usize = 16;
pub const MAX_MESSAGE: usize = u16::MAX as usize;
pub const MAX_FRAGMENTS: usize = 256;
const MAGIC: [u8; 2] = [b'I', 1];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FragmentError {
    InvalidLength,
    InvalidHeader,
    InvalidIndex,
    BufferTooSmall,
    TooManyFragments,
    IdExhausted,
    Stale,
    Busy,
    Conflict,
    InvalidTime,
    WrongPath,
    Datagram(DatagramError),
}

impl From<DatagramError> for FragmentError {
    fn from(error: DatagramError) -> Self {
        Self::Datagram(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Layout {
    id: u64,
    total: usize,
    chunk: usize,
}

impl Layout {
    fn new(id: u64, total: usize, chunk: usize) -> Result<Self, FragmentError> {
        if id == 0
            || total == 0
            || total > MAX_MESSAGE
            || chunk == 0
            || chunk > total
            || chunk > datagram::MAX_PLAINTEXT - HEADER_LEN
        {
            return Err(FragmentError::InvalidHeader);
        }
        let layout = Self { id, total, chunk };
        if layout.count() > MAX_FRAGMENTS {
            return Err(FragmentError::TooManyFragments);
        }
        Ok(layout)
    }

    fn count(self) -> usize {
        self.total.div_ceil(self.chunk)
    }

    fn range(self, index: usize) -> Result<core::ops::Range<usize>, FragmentError> {
        if index >= self.count() {
            return Err(FragmentError::InvalidIndex);
        }
        let start = index * self.chunk;
        Ok(start..(start + self.chunk).min(self.total))
    }
}

struct Fragment<'a> {
    layout: Layout,
    index: usize,
    data: &'a [u8],
}

impl<'a> Fragment<'a> {
    fn decode(input: &'a [u8]) -> Result<Self, FragmentError> {
        if input.len() < HEADER_LEN || input.len() > datagram::MAX_PLAINTEXT {
            return Err(FragmentError::InvalidLength);
        }
        if input[..2] != MAGIC {
            return Err(FragmentError::InvalidHeader);
        }
        let id = u64::from_be_bytes(input[2..10].try_into().unwrap());
        let total = u16::from_be_bytes([input[10], input[11]]) as usize;
        let chunk = u16::from_be_bytes([input[12], input[13]]) as usize;
        let index = u16::from_be_bytes([input[14], input[15]]) as usize;
        let layout = Layout::new(id, total, chunk)?;
        if input.len() - HEADER_LEN != layout.range(index)?.len() {
            return Err(FragmentError::InvalidLength);
        }
        Ok(Self {
            layout,
            index,
            data: &input[HEADER_LEN..],
        })
    }

    fn encode(&self, out: &mut [u8]) -> Result<usize, FragmentError> {
        let n = HEADER_LEN + self.data.len();
        if out.len() < n {
            return Err(FragmentError::BufferTooSmall);
        }
        out[..2].copy_from_slice(&MAGIC);
        out[2..10].copy_from_slice(&self.layout.id.to_be_bytes());
        out[10..12].copy_from_slice(&(self.layout.total as u16).to_be_bytes());
        out[12..14].copy_from_slice(&(self.layout.chunk as u16).to_be_bytes());
        out[14..16].copy_from_slice(&(self.index as u16).to_be_bytes());
        out[HEADER_LEN..n].copy_from_slice(self.data);
        Ok(n)
    }
}

struct Active {
    layout: Layout,
    seen: [u64; MAX_FRAGMENTS / 64],
    count: usize,
    deadline: u64,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Progress<'a> {
    Pending { received: usize, total: usize },
    Duplicate,
    Complete { id: u64, message: &'a [u8] },
}

struct Reassembler<'a> {
    buffer: &'a mut [u8],
    active: Option<Active>,
    highest: u64,
    occupied: usize,
    timeout_ms: u64,
    last_now: u64,
}

impl<'a> Reassembler<'a> {
    fn validate(buffer_len: usize, timeout_ms: u64) -> Result<(), FragmentError> {
        if timeout_ms == 0 {
            return Err(FragmentError::InvalidTime);
        }
        if !(1..=MAX_MESSAGE).contains(&buffer_len) {
            return Err(FragmentError::InvalidLength);
        }
        Ok(())
    }

    fn new(buffer: &'a mut [u8], timeout_ms: u64) -> Result<Self, FragmentError> {
        Self::validate(buffer.len(), timeout_ms)?;
        Ok(Self {
            buffer,
            active: None,
            highest: 0,
            occupied: 0,
            timeout_ms,
            last_now: 0,
        })
    }

    fn clear(&mut self) {
        self.buffer[..self.occupied].zeroize();
        self.occupied = 0;
        self.active = None;
    }

    fn expire(&mut self, now_ms: u64) -> Result<bool, FragmentError> {
        if now_ms < self.last_now {
            return Err(FragmentError::InvalidTime);
        }
        self.last_now = now_ms;
        let expired = self.active.as_ref().is_some_and(|a| now_ms >= a.deadline);
        if expired || self.active.is_none() {
            self.clear();
        }
        Ok(expired)
    }

    fn accept(&mut self, input: &[u8], now_ms: u64) -> Result<Progress<'_>, FragmentError> {
        self.expire(now_ms)?;
        let fragment = Fragment::decode(input)?;
        let layout = fragment.layout;
        if let Some(active) = &self.active {
            if layout.id != active.layout.id {
                return Err(if layout.id <= self.highest {
                    FragmentError::Stale
                } else {
                    FragmentError::Busy
                });
            }
            if layout != active.layout {
                self.clear();
                return Err(FragmentError::Conflict);
            }
        } else {
            if layout.id <= self.highest {
                return Err(FragmentError::Stale);
            }
            if layout.total > self.buffer.len() {
                return Err(FragmentError::BufferTooSmall);
            }
            let deadline = now_ms
                .checked_add(self.timeout_ms)
                .ok_or(FragmentError::InvalidTime)?;
            self.highest = layout.id;
            self.occupied = layout.total;
            self.active = Some(Active {
                layout,
                seen: [0; MAX_FRAGMENTS / 64],
                count: 0,
                deadline,
            });
        }
        let active = self.active.as_mut().unwrap();
        let range = layout.range(fragment.index)?;
        let word = fragment.index / 64;
        let mask = 1u64 << (fragment.index % 64);
        if active.seen[word] & mask != 0 {
            if self.buffer[range] == *fragment.data {
                return Ok(Progress::Duplicate);
            }
            self.clear();
            return Err(FragmentError::Conflict);
        }
        self.buffer[range].copy_from_slice(fragment.data);
        active.seen[word] |= mask;
        active.count += 1;
        if active.count == layout.count() {
            self.active = None;
            Ok(Progress::Complete {
                id: layout.id,
                message: &self.buffer[..layout.total],
            })
        } else {
            Ok(Progress::Pending {
                received: active.count,
                total: layout.count(),
            })
        }
    }
}

impl Drop for Reassembler<'_> {
    fn drop(&mut self) {
        self.clear();
    }
}

/// Exclusive fragmented-message mode for one fresh authenticated association.
pub struct MessageSession<'a> {
    session: Session,
    receiver: Reassembler<'a>,
    last_id: u64,
}

impl<'a> MessageSession<'a> {
    /// Validate local reassembly settings before establishing an association.
    pub fn validate(buffer_len: usize, timeout_ms: u64) -> Result<(), FragmentError> {
        Reassembler::validate(buffer_len, timeout_ms)
    }

    pub fn new(
        session: Session,
        buffer: &'a mut [u8],
        timeout_ms: u64,
    ) -> Result<Self, FragmentError> {
        if !session.is_fragmented() {
            return Err(DatagramError::WrongProfile.into());
        }
        Ok(Self {
            session,
            receiver: Reassembler::new(buffer, timeout_ms)?,
            last_id: 0,
        })
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn start<'s, 'm>(
        &'s mut self,
        message: &'m [u8],
        mtu: usize,
    ) -> Result<Outbound<'s, 'm>, FragmentError> {
        let budget = datagram::payload_limit(mtu)
            .and_then(|n| n.checked_sub(HEADER_LEN))
            .ok_or(FragmentError::InvalidLength)?;
        let id = self
            .last_id
            .checked_add(1)
            .ok_or(FragmentError::IdExhausted)?;
        let layout = Layout::new(id, message.len(), message.len().min(budget))?;
        self.last_id = id;
        Ok(Outbound {
            session: &mut self.session,
            message,
            layout,
            mtu,
        })
    }

    pub fn receive(
        &mut self,
        record: &[u8],
        scratch: &mut [u8],
        now_ms: u64,
    ) -> Result<Progress<'_>, FragmentError> {
        self.receiver.expire(now_ms)?;
        let n = self.session.open_record(record, scratch)?;
        let result = self.receiver.accept(&scratch[..n], now_ms);
        scratch[..n].zeroize();
        result
    }

    pub fn expire(&mut self, now_ms: u64) -> Result<bool, FragmentError> {
        self.receiver.expire(now_ms)
    }
}

pub struct Outbound<'s, 'm> {
    session: &'s mut Session,
    message: &'m [u8],
    layout: Layout,
    mtu: usize,
}

impl Outbound<'_, '_> {
    pub fn id(&self) -> u64 {
        self.layout.id
    }

    pub fn count(&self) -> usize {
        self.layout.count()
    }

    pub fn seal(
        &mut self,
        index: usize,
        scratch: &mut [u8],
        record: &mut [u8],
    ) -> Result<usize, FragmentError> {
        let fragment = Fragment {
            layout: self.layout,
            index,
            data: &self.message[self.layout.range(index)?],
        };
        let n = fragment.encode(scratch)?;
        let result = self.session.seal_record(&scratch[..n], self.mtu, record);
        scratch[..n].zeroize();
        Ok(result?)
    }
}

#[cfg(test)]
mod tests;
