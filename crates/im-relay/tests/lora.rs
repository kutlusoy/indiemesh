//! Two relays over simulated SX1262 chips that share one band: they find each other, shake hands
//! and link through the driver, the radio adapter and the relay, as over ESP-NOW. A closed gate
//! keeps a chip silent.

use im_core::identity::IdentityKey;
use im_radio::sx126x::{Bandwidth, Bus, Params};
use im_relay::{
    lora::{Closed, Gate, LoraRadio},
    Relay, Settings, State,
};
use im_session::EntropyError;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct Air {
    chips: Vec<Chip>,
    transmissions: usize,
}

#[derive(Default)]
struct Chip {
    irq: u16,
    inbox: Vec<Vec<u8>>,
    writing: Vec<u8>,
    current: Vec<u8>,
    mode: u8,
}

struct Wire {
    air: Rc<RefCell<Air>>,
    id: usize,
}

impl Bus for Wire {
    fn transfer(&mut self, b: &mut [u8]) -> bool {
        let mut air = self.air.borrow_mut();
        match b[0] {
            0x80 => air.chips[self.id].mode = 2,
            0xC0 => b[1] = air.chips[self.id].mode << 4,
            0x0E => air.chips[self.id].writing = b[2..].to_vec(),
            0x83 => {
                air.transmissions += 1;
                let frame = air.chips[self.id].writing.clone();
                air.chips[self.id].irq |= 0x0001;
                for (n, chip) in air.chips.iter_mut().enumerate() {
                    if n != self.id {
                        chip.inbox.push(frame.clone());
                        chip.irq |= 0x0002;
                    }
                }
            }
            0x12 => {
                let irq = air.chips[self.id].irq;
                b[2..4].copy_from_slice(&irq.to_be_bytes());
            }
            0x02 => air.chips[self.id].irq = 0,
            0x13 => {
                let chip = &mut air.chips[self.id];
                chip.current = if chip.inbox.is_empty() {
                    Vec::new()
                } else {
                    chip.inbox.remove(0)
                };
                b[2] = chip.current.len() as u8;
                b[3] = 0;
            }
            0x14 => {
                b[2] = 120;
                b[3] = 20;
            }
            0x1E => {
                let n = b.len() - 3;
                let chip = &air.chips[self.id];
                b[3..].copy_from_slice(&chip.current[..n]);
            }
            _ => {}
        }
        true
    }
    fn busy(&mut self) -> bool {
        false
    }
    fn dio1(&mut self) -> bool {
        self.air.borrow().chips[self.id].irq != 0
    }
    fn reset(&mut self) {}
    fn pause_us(&mut self, _: u32) {}
}

struct Open;

impl Gate for Open {
    fn allow(&mut self, _: u64, _: u64) -> bool {
        true
    }
}

fn params() -> Params {
    Params {
        frequency_hz: 868_100_000,
        sf: 7,
        bandwidth: Bandwidth::Khz125,
        cr: 1,
        preamble: 8,
        power_dbm: 14,
        tcxo: None,
        dio2_rf_switch: true,
    }
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn settings() -> Settings {
    let mut s = Settings::lite();
    s.beacon_ms = 200;
    s
}

fn wire(air: &Rc<RefCell<Air>>) -> Wire {
    let mut a = air.borrow_mut();
    a.chips.push(Chip::default());
    Wire {
        air: air.clone(),
        id: a.chips.len() - 1,
    }
}

#[test]
fn two_relays_link_over_lora_and_a_closed_gate_keeps_a_chip_silent() {
    let air = Rc::new(RefCell::new(Air::default()));
    let key = |s: u8| IdentityKey::from_seed(&[s; 32]).unwrap();
    let mut a = Relay::new(
        key(1),
        settings(),
        LoraRadio::open(wire(&air), params(), Open).unwrap(),
        entropy,
        1 << 18,
    )
    .unwrap();
    let mut b = Relay::new(
        key(2),
        settings(),
        LoraRadio::open(wire(&air), params(), Open).unwrap(),
        entropy,
        1 << 18,
    )
    .unwrap();
    for now in 0..20_000u64 {
        // The chips are half duplex: two that beacon in the same millisecond never hear each
        // other, so the second one starts a little later, as two real boards do.
        a.radio_mut().tick(now);
        a.poll(now);
        if now >= 37 {
            b.radio_mut().tick(now);
            b.poll(now - 37);
        }
        if a.neighbours() == 1 && b.neighbours() == 1 {
            break;
        }
    }
    assert_eq!((a.neighbours(), b.neighbours()), (1, 1));
    assert_eq!(a.state(20_000), State::Neighbour);
    assert!(air.borrow().transmissions > 2);
    assert!(a.radio_mut().last_signal.is_some());

    // A radio whose gate is closed hears the others, and says nothing.
    let quiet = Rc::new(RefCell::new(Air::default()));
    let mut talker = Relay::new(
        key(3),
        settings(),
        LoraRadio::open(wire(&quiet), params(), Open).unwrap(),
        entropy,
        1 << 18,
    )
    .unwrap();
    let mut listener = Relay::new(
        key(4),
        settings(),
        LoraRadio::open(wire(&quiet), params(), Closed).unwrap(),
        entropy,
        1 << 18,
    )
    .unwrap();
    for now in 0..5_000u64 {
        talker.radio_mut().tick(now);
        talker.poll(now);
        listener.radio_mut().tick(now);
        listener.poll(now);
    }
    assert_eq!(listener.neighbours(), 0);
    let sent_by_listener = quiet.borrow().transmissions;
    // every transmission came from the talker: its beacons, 25 in 5 seconds at most
    assert!(sent_by_listener > 0 && sent_by_listener <= 26);
}
