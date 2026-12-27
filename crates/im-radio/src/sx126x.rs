//! Driver of the Semtech SX1262 (raw LoRa, no LoRaWAN) over a small `Bus` trait: the chip's SPI,
//! BUSY, RESET and DIO1 lines and a short pause. The driver never waits unbounded: every wait on
//! BUSY has a limit, a transmission has a deadline, and after either the chip is put back into
//! receiving. It does not know any country: the caller passes the frequency and the power and
//! decides whether sending is allowed at all (IM-Radio: LoRa).

/// The lines of the chip. `transfer` is one SPI transaction: chip select low, the octets out and
/// in at the same time (the answer replaces the buffer), chip select high.
pub trait Bus {
    fn transfer(&mut self, buffer: &mut [u8]) -> bool;
    fn busy(&mut self) -> bool;
    fn dio1(&mut self) -> bool;
    /// Pulls RESET low for a moment and releases it.
    fn reset(&mut self);
    fn pause_us(&mut self, us: u32);
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    /// The SPI transaction failed.
    Bus,
    /// BUSY stayed high: the chip does not answer.
    Busy,
    /// The chip answered, but is not in the state the driver put it in.
    Chip,
    /// A frame is on its way out, or the frame is larger than 255 octets.
    Refused,
    Params,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Bandwidth {
    Khz62,
    Khz125,
    Khz250,
    Khz500,
}

impl Bandwidth {
    pub const fn hz(self) -> u32 {
        match self {
            Self::Khz62 => 62_500,
            Self::Khz125 => 125_000,
            Self::Khz250 => 250_000,
            Self::Khz500 => 500_000,
        }
    }

    const fn code(self) -> u8 {
        match self {
            Self::Khz62 => 0x03,
            Self::Khz125 => 0x04,
            Self::Khz250 => 0x05,
            Self::Khz500 => 0x06,
        }
    }
}

/// The TCXO that the chip supplies through DIO3 (the board has one if it says so).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Tcxo {
    /// 0 to 7: 1.6, 1.7, 1.8, 2.2, 2.4, 2.7, 3.0, 3.3 V.
    pub voltage_code: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Params {
    pub frequency_hz: u32,
    /// Spreading factor 5 to 12.
    pub sf: u8,
    pub bandwidth: Bandwidth,
    /// Coding rate 1 to 4: 4/5 to 4/8.
    pub cr: u8,
    pub preamble: u16,
    /// Output power in dBm, -9 to 22. The caller keeps it within what the country allows.
    pub power_dbm: i8,
    pub tcxo: Option<Tcxo>,
    /// DIO2 switches the antenna between sending and receiving (most boards).
    pub dio2_rf_switch: bool,
}

impl Params {
    fn check(&self) -> Result<(), Error> {
        let ok = (5..=12).contains(&self.sf)
            && (1..=4).contains(&self.cr)
            && (-9..=22).contains(&self.power_dbm)
            && self.preamble >= 6
            && (150_000_000..=960_000_000).contains(&self.frequency_hz)
            && self.tcxo.is_none_or(|t| t.voltage_code <= 7);
        if ok {
            Ok(())
        } else {
            Err(Error::Params)
        }
    }

    /// Low data rate optimisation: on when a symbol lasts 16 ms or more.
    fn low_rate(&self) -> bool {
        (1u64 << self.sf) * 1000 >= 16 * self.bandwidth.hz() as u64
    }

