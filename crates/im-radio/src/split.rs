//! Messages over frames that are too small for them (IM-Radio: small MTUs). A radio whose MTU is
//! below `BELOW` (LoRa at a slow rate, 51 octets) cannot carry the first compact handshake
//! message (96 octets) or a useful record in one frame. `Split` cuts every message into up to
//! `MAX_PIECES` pieces of one header and the payload and puts them together again; the layers above
//! see a radio with a bigger MTU and the same rules as before: no delivery guarantee, so a message
//! with a lost piece is lost as a whole. Both ends of a link must use it, which they do when their
//! radios have the same small MTU.

use crate::{Error, Info, RadioPort, Received};
use std::time::{Duration, Instant};

/// A radio with a smaller MTU gets this layer.
pub const BELOW: u16 = 128;
pub const MAX_PIECES: usize = 8;
/// Octets before the payload of a piece: the message number, then the index and the count.
const HEADER: usize = 2;
/// Messages being put together at once; the oldest is dropped for a new one.
const OPEN: usize = 4;
/// The MTU shown to the layers above.
const VIRTUAL_MAX: usize = 250;

struct Partial {
    id: u8,
    count: u8,
    pieces: Vec<Option<Vec<u8>>>,
    rssi: i8,
    snr: i8,
}

pub struct Split {
    inner: Box<dyn RadioPort + Send>,
    next: u8,
    open: Vec<Partial>,
    mtu: usize,
}

/// The port as it is when its frames are big enough, else wrapped in `Split`.
pub fn wrap(port: Box<dyn RadioPort + Send>) -> Box<dyn RadioPort + Send> {
    if port.info().mtu < BELOW && usize::from(port.info().mtu) > HEADER {
        Box::new(Split::new(port))
    } else {
        port
    }
}

impl Split {
    pub fn new(inner: Box<dyn RadioPort + Send>) -> Self {
        let mtu = usize::from(inner.info().mtu);
        Self {
            inner,
            next: 0,
            open: Vec::new(),
            mtu,
        }
    }

    fn room(&self) -> usize {
        self.mtu.saturating_sub(HEADER)
    }

    fn take(&mut self, frame: Received) -> Option<Received> {
        let [id, shape, payload @ ..] = frame.data.as_slice() else {
            return None;
        };
        let (index, count) = (usize::from(shape >> 4), usize::from(shape & 15));
        if count == 0 || count > MAX_PIECES || index >= count || payload.is_empty() {
            return None;
        }
        if count == 1 {
            return Some(Received {
                data: payload.to_vec(),
                ..frame
            });
        }
        let at = match self
            .open
            .iter()
            .position(|p| p.id == *id && p.count as usize == count)
        {
            Some(at) => at,
            None => {
                if self.open.len() >= OPEN {
                    self.open.remove(0);
                }
                self.open.push(Partial {
                    id: *id,
                    count: count as u8,
                    pieces: vec![None; count],
                    rssi: frame.rssi,
                    snr: frame.snr,
                });
                self.open.len() - 1
            }
        };
        let partial = &mut self.open[at];
        partial.pieces[index] = Some(payload.to_vec());
        partial.rssi = frame.rssi;
        partial.snr = frame.snr;
        if partial.pieces.iter().any(Option::is_none) {
            return None;
        }
        let done = self.open.remove(at);
        Some(Received {
            rssi: done.rssi,
            snr: done.snr,
            data: done.pieces.into_iter().flatten().flatten().collect(),
        })
    }
}

impl RadioPort for Split {
    fn info(&self) -> Info {
        Info {
            mtu: (self.room() * MAX_PIECES).min(VIRTUAL_MAX) as u16,
            ..self.inner.info()
        }
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        let room = self.room();
        let count = frame.len().div_ceil(room).max(1);
        if count > MAX_PIECES || frame.len() > usize::from(self.info().mtu) {
            return Err(Error::TooLarge);
        }
        let id = self.next;
        self.next = self.next.wrapping_add(1);
        for (index, part) in frame.chunks(room).enumerate() {
            let mut piece = vec![id, ((index as u8) << 4) | count as u8];
            piece.extend_from_slice(part);
            self.inner.send(&piece)?;
        }
        if frame.is_empty() {
            self.inner.send(&[id, 1])?;
        }
        Ok(())
    }

    fn receive(&mut self, wait: Duration) -> Result<Option<Received>, Error> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.inner.receive(left)? {
                Some(frame) => {
                    if let Some(whole) = self.take(frame) {
                        return Ok(Some(whole));
                    }
                }
                None => return Ok(None),
            }
            if Instant::now() >= until {
                return Ok(None);
            }
        }
    }
}

#[cfg(test)]
mod tests;
