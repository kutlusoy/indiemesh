//! Messages over frames that are too small for them (IM-Radio: small MTUs): the cutting and the
//! putting together, without any radio. `split::Split` (host) and the standalone relay put it in
//! front of their radios.

use alloc::vec::Vec;

/// A radio with a smaller MTU gets the layer.
pub const BELOW: usize = 128;
pub const MAX_PIECES: usize = 15;
/// Octets before the payload of a piece: the message number, then the index and the count.
pub const HEADER: usize = 2;
/// Messages being put together at once; the oldest is dropped for a new one.
pub const OPEN: usize = 4;
/// A message that is not finished after this many other frames is dropped.
const STALE: u16 = 24;
/// The MTU shown to the layers above.
const VIRTUAL_MAX: usize = 250;

/// Whether a radio with this MTU needs the layer.
pub fn needed(mtu: usize) -> bool {
    mtu < BELOW && mtu > HEADER
}

struct Partial {
    id: u8,
    count: u8,
    pieces: Vec<Option<Vec<u8>>>,
    rssi: i8,
    snr: i8,
    /// Frames of other messages since the last piece of this one.
    age: u16,
}

pub struct Pieces {
    next: u8,
    open: Vec<Partial>,
    mtu: usize,
}

impl Pieces {
    /// `mtu` is the frame size of the radio below.
    pub fn new(mtu: usize) -> Self {
        Self {
            next: 0,
            open: Vec::new(),
            mtu,
        }
    }

    fn room(&self) -> usize {
        self.mtu.saturating_sub(HEADER)
    }

    /// The MTU the layers above see.
    pub fn mtu(&self) -> usize {
        (self.room() * MAX_PIECES).min(VIRTUAL_MAX)
    }

    /// The frames that carry `message`, or `None` when it is too big.
    pub fn cut(&mut self, message: &[u8]) -> Option<Vec<Vec<u8>>> {
        let room = self.room();
        if room == 0 || message.len() > self.mtu() {
            return None;
        }
        let count = message.len().div_ceil(room).max(1);
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        let mut out = Vec::with_capacity(count);
        if message.is_empty() {
            out.push(alloc::vec![id, 1]);
        }
        for (index, part) in message.chunks(room).enumerate() {
            let mut piece = alloc::vec![id, ((index as u8) << 4) | count as u8];
            piece.extend_from_slice(part);
            out.push(piece);
        }
        Some(out)
    }

    /// Takes a received frame; the whole message once its last piece is in, with the signal of
    /// that piece.
    pub fn take(&mut self, frame: &[u8], rssi: i8, snr: i8) -> Option<(Vec<u8>, i8, i8)> {
        let [id, shape, payload @ ..] = frame else {
            return None;
        };
        let (index, count) = (usize::from(shape >> 4), usize::from(shape & 15));
        if count == 0 || count > MAX_PIECES || index >= count || payload.is_empty() {
            return None;
        }
        // Every piece but the last fills a frame; the last has at least one octet. Anything else
        // was not cut by `cut` and is dropped, so the whole stays within the MTU.
        let room = self.room();
        let shaped = if index + 1 < count {
            payload.len() == room
        } else {
            payload.len() <= room
        };
        if !shaped {
            return None;
        }
        if count == 1 {
            return Some((payload.to_vec(), rssi, snr));
        }
        for partial in &mut self.open {
            partial.age = partial.age.saturating_add(1);
        }
        self.open.retain(|p| p.age < STALE);
        let at = match self
            .open
            .iter()
            .position(|p| p.id == *id && usize::from(p.count) == count)
        {
            Some(at) => at,
            None => {
                if self.open.len() >= OPEN {
                    self.open.remove(0);
                }
                self.open.push(Partial {
                    id: *id,
                    count: count as u8,
                    pieces: alloc::vec![None; count],
                    rssi,
                    snr,
                    age: 0,
                });
                self.open.len() - 1
            }
        };
        let partial = &mut self.open[at];
        partial.age = 0;
        // A piece that is already in stays: a repeat never changes what was taken.
        if partial.pieces[index].is_none() {
            partial.pieces[index] = Some(payload.to_vec());
        }
        partial.rssi = rssi;
        partial.snr = snr;
        if partial.pieces.iter().any(Option::is_none) {
            return None;
        }
        let done = self.open.remove(at);
        let size: usize = done.pieces.iter().flatten().map(Vec::len).sum();
        if size > self.mtu() {
            return None;
        }
        Some((
            done.pieces.into_iter().flatten().flatten().collect(),
            done.rssi,
            done.snr,
        ))
    }

    /// Messages that are being put together.
    pub fn open(&self) -> usize {
        self.open.len()
    }
}
