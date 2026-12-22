use super::*;
use std::vec;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

#[derive(Clone, Copy)]
struct Path {
    /// Per mille.
    loss: u64,
    duplicate: u64,
    delay_min: u64,
    delay_max: u64,
}

impl Path {
    const CLEAN: Path = Path {
        loss: 0,
        duplicate: 0,
        delay_min: 10,
        delay_max: 10,
    };
    const BAD: Path = Path {
        loss: 100,
        duplicate: 50,
        delay_min: 5,
        delay_max: 60,
    };
}

struct Sim {
    a: Transport,
    b: Transport,
    to_b: Vec<(u64, Vec<u8>)>,
    to_a: Vec<(u64, Vec<u8>)>,
    rng: Rng,
    path: Path,
    now: u64,
    b_silent: bool,
}

impl Sim {
    fn new(path: Path, seed: u64) -> Self {
        Self::with_config(path, seed, Config::new(1000))
    }

    fn with_config(path: Path, seed: u64, config: Config) -> Self {
        Self {
            a: Transport::new(config, 0).unwrap(),
            b: Transport::new(config, 0).unwrap(),
            to_b: Vec::new(),
            to_a: Vec::new(),
            rng: Rng(seed),
            path,
            now: 0,
            b_silent: false,
        }
    }

    fn launch(rng: &mut Rng, path: Path, now: u64, wire: &mut Vec<(u64, Vec<u8>)>, packet: &[u8]) {
        let copies = if rng.below(1000) < path.duplicate {
            2
        } else {
            1
        };
        for _ in 0..copies {
            if rng.below(1000) < path.loss {
                continue;
            }
            let delay = path.delay_min + rng.below(path.delay_max - path.delay_min + 1);
            wire.push((now + delay, packet.to_vec()));
        }
    }

    fn step(&mut self) {
        let mut buffer = [0; 2048];
        while let Some(n) = self.a.poll_transmit(self.now, &mut buffer) {
            Self::launch(
                &mut self.rng,
                self.path,
                self.now,
                &mut self.to_b,
                &buffer[..n],
            );
        }
        if !self.b_silent {
            while let Some(n) = self.b.poll_transmit(self.now, &mut buffer) {
                Self::launch(
                    &mut self.rng,
                    self.path,
                    self.now,
                    &mut self.to_a,
                    &buffer[..n],
                );
            }
        }
        let now = self.now;
        let (due, later): (Vec<_>, Vec<_>) = self.to_b.drain(..).partition(|(at, _)| *at <= now);
        self.to_b = later;
        for (_, packet) in due {
            if !self.b_silent {
                let _ = self.b.receive(&packet, now);
            }
        }
        let (due, later): (Vec<_>, Vec<_>) = self.to_a.drain(..).partition(|(at, _)| *at <= now);
        self.to_a = later;
        for (_, packet) in due {
            let _ = self.a.receive(&packet, now);
        }
        self.now += 1;
    }
}

fn record(i: u32, len: usize) -> Vec<u8> {
    let mut data = vec![(i % 251) as u8; len];
    data[..4].copy_from_slice(&i.to_be_bytes());
    data
}

fn length(i: u32) -> usize {
    16 + (i as usize * 37) % 985
}

/// Sends `count` records from `a` to `b` and checks order and content.
fn transfer(sim: &mut Sim, count: u32, limit_ms: u64) -> u64 {
    let mut sent = 0;
    let mut received = 0;
    while received < count {
        assert!(sim.now < limit_ms, "stalled at {received}/{count}");
        while sent < count && sim.a.send(&record(sent, length(sent))).is_ok() {
            sent += 1;
        }
        sim.step();
        while let Some(data) = sim.b.pop() {
            assert_eq!(
                data,
                record(received, length(received)),
                "record {received}"
            );
            received += 1;
        }
    }
    sim.now
}

#[test]
fn a_clean_path_fills_the_window() {
    let mut sim = Sim::new(Path::CLEAN, 1);
    let end = transfer(&mut sim, 1000, 10_000);
    // 1000 records at up to 64 per round trip of 20 ms.
    assert!(end < 2_000, "took {end} ms");
}

#[test]
fn loss_duplication_and_reordering_do_not_change_the_stream() {
    for seed in 1..=5 {
        let mut sim = Sim::new(Path::BAD, seed);
        transfer(&mut sim, 1500, 600_000);
    }
}

#[test]
fn heavy_loss_still_delivers() {
    let path = Path {
        loss: 300,
        duplicate: 100,
        delay_min: 5,
        delay_max: 40,
    };
    let mut sim = Sim::new(path, 9);
    transfer(&mut sim, 300, 3_000_000);
}

