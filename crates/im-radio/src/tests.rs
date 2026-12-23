use crate::{
    frame::{cobs_decode, cobs_encode, Message, Region},
    soft::{Medium, Soft},
    Dongle, Error, Info, RadioPort, Wire, LORA,
};
use std::{io, time::Duration};

const INFO: Info = Info {
    class: LORA,
    mtu: 100,
    budget: 300,
    cost: 900,
};
const WAIT: Duration = Duration::from_millis(200);

fn pair() -> (Dongle<Soft>, Dongle<Soft>) {
    let air = Medium::default();
    let mut a = Dongle::open(Soft::new(&air, INFO)).unwrap();
    let mut b = Dongle::open(Soft::new(&air, INFO)).unwrap();
    a.set_region(Region::Eu868).unwrap();
    b.set_region(Region::Eu868).unwrap();
    (a, b)
}

#[test]
fn cobs_round_trips_every_shape() {
    for len in [0usize, 1, 2, 253, 254, 255, 256, 600] {
        for fill in [0u8, 1, 7] {
            let data = vec![fill; len];
            let enc = cobs_encode(&data);
            assert!(!enc.contains(&0), "{len}/{fill}");
            assert_eq!(cobs_decode(&enc).unwrap(), data, "{len}/{fill}");
        }
    }
    let mixed: Vec<u8> = (0..=255).collect();
    assert_eq!(cobs_decode(&cobs_encode(&mixed)).unwrap(), mixed);
}

#[test]
fn messages_round_trip_and_damage_is_refused() {
    let all = [
        Message::Ask,
        Message::Info(INFO),
        Message::SetRegion(Region::Open),
        Message::Send(vec![0, 1, 0, 2]),
        Message::Refused(2),
        Message::Recv {
            rssi: -100,
            snr: -5,
            data: vec![9; 50],
        },
    ];
    for m in all {
        let wire = m.encode();
        let body = &wire[..wire.len() - 1];
        assert_eq!(Message::decode(body).as_ref(), Some(&m));
        for at in 0..body.len() {
            let mut bad = body.to_vec();
            bad[at] ^= 0x10;
            assert_ne!(Message::decode(&bad).as_ref(), Some(&m), "{at}");
        }
        for cut in 0..body.len() {
            assert_ne!(Message::decode(&body[..cut]).as_ref(), Some(&m));
        }
    }
}

#[test]
fn frames_cross_the_air_between_two_dongles() {
    let (mut a, mut b) = pair();
    assert_eq!(a.info(), INFO);
    a.send(b"hello over lora").unwrap();
    let got = b.receive(WAIT).unwrap().unwrap();
    assert_eq!(got.data, b"hello over lora");
    assert_eq!(got.rssi, -90);
    assert_eq!(a.receive(Duration::from_millis(20)).unwrap(), None);
}

#[test]
fn no_region_means_listen_only() {
    let air = Medium::default();
    let mut a = Dongle::open(Soft::new(&air, INFO)).unwrap();
    assert_eq!(a.send(b"x"), Err(Error::NoRegion));
}

#[test]
fn the_budget_and_the_mtu_are_enforced() {
    let (mut a, _b) = pair();
    assert_eq!(a.send(&[1; 101]), Err(Error::TooLarge));
    assert_eq!(a.send(&[]), Err(Error::TooLarge));
    for _ in 0..3 {
        a.send(&[1; 100]).unwrap();
    }
    assert_eq!(a.send(b"one more"), Err(Error::Budget));
}

struct Noisy(Soft, bool);

impl Wire for Noisy {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(bytes)
    }
    fn read(&mut self, buf: &mut [u8], wait: Duration) -> io::Result<usize> {
        let n = self.0.read(buf, wait)?;
        if n > 8 && self.1 {
            // Damage the first frame near its start; the rest arrives intact.
            buf[3] ^= 0x55;
            self.1 = false;
        }
        Ok(n)
    }
}

#[test]
fn a_damaged_frame_is_dropped_and_the_stream_resynchronises() {
    let air = Medium::default();
    let mut a = Dongle::open(Soft::new(&air, INFO)).unwrap();
    let mut b = Dongle::open(Noisy(Soft::new(&air, INFO), false)).unwrap();
    a.set_region(Region::Eu868).unwrap();
    a.send(b"first").unwrap();
    a.send(b"second").unwrap();
    b.wire.1 = true;
    let got = b.receive(WAIT).unwrap().unwrap();
    assert_eq!(got.data, b"second");
    assert_eq!(b.receive(Duration::from_millis(20)).unwrap(), None);
}

#[test]
fn a_dead_dongle_is_reported() {
    struct Silent;
    impl Wire for Silent {
        fn write_all(&mut self, _: &[u8]) -> io::Result<()> {
            Ok(())
        }
        fn read(&mut self, _: &mut [u8], wait: Duration) -> io::Result<usize> {
            std::thread::sleep(wait.min(Duration::from_millis(50)));
            Ok(0)
        }
    }
    assert!(matches!(Dongle::open(Silent), Err(Error::Protocol)));
}
