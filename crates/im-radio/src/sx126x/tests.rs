use super::*;

/// A chip that records every command and answers the few that the driver reads.
#[derive(Default)]
struct Chip {
    log: std::vec::Vec<std::vec::Vec<u8>>,
    busy_forever: bool,
    dio1: bool,
    irq: u16,
    frame: std::vec::Vec<u8>,
    rssi: u8,
    snr: i8,
    fail_bus: bool,
    resets: u32,
    /// Chip mode the status reports.
    mode: u8,
    /// A chip that does not go into standby when told to.
    stuck: bool,
}

impl Bus for Chip {
    fn transfer(&mut self, buffer: &mut [u8]) -> bool {
        if self.fail_bus {
            return false;
        }
        self.log.push(buffer.to_vec());
        match buffer[0] {
            0xC0 => buffer[1] = self.mode << 4,
            0x12 => {
                buffer[2..4].copy_from_slice(&self.irq.to_be_bytes());
            }
            0x13 => {
                buffer[2] = self.frame.len() as u8;
                buffer[3] = 0;
            }
            0x14 => {
                buffer[2] = self.rssi;
                buffer[3] = self.snr as u8;
            }
            0x1E => {
                let n = buffer.len() - 3;
                buffer[3..].copy_from_slice(&self.frame[..n]);
            }
            0x80 if !self.stuck => self.mode = 2,
            0x83 => self.mode = 6,
            0x82 => self.mode = 5,
            0x02 => {
                self.irq = 0;
                self.dio1 = false;
            }
            _ => {}
        }
        true
    }
    fn busy(&mut self) -> bool {
        self.busy_forever
    }
    fn dio1(&mut self) -> bool {
        self.dio1
    }
    fn reset(&mut self) {
        self.resets += 1;
    }
    fn pause_us(&mut self, _us: u32) {}
}

fn eu() -> Params {
    Params {
        frequency_hz: 868_100_000,
        sf: 7,
        bandwidth: Bandwidth::Khz125,
        cr: 1,
        preamble: 8,
        power_dbm: 14,
        tcxo: Some(Tcxo { voltage_code: 2 }),
        dio2_rf_switch: true,
    }
}

fn ready() -> Sx126x<Chip> {
    let mut chip = Sx126x::new(
        Chip {
            mode: 2,
            ..Chip::default()
        },
        eu(),
    )
    .unwrap();
    chip.init().unwrap();
    chip
}

fn commands(chip: &mut Sx126x<Chip>, opcode: u8) -> usize {
    chip.bus().log.iter().filter(|c| c[0] == opcode).count()
}

#[test]
fn the_airtime_is_the_one_of_the_data_sheet() {
    // 20 octets at SF7, 125 kHz, 4/5, 8 preamble symbols: 56.576 ms
    assert_eq!(eu().airtime_us(20), 56_576);
    // SF12 at 125 kHz turns the low data rate optimisation on: 1.319 s for 20 octets
    let slow = Params { sf: 12, ..eu() };
    assert!(slow.low_rate());
    assert_eq!(slow.airtime_us(20), 1_318_912);
    // Longer frames take longer, at a higher spreading factor much longer.
    assert!(eu().airtime_us(255) > eu().airtime_us(20));
    assert!(Params { sf: 10, ..eu() }.airtime_us(20) > 4 * eu().airtime_us(20));
}

#[test]
fn the_set_up_follows_the_chip_manual() {
    let mut chip = ready();
    let log = &chip.bus().log;
    // standby, TCXO on DIO3, DC-DC, calibration, RF switch on DIO2, LoRa packet type
    let order: std::vec::Vec<u8> = log.iter().map(|c| c[0]).collect();
    let at = |op: u8| order.iter().position(|o| *o == op).unwrap();
    assert!(
        at(0x80) < at(0x97) && at(0x97) < at(0x89) && at(0x89) < at(0x8A) && at(0x8A) < at(0x86)
    );
    assert!(log.contains(&std::vec![0x8A, 1]));
    // 868.1 MHz in steps of 32 MHz / 2^25
    assert!(log.contains(&std::vec![0x86, 0x36, 0x41, 0x99, 0x99]));
    // image calibration of the 863 to 870 MHz band
    assert!(log.contains(&std::vec![0x98, 0xD7, 0xDB]));
    assert!(log.contains(&std::vec![0x8B, 7, 4, 1, 0]));
    assert!(log.contains(&std::vec![0x0D, 0x07, 0x40, 0x14, 0x24]));
    // the node does not send during the set-up and ends receiving
    assert_eq!(commands(&mut chip, 0x83), 0);
    assert_eq!(chip.bus().log.last().unwrap()[0], 0x82);
}

