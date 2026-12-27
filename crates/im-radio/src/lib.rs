//! Radio port and serial dongle protocol (IM-Radio: radio port).
//!
//! A radio (LoRa, ESP-NOW) is a small device on USB or BLE that speaks one
//! framed serial protocol. The host sees it through `RadioPort`: bounded
//! frames, no delivery guarantee, like UDP. `Dongle` is the host driver for
//! any byte `Wire`; the firmware side of the same protocol is `soft::Soft`,
//! a software dongle used by the tests.
//!
//! Serial frame: COBS encoded, ended by a zero octet. Decoded: type (1),
//! body, CRC-16/CCITT-FALSE over type and body (2, big endian). A damaged
//! or oversized frame is dropped and the stream resynchronises at the next
//! zero octet.

#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

#[cfg(feature = "std")]
pub mod channel;
pub mod frame;
pub mod pieces;
pub mod region;
#[cfg(feature = "std")]
pub mod soft;
#[cfg(feature = "std")]
pub mod split;
pub mod sx126x;

use alloc::vec::Vec;
#[cfg(feature = "std")]
use frame::{Message, Region};
#[cfg(feature = "std")]
use std::{
    io,
    time::{Duration, Instant},
};

/// Largest radio frame a dongle may carry.
pub const MAX_FRAME: usize = 255;

#[derive(Debug, Eq, PartialEq)]
pub enum Error {
    #[cfg(feature = "std")]
    Io(io::ErrorKind),
    /// The frame exceeds the MTU of the radio.
    TooLarge,
    /// The owner has not set a region: the radio only listens.
    NoRegion,
    /// The airtime budget is spent.
    Budget,
    /// The dongle answered nonsense or not at all.
    Protocol,
}

#[cfg(feature = "std")]
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e.kind())
    }
}

/// What a host needs to know about a radio.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Info {
    pub class: u8,
    pub mtu: u16,
    /// Octets per hour the radio may send under its duty cycle.
    pub budget: u32,
    /// Routing metric of one hop over this radio.
    pub cost: u16,
}

pub const LORA: u8 = 1;
pub const ESP_NOW: u8 = 2;
/// A BLE GATT connection (IM-Radio: direct links without a router).
pub const BLE: u8 = 3;

/// A frame that arrived and how well it was heard.
#[derive(Debug, Eq, PartialEq)]
pub struct Received {
    pub rssi: i8,
    pub snr: i8,
    pub data: Vec<u8>,
}

/// One radio as the host sees it.
#[cfg(feature = "std")]
pub trait RadioPort {
    fn info(&self) -> Info;
    fn send(&mut self, frame: &[u8]) -> Result<(), Error>;
    /// Waits up to `wait` for one frame; `None` when nothing came.
    fn receive(&mut self, wait: Duration) -> Result<Option<Received>, Error>;
}

/// A byte pipe to the dongle (a serial port, a BLE characteristic).
#[cfg(feature = "std")]
pub trait Wire {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Reads what is there, waiting up to `wait`; zero means nothing came.
    fn read(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize>;
}

/// Host driver.
#[cfg(feature = "std")]
pub struct Dongle<W: Wire> {
    wire: W,
    info: Info,
    pending: Vec<u8>,
    queue: Vec<Received>,
}

#[cfg(feature = "std")]
const ASK: Duration = Duration::from_secs(1);

#[cfg(feature = "std")]
impl<W: Wire> Dongle<W> {
    /// Asks the dongle what it is. Fails if it does not answer.
    pub fn open(mut wire: W) -> Result<Self, Error> {
        wire.write_all(&Message::Ask.encode())?;
        let mut me = Self {
            wire,
            info: Info {
                class: 0,
                mtu: 0,
                budget: 0,
                cost: 0,
            },
            pending: Vec::new(),
            queue: Vec::new(),
        };
        let deadline = Instant::now() + ASK;
        while Instant::now() < deadline {
            if let Some(Message::Info(info)) = me.next_message(deadline)? {
                me.info = info;
                return Ok(me);
            }
        }
        Err(Error::Protocol)
    }

    /// The owner's decision: frequency plan, duty cycle and power are the
    /// dongle's; the host only says which regulatory region applies.
    pub fn set_region(&mut self, region: Region) -> Result<(), Error> {
        Ok(self.wire.write_all(&Message::SetRegion(region).encode())?)
    }

    fn next_message(&mut self, deadline: Instant) -> Result<Option<Message>, Error> {
        loop {
            if let Some(end) = self.pending.iter().position(|b| *b == 0) {
                let raw: Vec<u8> = self.pending.drain(..=end).collect();
                if let Some(m) = Message::decode(&raw[..end]) {
                    return Ok(Some(m));
                }
                continue;
            }
            let now = Instant::now();
            if now >= deadline {
                return Ok(None);
            }
            let mut buf = [0u8; 256];
            let n = self.wire.read(&mut buf, deadline - now)?;
            self.pending.extend_from_slice(&buf[..n]);
            // Garbage without a delimiter must not grow without bound.
            if self.pending.len() > 4 * MAX_FRAME && !self.pending.contains(&0) {
                self.pending.clear();
            }
        }
    }
}

#[cfg(feature = "std")]
impl<W: Wire> RadioPort for Dongle<W> {
    fn info(&self) -> Info {
        self.info
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        if frame.is_empty() || frame.len() > usize::from(self.info.mtu).min(MAX_FRAME) {
            return Err(Error::TooLarge);
        }
        self.wire
            .write_all(&Message::Send(frame.to_vec()).encode())?;
        // The dongle answers a refused frame at once; silence means sent.
        let deadline = Instant::now() + Duration::from_millis(20);
        while let Some(m) = self.next_message(deadline)? {
            match m {
                Message::Refused(1) => return Err(Error::NoRegion),
                Message::Refused(2) => return Err(Error::Budget),
                Message::Refused(_) => return Err(Error::Protocol),
                Message::Recv { rssi, snr, data } => self.queue.push(Received { rssi, snr, data }),
                _ => {}
            }
        }
        Ok(())
    }

    fn receive(&mut self, wait: Duration) -> Result<Option<Received>, Error> {
        if !self.queue.is_empty() {
            return Ok(Some(self.queue.remove(0)));
        }
        let deadline = Instant::now() + wait;
        while let Some(m) = self.next_message(deadline)? {
            if let Message::Recv { rssi, snr, data } = m {
                return Ok(Some(Received { rssi, snr, data }));
            }
        }
        Ok(None)
    }
}

#[cfg(all(test, feature = "std"))]
mod tests;