#[test]
fn both_directions_carry_a_stream_at_once() {
    let mut sim = Sim::new(Path::BAD, 4);
    let (mut sa, mut sb, mut ra, mut rb) = (0, 0, 0, 0);
    let count = 400;
    while ra < count || rb < count {
        assert!(sim.now < 600_000);
        while sa < count && sim.a.send(&record(sa, length(sa))).is_ok() {
            sa += 1;
        }
        while sb < count && sim.b.send(&record(sb, length(sb))).is_ok() {
            sb += 1;
        }
        sim.step();
        while let Some(data) = sim.b.pop() {
            assert_eq!(data, record(rb, length(rb)));
            rb += 1;
        }
        while let Some(data) = sim.a.pop() {
            assert_eq!(data, record(ra, length(ra)));
            ra += 1;
        }
    }
}

#[test]
fn a_slow_reader_stops_the_sender_and_loses_nothing() {
    let mut config = Config::new(1000);
    config.delivered_cap = 8;
    config.send_queue = 16;
    let mut sim = Sim::with_config(Path::CLEAN, 2, config);
    let mut sent = 0;
    let mut blocked = false;
    for _ in 0..3000 {
        match sim.a.send(&record(sent, 100)) {
            Ok(()) => sent += 1,
            Err(Error::WouldBlock) => blocked = true,
            Err(error) => panic!("{error:?}"),
        }
        sim.step();
    }
    assert!(blocked);
    // Nothing was popped, so only the delivered records, the window and the
    // send queue hold data.
    assert!(sent <= 8 + 16 + 64);
    let mut received = 0;
    while received < sent {
        assert!(sim.now < 200_000, "stalled at {received}/{sent}");
        while let Some(data) = sim.b.pop() {
            assert_eq!(data, record(received, 100));
            received += 1;
        }
        sim.step();
    }
}

#[test]
fn a_silent_peer_ends_the_link_within_a_bound() {
    let mut sim = Sim::new(Path::CLEAN, 3);
    sim.b_silent = true;
    sim.a.send(&record(0, 100)).unwrap();
    while !sim.a.is_dead() {
        assert!(sim.now < 120_000);
        sim.step();
    }
    assert_eq!(sim.a.send(&record(1, 100)), Err(Error::Closed));
}

#[test]
fn keepalives_hold_an_idle_link_open() {
    let mut sim = Sim::new(Path::CLEAN, 5);
    for _ in 0..120_000 {
        sim.step();
    }
    assert!(!sim.a.is_dead() && !sim.b.is_dead());
    transfer(&mut sim, 50, 200_000);
}

#[test]
fn an_idle_link_sends_only_occasional_keepalives() {
    let mut sim = Sim::new(Path::CLEAN, 6);
    let mut packets = 0;
    let mut buffer = [0; 2048];
    for _ in 0..60_000 {
        while let Some(n) = sim.a.poll_transmit(sim.now, &mut buffer) {
            packets += 1;
            let _ = sim.b.receive(&buffer[..n], sim.now);
        }
        while let Some(n) = sim.b.poll_transmit(sim.now, &mut buffer) {
            let _ = sim.a.receive(&buffer[..n], sim.now);
        }
        sim.now += 1;
    }
    assert!(packets <= 30, "{packets} packets in a minute");
}

#[test]
fn an_orderly_close_follows_the_last_record() {
    let mut sim = Sim::new(Path::BAD, 7);
    for i in 0..10 {
        sim.a.send(&record(i, 50)).unwrap();
    }
    sim.a.close();
    assert_eq!(sim.a.send(&record(10, 50)), Err(Error::Closed));
    let mut received = 0;
    while !sim.b.peer_closed() || received < 10 {
        assert!(sim.now < 100_000);
        sim.step();
        while let Some(data) = sim.b.pop() {
            assert_eq!(data, record(received, 50));
            received += 1;
        }
    }
}

#[test]
fn malformed_packets_change_nothing() {
    let mut t = Transport::new(Config::new(1000), 0).unwrap();
    let mut ack = [0u8; ACK_LEN];
    ack[0] = ACK;
    // Acknowledges a record that was never sent.
    ack[1..5].copy_from_slice(&5u32.to_be_bytes());
    for bad in [
        &[][..],
        &[0xFF],
        &[DATA],
        &[DATA, 0, 0, 0, 0],
        &[ACK, 1, 2],
        &[PING, 0],
        &ack[..],
    ] {
        assert_eq!(t.receive(bad, 1), Err(Error::Malformed), "{bad:?}");
    }
    let mut oversized = vec![DATA, 0, 0, 0, 0];
    oversized.extend_from_slice(&[0; 1001]);
    assert_eq!(t.receive(&oversized, 1), Err(Error::Malformed));
    assert!(t.pop().is_none());
    assert!(!t.is_dead());
}

#[test]
fn bounds_hold() {
    let mut t = Transport::new(Config::new(100), 0).unwrap();
    assert_eq!(t.send(&[0; 101]), Err(Error::TooLarge));
    for _ in 0..128 {
        t.send(&[0; 10]).unwrap();
    }
    assert_eq!(t.send(&[0; 10]), Err(Error::WouldBlock));
    let mut bad = Config::new(100);
    bad.window = 65;
    assert!(Transport::new(bad, 0).is_err());
    let mut bad = Config::new(100);
    bad.idle_ms = bad.keepalive_ms;
    assert!(Transport::new(bad, 0).is_err());
}
