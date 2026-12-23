use super::{
    datagram, DatagramError, Fragment, FragmentError, Layout, Progress, Reassembler, Session,
    HEADER_LEN, MAX_MESSAGE,
};
use im_core::identity::PeerId;
use zeroize::Zeroize;

pub const ACK_LEN: usize = 18;
pub const MAX_WINDOW: usize = 16;
pub const MAX_ATTEMPTS: u8 = 16;
const ACK_MAGIC: [u8; 2] = [b'I', 2];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Config {
    pub mtu: usize,
    pub window: usize,
    pub min_interval_ms: u64,
    pub retry_ms: u64,
    pub send_timeout_ms: u64,
    pub receive_timeout_ms: u64,
    pub max_attempts: u8,
}

impl Config {
    fn validate(self) -> Result<(), Error> {
        if !(datagram::OVERHEAD + ACK_LEN..=datagram::MAX_RECORD).contains(&self.mtu)
            || !(1..=MAX_WINDOW).contains(&self.window)
            || self.min_interval_ms == 0
            || self.retry_ms < self.min_interval_ms
            || self.send_timeout_ms <= self.retry_ms
            || self.receive_timeout_ms == 0
            || !(1..=MAX_ATTEMPTS).contains(&self.max_attempts)
        {
            return Err(Error::InvalidConfig);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidConfig,
    InvalidAck,
    Busy,
    AssociationFailed,
    Fragment(FragmentError),
}

impl From<FragmentError> for Error {
    fn from(error: FragmentError) -> Self {
        Self::Fragment(error)
    }
}

impl From<DatagramError> for Error {
    fn from(error: DatagramError) -> Self {
        Self::Fragment(error.into())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendStatus {
    Idle,
    Sending(u64),
    Delivered(u64),
    Failed(u64),
}

#[derive(Debug, Eq, PartialEq)]
pub enum Event<'a> {
    Data(Progress<'a>),
    Ack,
    Retired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Ack {
    layout: Layout,
    base: usize,
    mask: u16,
}

impl Ack {
    fn complete(layout: Layout) -> Self {
        Self {
            layout,
            base: layout.count(),
            mask: 0,
        }
    }

    fn from_seen(layout: Layout, seen: [u64; 4]) -> Self {
        let has = |i: usize| (seen[i / 64] >> (i % 64)) & 1 != 0;
        let base = (0..layout.count())
            .find(|&i| !has(i))
            .unwrap_or(layout.count());
        let mut mask = 0u16;
        for i in base..(base + MAX_WINDOW).min(layout.count()) {
            if has(i) {
                mask |= 1 << (i - base);
            }
        }
        Self { layout, base, mask }
    }

    fn decode(input: &[u8]) -> Result<Self, Error> {
        if input.len() != ACK_LEN || input[..2] != ACK_MAGIC {
            return Err(Error::InvalidAck);
        }
        let id = u64::from_be_bytes(input[2..10].try_into().unwrap());
        let total = u16::from_be_bytes([input[10], input[11]]) as usize;
        let chunk = u16::from_be_bytes([input[12], input[13]]) as usize;
        let base = u16::from_be_bytes([input[14], input[15]]) as usize;
        let mask = u16::from_be_bytes([input[16], input[17]]);
        let layout = Layout::new(id, total, chunk).map_err(|_| Error::InvalidAck)?;
        if base > layout.count() || mask & 1 != 0 {
            return Err(Error::InvalidAck);
        }
        for i in 0..MAX_WINDOW {
            if mask & (1 << i) != 0 && base + i >= layout.count() {
                return Err(Error::InvalidAck);
            }
        }
        Ok(Self { layout, base, mask })
    }

    fn encode(self) -> [u8; ACK_LEN] {
        let mut out = [0; ACK_LEN];
        out[..2].copy_from_slice(&ACK_MAGIC);
        out[2..10].copy_from_slice(&self.layout.id.to_be_bytes());
        out[10..12].copy_from_slice(&(self.layout.total as u16).to_be_bytes());
        out[12..14].copy_from_slice(&(self.layout.chunk as u16).to_be_bytes());
        out[14..16].copy_from_slice(&(self.base as u16).to_be_bytes());
        out[16..18].copy_from_slice(&self.mask.to_be_bytes());
        out
    }

    fn acknowledges(self, index: usize) -> bool {
        index < self.base
            || (index - self.base < MAX_WINDOW && self.mask & (1 << (index - self.base)) != 0)
    }
}

#[derive(Clone, Copy, Default)]
struct Slot {
    attempts: u8,
    acked: bool,
    retry_at: u64,
}

struct Flight {
    layout: Layout,
    base: usize,
    next: usize,
    slots: [Slot; MAX_WINDOW],
    deadline: u64,
}

impl Flight {
    fn apply(&mut self, ack: Ack) -> Result<bool, Error> {
        if ack.layout != self.layout || ack.base > self.next {
            return Err(Error::InvalidAck);
        }
        for i in 0..MAX_WINDOW {
            if ack.mask & (1 << i) != 0 && ack.base + i >= self.next {
                return Err(Error::InvalidAck);
            }
        }
        if ack.base == self.layout.count() {
            return Ok(true);
        }
        for index in self.base..self.next {
            if ack.acknowledges(index) {
                self.slots[index % MAX_WINDOW].acked = true;
            }
        }
        while self.base < self.next && self.slots[self.base % MAX_WINDOW].acked {
            self.slots[self.base % MAX_WINDOW] = Slot::default();
            self.base += 1;
        }
        Ok(false)
    }
}

/// One bounded, bidirectional reliable-message association.
pub struct ReliableSession<'a> {
    session: Session,
    receiver: Reassembler<'a>,
    send_buffer: &'a mut [u8],
    flight: Option<Flight>,
    status: SendStatus,
    config: Config,
    last_id: u64,
    last_now: u64,
    next_emit: u64,
    pending_ack: Option<Ack>,
    completed: Option<Layout>,
}

impl<'a> ReliableSession<'a> {
    /// Validate local settings and buffer lengths before establishing an association.
    pub fn validate(
        config: Config,
        send_buffer_len: usize,
        receive_buffer_len: usize,
    ) -> Result<(), Error> {
        config.validate()?;
        if !(1..=MAX_MESSAGE).contains(&send_buffer_len) {
            return Err(FragmentError::InvalidLength.into());
        }
        Reassembler::validate(receive_buffer_len, config.receive_timeout_ms)?;
        Ok(())
    }

    pub fn new(
        session: Session,
        send_buffer: &'a mut [u8],
        receive_buffer: &'a mut [u8],
        config: Config,
    ) -> Result<Self, Error> {
        if !session.is_reliable() {
            return Err(DatagramError::WrongProfile.into());
        }
        Self::validate(config, send_buffer.len(), receive_buffer.len())?;
        Ok(Self {
            session,
            receiver: Reassembler::new(receive_buffer, config.receive_timeout_ms)?,
            send_buffer,
            flight: None,
            status: SendStatus::Idle,
            config,
            last_id: 0,
            last_now: 0,
            next_emit: 0,
            pending_ack: None,
            completed: None,
        })
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn status(&self) -> SendStatus {
        self.status
    }

    fn finish(&mut self, delivered: bool) {
        if let Some(flight) = self.flight.take() {
            self.send_buffer[..flight.layout.total].zeroize();
            self.status = if delivered {
                SendStatus::Delivered(flight.layout.id)
            } else {
                SendStatus::Failed(flight.layout.id)
            };
        }
    }

    pub fn tick(&mut self, now_ms: u64) -> Result<(), Error> {
        if now_ms < self.last_now {
            return Err(FragmentError::InvalidTime.into());
        }
        self.last_now = now_ms;
        if self.receiver.expire(now_ms)?
            && self
                .pending_ack
                .is_some_and(|ack| ack.base != ack.layout.count())
        {
            self.pending_ack = None;
        }
        if self.flight.as_ref().is_some_and(|f| now_ms >= f.deadline) {
            self.finish(false);
        }
        Ok(())
    }

    pub fn start(&mut self, message: &[u8], now_ms: u64) -> Result<u64, Error> {
        self.tick(now_ms)?;
        if self.flight.is_some() {
            return Err(Error::Busy);
        }
        if matches!(self.status, SendStatus::Failed(_)) {
            return Err(Error::AssociationFailed);
        }
        if message.len() > self.send_buffer.len() {
            return Err(FragmentError::BufferTooSmall.into());
        }
        let id = self
            .last_id
            .checked_add(1)
            .ok_or(FragmentError::IdExhausted)?;
        let chunk = message
            .len()
            .min(self.config.mtu - datagram::OVERHEAD - HEADER_LEN);
        let layout = Layout::new(id, message.len(), chunk)?;
        let deadline = now_ms
            .checked_add(self.config.send_timeout_ms)
            .ok_or(FragmentError::InvalidTime)?;
        self.send_buffer[..message.len()].copy_from_slice(message);
        self.last_id = id;
        self.status = SendStatus::Sending(id);
        self.flight = Some(Flight {
            layout,
            base: 0,
            next: 0,
            slots: [Slot::default(); MAX_WINDOW],
            deadline,
        });
        Ok(id)
    }

    /// Emits at most one authenticated record. The caller drives timers and transport I/O.
    pub fn poll(
        &mut self,
        now_ms: u64,
        scratch: &mut [u8],
        record: &mut [u8],
    ) -> Result<Option<usize>, Error> {
        self.tick(now_ms)?;
        if now_ms < self.next_emit {
            return Ok(None);
        }
        let next_emit = now_ms
            .checked_add(self.config.min_interval_ms)
            .ok_or(FragmentError::InvalidTime)?;
        if let Some(ack) = self.pending_ack {
            let n = self
                .session
                .seal_record(&ack.encode(), self.config.mtu, record)?;
            self.pending_ack = None;
            self.next_emit = next_emit;
            return Ok(Some(n));
        }
        let Some(flight) = self.flight.as_mut() else {
            return Ok(None);
        };
        let retry = (flight.base..flight.next).find(|&index| {
            let slot = flight.slots[index % MAX_WINDOW];
            !slot.acked && now_ms >= slot.retry_at
        });
        let index = match retry {
            Some(index) => {
                if flight.slots[index % MAX_WINDOW].attempts >= self.config.max_attempts {
                    self.finish(false);
                    return Ok(None);
                }
                index
            }
            None if flight.next < flight.layout.count()
                && flight.next - flight.base < self.config.window =>
            {
                flight.next
            }
            None => return Ok(None),
        };
        let retry_at = now_ms
            .checked_add(self.config.retry_ms)
            .ok_or(FragmentError::InvalidTime)?;
        let fragment = Fragment {
            layout: flight.layout,
            index,
            data: &self.send_buffer[flight.layout.range(index)?],
        };
        let n = fragment.encode(scratch)?;
        let result = self
            .session
            .seal_record(&scratch[..n], self.config.mtu, record);
        scratch[..n].zeroize();
        let n = result?;
        let slot = &mut flight.slots[index % MAX_WINDOW];
        slot.attempts += 1;
        slot.retry_at = retry_at;
        if index == flight.next {
            flight.next += 1;
        }
        self.next_emit = next_emit;
        Ok(Some(n))
    }

    pub fn receive(
        &mut self,
        record: &[u8],
        scratch: &mut [u8],
        now_ms: u64,
    ) -> Result<Event<'_>, Error> {
        self.tick(now_ms)?;
        if record.len() > self.config.mtu {
            return Err(FragmentError::InvalidLength.into());
        }
        let n = self.session.open_record(record, scratch)?;
        let result = self.receive_plain(&scratch[..n], now_ms);
        scratch[..n].zeroize();
        result
    }

    fn receive_plain(&mut self, input: &[u8], now_ms: u64) -> Result<Event<'_>, Error> {
        if input.starts_with(&ACK_MAGIC) {
            let ack = Ack::decode(input)?;
            if let Some(flight) = &mut self.flight {
                if ack.layout.id > flight.layout.id {
                    return Err(Error::InvalidAck);
                }
                if ack.layout.id == flight.layout.id && flight.apply(ack)? {
                    self.finish(true);
                }
            } else if ack.layout.id > self.last_id {
                return Err(Error::InvalidAck);
            }
            return Ok(Event::Ack);
        }

        let fragment = Fragment::decode(input)?;
        let layout = fragment.layout;
        if self.completed.is_some_and(|done| done.id == layout.id) {
            if self.completed != Some(layout) {
                return Err(FragmentError::Conflict.into());
            }
            // Do not replace a newer partial acknowledgment with an older one.
            if self
                .pending_ack
                .is_none_or(|ack| ack.layout.id <= layout.id)
            {
                self.pending_ack = Some(Ack::complete(layout));
            }
            return Ok(Event::Retired);
        }
        let mut seen = self
            .receiver
            .active
            .as_ref()
            .filter(|active| active.layout == layout)
            .map_or([0; 4], |active| active.seen);
        let index = fragment.index;
        match self.receiver.accept(input, now_ms) {
            Ok(progress) => {
                seen[index / 64] |= 1 << (index % 64);
                if matches!(progress, Progress::Complete { .. }) {
                    self.completed = Some(layout);
                }
                self.pending_ack = Some(Ack::from_seen(layout, seen));
                Ok(Event::Data(progress))
            }
            Err(error) => {
                if error == FragmentError::Conflict {
                    self.pending_ack = None;
                }
                Err(error.into())
            }
        }
    }
}

impl Drop for ReliableSession<'_> {
    fn drop(&mut self) {
        self.finish(false);
    }
}

#[cfg(test)]
mod tests;
