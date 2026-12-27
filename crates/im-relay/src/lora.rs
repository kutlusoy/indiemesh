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

/// Why a country, a frequency or a power does not give a gate that opens.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    /// No profile for the country: nothing is borrowed from a similar region.
    UnknownCountry,
    /// The profile exists, but nobody has checked it against the regulation.
    NotChecked,
    /// The channel does not lie inside one sub-band of the profile.
    Channel,
    /// More power at the antenna than the sub-band allows with this antenna.
    Power,
}

/// The gate of a country: one channel in one sub-band, the duty cycle of that sub-band as an
/// airtime budget that every frame counts against (beacons, handshakes, fragments, repeats).
/// The use is kept per minute for the last hour, and a minute that has not ended counts in full,
/// so no hour holds more than the share. The state starts with the whole hour used: a restart
/// never gives back what was used before it, and a board that restarts is quiet for about an
/// hour (an answer right after a power cut is therefore not a LoRa one).
pub struct Limited {
    budget_us: u64,
    used: [u32; MINUTES],
    minute: u64,
}

const MINUTES: usize = 61;
const MINUTE_MS: u64 = 60_000;

impl Limited {
    /// `gain_dbi_x10`: the gain of the antenna in tenths of dBi (cable losses are not counted).
    /// `allow_unchecked` lets a test or a lab use a profile nobody checked; a release passes false.
    pub fn new(
        country: &str,
        params: &Params,
        gain_dbi_x10: i16,
        now_ms: u64,
        allow_unchecked: bool,
    ) -> Result<Self, Refusal> {
        let profile = im_radio::region::profile(country).ok_or(Refusal::UnknownCountry)?;
        if profile.checked.is_none() && !allow_unchecked {
            return Err(Refusal::NotChecked);
        }
        let band = profile
            .band_for(params.frequency_hz, params.bandwidth.hz())
            .ok_or(Refusal::Channel)?;
        if i16::from(params.power_dbm) * 10 > band.conducted_limit_x10(gain_dbi_x10) {
            return Err(Refusal::Power);
        }
        // microseconds an hour: 3.6e9 x share
        let budget_us = 3_600_000 * u64::from(band.duty_permille);
        let mut used = [0u32; MINUTES];
        let minute = now_ms / MINUTE_MS;
        used[(minute % MINUTES as u64) as usize] = budget_us.min(u64::from(u32::MAX)) as u32;
        Ok(Self {
            budget_us,
            used,
            minute,
        })
    }
}

impl Gate for Limited {
    fn allow(&mut self, airtime_us: u64, now_ms: u64) -> bool {
        let now = (now_ms / MINUTE_MS).max(self.minute);
        // the minutes that went by are empty; after an hour all of them are
        for m in self.minute + 1..=now.min(self.minute + MINUTES as u64) {
            self.used[(m % MINUTES as u64) as usize] = 0;
        }
        self.minute = now;
        let total: u64 = self.used.iter().map(|u| u64::from(*u)).sum();
        if total + airtime_us > self.budget_us {
            return false;
        }
        let at = (now % MINUTES as u64) as usize;
        self.used[at] = self.used[at].saturating_add(airtime_us.min(u64::from(u32::MAX)) as u32);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use im_radio::sx126x::Bandwidth;

    fn params(frequency_hz: u32, power_dbm: i8) -> Params {
        Params {
            frequency_hz,
            sf: 7,
            bandwidth: Bandwidth::Khz125,
            cr: 1,
            preamble: 8,
            power_dbm,
            tcxo: None,
            dio2_rf_switch: true,
        }
    }

    #[test]
    fn a_gate_needs_a_known_checked_country_a_channel_in_a_sub_band_and_a_legal_power() {
        let ok = params(868_100_000, 14);
        assert_eq!(
            Limited::new("US", &ok, 0, 0, true).err(),
            Some(Refusal::UnknownCountry)
        );
        // the table has no checked entry yet: a release gets no gate
        assert_eq!(
            Limited::new("AT", &ok, 0, 0, false).err(),
            Some(Refusal::NotChecked)
        );
        assert!(Limited::new("AT", &ok, 0, 0, true).is_ok());
        assert_eq!(
            Limited::new("AT", &params(868_650_000, 14), 0, 0, true).err(),
            Some(Refusal::Channel)
        );
        assert_eq!(
            Limited::new("AT", &params(868_100_000, 20), 0, 0, true).err(),
            Some(Refusal::Power)
        );
        // an antenna with gain lowers the power that is allowed at the port
        assert_eq!(
            Limited::new("AT", &params(868_100_000, 16), 30, 0, true).err(),
            Some(Refusal::Power)
        );
    }

    #[test]
    fn the_budget_is_the_duty_cycle_and_a_restart_does_not_give_it_back() {
        let p = params(868_100_000, 14);
        let frame = p.airtime_us(40);
        let mut gate = Limited::new("AT", &p, 0, 0, true).unwrap();
        // 1 %: 36 s an hour. Quiet for the first hour after the start.
        assert!(!gate.allow(frame, 0));
        assert!(!gate.allow(frame, 60 * 60_000));
        assert!(gate.allow(frame, 61 * 60_000));
        // from then on the share of the time, and no more, in any hour
        let mut sent: Vec<(u64, u64)> = Vec::new();
        let mut now = 61 * 60_000u64;
        while now < 4 * 60 * 60_000 {
            now += 100;
            if gate.allow(frame, now) {
                sent.push((now, frame));
            }
        }
        for (t, _) in &sent {
            let hour: u64 = sent
                .iter()
                .filter(|(u, _)| *u <= *t && *t - *u < 60 * 60_000)
                .map(|(_, a)| a)
                .sum();
            assert!(hour <= 36_000_000, "{hour} at {t}");
        }
        let total: u64 = sent.iter().map(|(_, a)| a).sum();
        assert!(total > 2 * 30_000_000, "the budget is used: {total}");
        // a new gate (a restart) starts with the hour used again
        let mut again = Limited::new("AT", &p, 0, now, true).unwrap();
        assert!(!again.allow(frame, now));
        assert!(!again.allow(frame, now + 60 * 60_000));
        assert!(again.allow(frame, now + 61 * 60_000));
    }

    #[test]
    fn the_longer_a_frame_the_less_of_them_fit() {
        let p = params(868_100_000, 14);
        let count = |len: usize| {
            let mut g = Limited::new("AT", &p, 0, 0, true).unwrap();
            let t0 = 2 * 3_600_000u64;
            (0..3_600_000u64)
                .step_by(10)
                .filter(|ms| g.allow(p.airtime_us(len), t0 + ms))
                .count()
        };
        assert!(count(20) > count(100));
    }
}