#[test]
fn a_chip_that_does_not_answer_gives_an_error_and_never_hangs() {
    let mut dead = Sx126x::new(
        Chip {
            busy_forever: true,
            ..Chip::default()
        },
        eu(),
    )
    .unwrap();
    assert_eq!(dead.init(), Err(Error::Busy));
    let mut wrong = Sx126x::new(
        Chip {
            stuck: true,
            ..Chip::default()
        },
        eu(),
    )
    .unwrap();
    assert_eq!(wrong.init(), Err(Error::Chip));
    assert_eq!(wrong.bus().log.iter().filter(|c| c[0] == 0x83).count(), 0);
    let mut broken = Sx126x::new(
        Chip {
            fail_bus: true,
            ..Chip::default()
        },
        eu(),
    )
    .unwrap();
    assert_eq!(broken.init(), Err(Error::Bus));
}

#[test]
fn bad_parameters_are_refused_before_the_chip_is_touched() {
    for bad in [
        Params { sf: 4, ..eu() },
        Params { sf: 13, ..eu() },
        Params { cr: 0, ..eu() },
        Params {
            power_dbm: 23,
            ..eu()
        },
        Params {
            frequency_hz: 1,
            ..eu()
        },
        Params {
            tcxo: Some(Tcxo { voltage_code: 9 }),
            ..eu()
        },
    ] {
        assert!(Sx126x::new(Chip::default(), bad).is_err());
    }
}

#[test]
fn a_frame_goes_out_once_and_the_chip_returns_to_receiving() {
    let mut chip = ready();
    chip.send(b"hello", 1_000).unwrap();
    let log = chip.bus().log.clone();
    let write = log.iter().find(|c| c[0] == 0x0E).unwrap();
    assert_eq!(&write[..], &[0x0E, 0, b'h', b'e', b'l', b'l', b'o']);
    // packet length 5 in the last packet parameters before the transmission
    let params = log.iter().rev().find(|c| c[0] == 0x8C).unwrap();
    assert_eq!(params[4], 5);
    assert_eq!(log.last().unwrap(), &std::vec![0x83, 0, 0, 0]);
    // a second frame is refused while the first is on the air
    assert_eq!(chip.send(b"x", 1_001), Err(Error::Refused));
    let mut out = [0u8; 255];
    assert!(chip.poll(1_010, &mut out).is_none());
    chip.bus().irq = IRQ_TX_DONE;
    chip.bus().dio1 = true;
    assert!(chip.poll(1_020, &mut out).is_none());
    assert_eq!(chip.stats().sent, 1);
    assert_eq!(chip.bus().log.last().unwrap()[0], 0x82);
    chip.send(b"again", 1_100).unwrap();
}

#[test]
fn a_transmission_that_never_reports_ends_at_its_deadline() {
    let mut chip = ready();
    chip.send(b"hello", 0).unwrap();
    let mut out = [0u8; 255];
    assert!(chip.poll(10, &mut out).is_none());
    assert_eq!(chip.stats().send_failed, 0);
    assert!(chip.poll(500, &mut out).is_none());
    assert_eq!(chip.stats().send_failed, 1);
    assert_eq!(chip.stats().restarts, 0);
    assert_eq!(chip.bus().log.last().unwrap()[0], 0x82);
    chip.send(b"next", 600).unwrap();
}

#[test]
fn a_received_frame_comes_with_its_signal_and_a_damaged_one_is_dropped() {
    let mut chip = ready();
    chip.bus().frame = std::vec![1, 2, 3, 4];
    chip.bus().rssi = 150;
    chip.bus().snr = -22;
    chip.bus().irq = IRQ_RX_DONE;
    chip.bus().dio1 = true;
    let mut out = [0u8; 255];
    let got = chip.poll(5, &mut out).unwrap();
    assert_eq!(
        got,
        Received {
            len: 4,
            rssi_dbm: -75,
            snr_quarter_db: -22
        }
    );
    assert_eq!(&out[..4], &[1, 2, 3, 4]);
    assert_eq!(chip.stats().received, 1);
    chip.bus().irq = IRQ_RX_DONE | IRQ_CRC_ERR;
    chip.bus().dio1 = true;
    assert!(chip.poll(6, &mut out).is_none());
    assert_eq!(chip.stats().damaged, 1);
    // nothing on DIO1: no SPI traffic at all
    let before = chip.bus().log.len();
    assert!(chip.poll(7, &mut out).is_none());
    assert_eq!(chip.bus().log.len(), before);
}

#[test]
fn a_failed_send_returns_to_receiving_and_refuses_oversized_frames() {
    let mut chip = ready();
    assert_eq!(chip.send(&[0; 256], 0), Err(Error::Refused));
    assert_eq!(chip.send(&[], 0), Err(Error::Refused));
    chip.bus().fail_bus = true;
    assert_eq!(chip.send(b"x", 0), Err(Error::Bus));
    assert_eq!(chip.stats().send_failed, 1);
    chip.bus().fail_bus = false;
    chip.send(b"x", 1).unwrap();
}