    /// The time on air of a frame of `len` octets, in microseconds: preamble, explicit header and
    /// CRC included (the formula of the data sheet). Every transmission counts against the airtime
    /// budget of the country, the retransmissions and fragments too.
    pub fn airtime_us(&self, len: usize) -> u64 {
        let sf = self.sf as i64;
        let de = i64::from(self.low_rate());
        let bits = 8 * len as i64 - 4 * sf + 28 + 16;
        let divisor = 4 * (sf - 2 * de);
        let groups = (bits.max(0) + divisor - 1) / divisor;
        let symbols = 8 + groups * (self.cr as i64 + 4);
        let symbol_us_x4 = (1u64 << self.sf) * 4_000_000 / self.bandwidth.hz() as u64;
        // preamble + 4.25 symbols, then the payload symbols
        let total_x4 =
            (self.preamble as u64 * 4 + 17) * symbol_us_x4 / 4 + symbols as u64 * symbol_us_x4;
        total_x4 / 4
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub sent: u32,
    pub send_failed: u32,
    pub received: u32,
    pub damaged: u32,
    pub restarts: u32,
}

/// A frame that arrived: its length (the octets are in the buffer given to `poll`), the signal
/// strength in dBm and the signal to noise ratio in quarter dB steps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Received {
    pub len: usize,
    pub rssi_dbm: i16,
    pub snr_quarter_db: i8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode {
    Receiving,
    Sending { deadline_ms: u64 },
}

const IRQ_TX_DONE: u16 = 0x0001;
const IRQ_RX_DONE: u16 = 0x0002;
const IRQ_HEADER_ERR: u16 = 0x0020;
const IRQ_CRC_ERR: u16 = 0x0040;
const IRQ_TIMEOUT: u16 = 0x0200;
const IRQ_ALL: u16 = 0x03FF;
/// A private sync word: this network is not LoRaWAN and does not listen to it.
const SYNC_WORD: u16 = 0x1424;
const BUSY_TRIES: u32 = 2_000;

pub struct Sx126x<B: Bus> {
    bus: B,
    params: Params,
    mode: Mode,
    stats: Stats,
}

impl<B: Bus> Sx126x<B> {
    pub fn new(bus: B, params: Params) -> Result<Self, Error> {
        params.check()?;
        Ok(Self {
            bus,
            params,
            mode: Mode::Receiving,
            stats: Stats::default(),
        })
    }

