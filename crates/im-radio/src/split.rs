//! The pieces layer in front of a host radio (IM-Radio: small MTUs). A radio whose MTU is below
//! `pieces::BELOW` (LoRa at a slow rate, 51 octets) cannot carry the first compact handshake
//! message (96 octets) or a useful record in one frame. `Split` cuts every message into pieces and
//! puts them together again; the layers above see a radio with a bigger MTU and the same rules as
//! before: no delivery guarantee, so a message with a lost piece is lost as a whole. Both ends of a
//! link must use it, which they do when their radios have the same small MTU.

use crate::{
    pieces::{needed, Pieces},
    Error, Info, RadioPort, Received,
};
use std::time::{Duration, Instant};

pub struct Split {
    inner: Box<dyn RadioPort + Send>,
    pieces: Pieces,
}

/// The port as it is when its frames are big enough, else wrapped in `Split`.
pub fn wrap(port: Box<dyn RadioPort + Send>) -> Box<dyn RadioPort + Send> {
    if needed(usize::from(port.info().mtu)) {
        Box::new(Split::new(port))
    } else {
        port
    }
}

impl Split {
    pub fn new(inner: Box<dyn RadioPort + Send>) -> Self {
        let pieces = Pieces::new(usize::from(inner.info().mtu));
        Self { inner, pieces }
    }
}

impl RadioPort for Split {
    fn info(&self) -> Info {
        Info {
            mtu: self.pieces.mtu() as u16,
            ..self.inner.info()
        }
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        for piece in self.pieces.cut(frame).ok_or(Error::TooLarge)? {
            self.inner.send(&piece)?;
        }
        Ok(())
    }

    fn receive(&mut self, wait: Duration) -> Result<Option<Received>, Error> {
        let until = Instant::now() + wait;
        loop {
            let left = until.saturating_duration_since(Instant::now());
            match self.inner.receive(left)? {
                Some(frame) => {
                    if let Some((data, rssi, snr)) =
                        self.pieces.take(&frame.data, frame.rssi, frame.snr)
                    {
                        return Ok(Some(Received { rssi, snr, data }));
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
