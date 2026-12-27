//! A LoRa chip as the radio of a relay (IM-Radio: LoRa). Dormant: nothing in a firmware builds or
//! runs it unless a board profile asks for it, and it sends nothing unless its `Gate` allows
//! the airtime. The gate is where the country, the band and the duty cycle live; `Closed` allows
//! nothing, so a radio without a verified country only listens.

use crate::Radio;
use alloc::{collections::VecDeque, vec::Vec};
use im_radio::sx126x::{Bus, Error, Params, Received, Sx126x};

/// Frames a LoRa radio carries: below the 255 octets of the chip, long enough for the 96 octet
/// handshake message, short enough that one frame is not a long time on air.
pub const MTU: usize = 200;
/// Routing cost of a hop: LoRa is slow, so it loses against ESP-NOW and IP where both exist.
pub const COST: u16 = 400;
const QUEUE: usize = 8;

/// Asks before every transmission. The gate keeps the airtime budget of the country and band of
/// the hardware (all frames count: beacons, handshakes, fragments, retransmissions).
pub trait Gate {
    fn allow(&mut self, airtime_us: u64, now_ms: u64) -> bool;
}

/// Allows nothing: the radio listens only.
pub struct Closed;

impl Gate for Closed {
    fn allow(&mut self, _airtime_us: u64, _now_ms: u64) -> bool {
        false
    }
}

pub struct LoraRadio<B: Bus, G: Gate> {
    chip: Sx126x<B>,
    gate: G,
    now_ms: u64,
    heard: VecDeque<Vec<u8>>,
    /// Signal of the last frame heard: dBm and quarter dB of SNR.
    pub last_signal: Option<(i16, i8)>,
}

impl<B: Bus, G: Gate> LoraRadio<B, G> {
    /// Sets the chip up and starts receiving. A chip that does not answer gives an error and the
    /// board goes on without LoRa.
    pub fn open(bus: B, params: Params, gate: G) -> Result<Self, Error> {
        let mut chip = Sx126x::new(bus, params)?;
        chip.init()?;
        Ok(Self {
            chip,
            gate,
            now_ms: 0,
            heard: VecDeque::new(),
            last_signal: None,
        })
    }

    pub fn chip(&mut self) -> &mut Sx126x<B> {
        &mut self.chip
    }

    /// Looks at the chip; call it with the relay's `poll`.
    pub fn tick(&mut self, now_ms: u64) {
        self.now_ms = now_ms;
        let mut buffer = [0u8; 255];
        if let Some(Received {
            len,
            rssi_dbm,
            snr_quarter_db,
        }) = self.chip.poll(now_ms, &mut buffer)
        {
            if self.heard.len() >= QUEUE {
                self.heard.pop_front();
            }
            self.heard.push_back(buffer[..len].to_vec());
            self.last_signal = Some((rssi_dbm, snr_quarter_db));
        }
    }
}

impl<B: Bus, G: Gate> Radio for LoraRadio<B, G> {
    fn mtu(&self) -> usize {
        MTU
    }

    fn cost(&self) -> u16 {
        COST
    }

    fn send(&mut self, frame: &[u8]) -> bool {
        if frame.len() > MTU {
            return false;
        }
        let airtime = self.chip.params().airtime_us(frame.len());
        self.gate.allow(airtime, self.now_ms) && self.chip.send(frame, self.now_ms).is_ok()
    }

    fn receive(&mut self) -> Option<Vec<u8>> {
        self.heard.pop_front()
    }
}