    pub fn params(&self) -> &Params {
        &self.params
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn bus(&mut self) -> &mut B {
        &mut self.bus
    }

    fn wait_idle(&mut self) -> Result<(), Error> {
        for _ in 0..BUSY_TRIES {
            if !self.bus.busy() {
                return Ok(());
            }
            self.bus.pause_us(10);
        }
        Err(Error::Busy)
    }

    /// One command: waits for BUSY to go low, then the opcode, the parameters and `answer` octets
    /// of answer (after the status octet). Returns nothing but fills `data`.
    fn command(&mut self, opcode: u8, args: &[u8], data: &mut [u8]) -> Result<(), Error> {
        self.wait_idle()?;
        let mut buffer = [0u8; 270];
        let n = 1 + args.len() + data.len();
        if n > buffer.len() {
            return Err(Error::Params);
        }
        buffer[0] = opcode;
        buffer[1..1 + args.len()].copy_from_slice(args);
        if !self.bus.transfer(&mut buffer[..n]) {
            return Err(Error::Bus);
        }
        data.copy_from_slice(&buffer[1 + args.len()..n]);
        Ok(())
    }

    fn write(&mut self, opcode: u8, args: &[u8]) -> Result<(), Error> {
        self.command(opcode, args, &mut [])
    }

    fn write_register(&mut self, address: u16, value: &[u8]) -> Result<(), Error> {
        self.wait_idle()?;
        let mut buffer = [0u8; 8];
        let n = 3 + value.len();
        if n > buffer.len() {
            return Err(Error::Params);
        }
        buffer[0] = 0x0D;
        buffer[1..3].copy_from_slice(&address.to_be_bytes());
        buffer[3..n].copy_from_slice(value);
        if self.bus.transfer(&mut buffer[..n]) {
            Ok(())
        } else {
            Err(Error::Bus)
        }
    }

    fn status(&mut self) -> Result<u8, Error> {
        self.wait_idle()?;
        let mut buffer = [0xC0, 0];
        if !self.bus.transfer(&mut buffer) {
            return Err(Error::Bus);
        }
        Ok(buffer[1])
    }

    /// Resets the chip and sets everything up. Ends receiving. A chip that does not answer or
    /// is not in standby after the reset gives an error and nothing is ever sent.
    pub fn init(&mut self) -> Result<(), Error> {
        self.bus.reset();
        self.bus.pause_us(2_000);
        self.wait_idle()?;
        self.write(0x80, &[0])?;
        // chip mode 2 (STDBY_RC) in bits 6..4 of the status
        if (self.status()? >> 4) & 7 != 2 {
            return Err(Error::Chip);
        }
        let p = self.params;
        if let Some(t) = p.tcxo {
            // 5 ms to start, in steps of 15.625 us
            self.write(0x97, &[t.voltage_code, 0x00, 0x01, 0x40])?;
        }
        self.write(0x96, &[1])?;
        self.write(0x89, &[0x7F])?;
        self.wait_idle()?;
        if p.dio2_rf_switch {
            self.write(0x9D, &[1])?;
        }
        self.write(0x8A, &[1])?;
        self.set_frequency(p.frequency_hz)?;
        self.write(0x95, &[0x04, 0x07, 0x00, 0x01])?;
        let power = p.power_dbm.clamp(-9, 22) as u8;
        self.write(0x8E, &[power, 0x04])?;
        self.write(0x8F, &[0, 0])?;
        self.write(
            0x8B,
            &[p.sf, p.bandwidth.code(), p.cr, u8::from(p.low_rate())],
        )?;
        self.packet_params(255)?;
        self.write_register(0x0740, &SYNC_WORD.to_be_bytes())?;
        self.write(0x08, &[0x03, 0xFF, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00])?;
        self.write(0x02, &IRQ_ALL.to_be_bytes())?;
        self.mode = Mode::Receiving;
        self.start_receiving()
    }

    fn set_frequency(&mut self, hz: u32) -> Result<(), Error> {
        let step = ((hz as u64) << 25) / 32_000_000;
        self.write(0x86, &(step as u32).to_be_bytes())?;
        let band: [u8; 2] = match hz {
            430_000_000..=440_000_000 => [0x6B, 0x6F],
            470_000_000..=510_000_000 => [0x75, 0x81],
            779_000_000..=787_000_000 => [0xC1, 0xC5],
            863_000_000..=870_000_000 => [0xD7, 0xDB],
            902_000_000..=928_000_000 => [0xE1, 0xE9],
            _ => return Ok(()),
        };
        self.write(0x98, &band)
    }

    fn packet_params(&mut self, len: u8) -> Result<(), Error> {
        let pre = self.params.preamble.to_be_bytes();
        // explicit header, CRC on, normal IQ
        self.write(0x8C, &[pre[0], pre[1], 0, len, 1, 0])
    }

    fn start_receiving(&mut self) -> Result<(), Error> {
        self.write(0x02, &IRQ_ALL.to_be_bytes())?;
        self.packet_params(255)?;
        // continuous receiving
        self.write(0x82, &[0xFF, 0xFF, 0xFF])?;
        self.mode = Mode::Receiving;
        Ok(())
    }

    /// Sends one frame. Refused while another is on the air. `now_ms` starts the deadline: twice
    /// the airtime and a little more, after which `poll` gives up on the transmission.
    pub fn send(&mut self, frame: &[u8], now_ms: u64) -> Result<(), Error> {
        if frame.is_empty() || frame.len() > 255 || self.mode != Mode::Receiving {
            return Err(Error::Refused);
        }
        let result = self.send_now(frame, now_ms);
        if result.is_err() {
            self.stats.send_failed += 1;
            self.recover();
        }
        result
    }

    fn send_now(&mut self, frame: &[u8], now_ms: u64) -> Result<(), Error> {
        self.write(0x80, &[0])?;
        self.write(0x02, &IRQ_ALL.to_be_bytes())?;
        self.packet_params(frame.len() as u8)?;
        self.wait_idle()?;
        let mut buffer = [0u8; 257];
        buffer[0] = 0x0E;
        buffer[2..2 + frame.len()].copy_from_slice(frame);
        if !self.bus.transfer(&mut buffer[..2 + frame.len()]) {
            return Err(Error::Bus);
        }
        // the chip's own timeout is 0 (none); the driver's deadline ends a transmission that
        // never reports
        self.write(0x83, &[0, 0, 0])?;
        let air_ms = self.params.airtime_us(frame.len()) / 1000 + 1;
        self.mode = Mode::Sending {
            deadline_ms: now_ms + 2 * air_ms + 50,
        };
        Ok(())
    }

    /// Back to receiving after a fault: a reset and the full set-up if the chip does not take the
    /// simple way. The node does not restart for it.
    fn recover(&mut self) {
        if self.start_receiving().is_err() {
            self.stats.restarts += 1;
            if self.init().is_err() {
                self.mode = Mode::Receiving;
            }
        }
    }

    fn irq(&mut self) -> Result<u16, Error> {
        let mut answer = [0u8; 3];
        self.command(0x12, &[], &mut answer)?;
        Ok(u16::from_be_bytes([answer[1], answer[2]]))
    }

    /// Looks at the chip: finishes a transmission, takes a received frame into `out`. Cheap when
    /// nothing happened (one line read, no SPI). Never blocks beyond the bounded BUSY wait.
    pub fn poll(&mut self, now_ms: u64, out: &mut [u8; 255]) -> Option<Received> {
        if let Mode::Sending { deadline_ms } = self.mode {
            let flags = if self.bus.dio1() {
                self.irq().unwrap_or(IRQ_TIMEOUT)
            } else if now_ms >= deadline_ms {
                IRQ_TIMEOUT
            } else {
                return None;
            };
            if flags & IRQ_TX_DONE != 0 {
                self.stats.sent += 1;
            } else {
                self.stats.send_failed += 1;
            }
            self.recover();
            return None;
        }
        if !self.bus.dio1() {
            return None;
        }
        let flags = match self.irq() {
            Ok(f) => f,
            Err(_) => {
                self.recover();
                return None;
            }
        };
        let mut found = None;
        if flags & IRQ_RX_DONE != 0 {
            if flags & (IRQ_CRC_ERR | IRQ_HEADER_ERR) != 0 {
                self.stats.damaged += 1;
            } else {
                found = self.read_frame(out);
                if found.is_some() {
                    self.stats.received += 1;
                }
            }
        } else if flags & (IRQ_CRC_ERR | IRQ_HEADER_ERR) != 0 {
            self.stats.damaged += 1;
        }
        // an unexpected timeout or a failed read: receive again
        if self.write(0x02, &IRQ_ALL.to_be_bytes()).is_err() || flags & IRQ_TIMEOUT != 0 {
            self.recover();
        }
        found
    }

    fn read_frame(&mut self, out: &mut [u8; 255]) -> Option<Received> {
        let mut status = [0u8; 3];
        self.command(0x13, &[], &mut status).ok()?;
        let (len, start) = (status[1] as usize, status[2]);
        if len == 0 {
            return None;
        }
        let mut packet = [0u8; 4];
        self.command(0x14, &[], &mut packet).ok()?;
        self.wait_idle().ok()?;
        let mut buffer = [0u8; 258];
        buffer[0] = 0x1E;
        buffer[1] = start;
        if !self.bus.transfer(&mut buffer[..3 + len]) {
            return None;
        }
        out[..len].copy_from_slice(&buffer[3..3 + len]);
        Some(Received {
            len,
            rssi_dbm: -(i16::from(packet[1]) / 2),
            snr_quarter_db: packet[2] as i8,
        })
    }
}

#[cfg(test)]
mod tests;
