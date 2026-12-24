//! Relay misbehaviour against end-to-end sessions. The relays are modelled
//! by a function that sees every packet between the two endpoints and may
//! drop, repeat, reorder or change it.

use super::*;
use im_core::identity::IdentityKey;

type Mutate = Box<dyn FnMut(bool, Vec<u8>) -> Vec<Vec<u8>>>;

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

struct Side {
    key: IdentityKey,
    dest: DestId,
    handshake: Option<Handshake>,
    link: Option<RoutedLink>,
    inbox: VecDeque<Vec<u8>>,
    failed: bool,
}

fn side(seed: u8) -> Side {
    let key = key(seed);
    let dest = DestId::of(&key.peer_id().unwrap());
    Side {
        key,
        dest,
        handshake: None,
        link: None,
        inbox: VecDeque::new(),
        failed: false,
    }
}

/// Node `a` dials, node `b` answers.
struct Duo {
    a: Side,
    b: Side,
    dialled: DestId,
    now: u64,
    mutate: Mutate,
}

impl Duo {
    fn new(mutate: Mutate) -> Self {
        let b = side(2);
        Self::with(mutate, b, None)
    }

    /// `answerer` replaces node `b`; `dialled` is what `a` believes it dials.
    fn with(mutate: Mutate, b: Side, dialled: Option<DestId>) -> Self {
        let mut a = side(1);
        let dialled = dialled.unwrap_or(side(2).dest);
        let (handshake, first) = Handshake::initiate(&a.key, None, None, 0).unwrap();
        a.handshake = Some(handshake);
        let mut duo = Self {
            a,
            b,
            dialled,
            now: 0,
            mutate,
        };
        for packet in first {
            duo.send(true, packet);
        }
        duo
    }

    fn send(&mut self, from_a: bool, packet: Vec<u8>) {
        for out in (self.mutate)(from_a, packet) {
            if from_a {
                self.b.inbox.push_back(out);
            } else {
                self.a.inbox.push_back(out);
            }
        }
    }

    fn dispatch(&mut self, to_a: bool, packet: Vec<u8>) {
        let now = self.now;
        let Some((&kind, body)) = packet.split_first() else {
            return;
        };
        let (me, remote) = if to_a {
            (&mut self.a, self.dialled)
        } else {
            (&mut self.b, self.a.dest)
        };
        let mut out = Vec::new();
        if let Some(link) = &mut me.link {
            link.deliver(kind, body);
        } else if let Some(handshake) = &mut me.handshake {
            match handshake.receive(
                (kind, body),
                (&me.key, &remote),
                &|_, _| true,
                &[],
                now,
                &mut out,
            ) {
                Step::Pending => {}
                Step::Failed => {
                    me.handshake = None;
                    me.failed = true;
                }
                Step::Done(session, proof, _) => {
                    me.handshake = None;
                    me.link = Some(RoutedLink::new(remote, *session, proof, MTU).unwrap());
                }
            }
        } else if kind == FIRST && !to_a {
            if let Some((handshake, first)) = Handshake::respond(&me.key, body, &[], now) {
                me.handshake = Some(handshake);
                out = first;
            }
        }
        for packet in out {
            self.send(to_a, packet);
        }
    }

    fn tick(&mut self) {
        self.now += 10;
        let now = self.now;
        for to_a in [false, true] {
            let me = if to_a { &mut self.a } else { &mut self.b };
            let mut out = Vec::new();
            if let Some(link) = &mut me.link {
                link.advance(10);
            }
            if let Some(handshake) = &mut me.handshake {
                if !handshake.tick(now, &mut out) {
                    me.handshake = None;
                    me.failed = true;
                }
            }
            for packet in out {
                self.send(to_a, packet);
            }
        }
        for to_a in [false, true] {
            let inbox = if to_a {
                std::mem::take(&mut self.a.inbox)
            } else {
                std::mem::take(&mut self.b.inbox)
            };
            for packet in inbox {
                self.dispatch(to_a, packet);
            }
        }
        for to_a in [false, true] {
            let me = if to_a { &mut self.a } else { &mut self.b };
            let mut out = Vec::new();
            if let Some(link) = &mut me.link {
                if link.step().is_err() {
                    me.link = None;
                    me.failed = true;
                } else {
                    out = link.take_outbox();
                }
            }
            for packet in out {
                self.send(to_a, packet);
            }
        }
    }

    fn run_until(&mut self, ticks: usize, done: impl Fn(&Duo) -> bool) -> bool {
        for _ in 0..ticks {
            if done(self) {
                return true;
            }
            self.tick();
        }
        done(self)
    }

    fn established(&self) -> bool {
        self.a.link.is_some() && self.b.link.is_some()
    }

    /// Sends `data` from a to b as records and returns what b received.
    fn transfer(&mut self, data: &[u8]) -> Vec<u8> {
        let mut sent = 0;
        let mut got = Vec::new();
        let mut buffer = vec![0; im_session::MAX_PLAINTEXT];
        for _ in 0..60_000 {
            if sent < data.len() {
                let end = (sent + 3_000).min(data.len());
                if let Some(link) = &mut self.a.link {
                    if link.send(&data[sent..end]).is_ok() {
                        sent = end;
                    }
                }
            }
            self.tick();
            if let Some(link) = &mut self.b.link {
                while let Ok(n) = link.receive(&mut buffer) {
                    got.extend_from_slice(&buffer[..n]);
                }
            }
            if got.len() >= data.len() {
                break;
            }
        }
        got
    }
}

fn clean() -> Mutate {
    Box::new(|_, packet| vec![packet])
}

fn pattern(len: usize) -> Vec<u8> {
    (0..len).map(|i| (i * 31 % 251) as u8).collect()
}

fn lcg(state: &mut u64) -> u64 {
    *state = state
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    *state >> 33
}

#[test]
fn a_clean_path_establishes_and_transfers() {
    let mut duo = Duo::new(clean());
    assert!(duo.run_until(500, |d| d.established()));
    let data = pattern(100_000);
    assert!(duo.transfer(&data) == data);
}

#[test]
fn every_single_dropped_handshake_packet_is_repaired() {
    for dropped in 0..8usize {
        let mut count = 0;
        let mutate: Mutate = Box::new(move |_, packet| {
            count += 1;
            if count - 1 == dropped {
                vec![]
            } else {
                vec![packet]
            }
        });
        let mut duo = Duo::new(mutate);
        assert!(duo.run_until(3_000, |d| d.established()), "drop {dropped}");
        let data = pattern(20_000);
        assert!(duo.transfer(&data) == data, "drop {dropped}");
    }
}

#[test]
fn a_dead_path_ends_the_handshake_in_bounded_time() {
    let mut duo = Duo::new(Box::new(|_, _| vec![]));
    assert!(duo.run_until(3_000, |d| d.a.failed));
    assert!(duo.a.handshake.is_none() && duo.a.link.is_none());
}

#[test]
fn duplicated_packets_change_nothing() {
    let mutate: Mutate = Box::new(|_, packet| vec![packet.clone(), packet]);
    let mut duo = Duo::new(mutate);
    assert!(duo.run_until(1_000, |d| d.established()));
    let data = pattern(80_000);
    assert!(duo.transfer(&data) == data);
}

#[test]
fn reordered_packets_still_deliver_in_order() {
    // Every second packet of each direction overtakes the one before it.
    let mut held: [Option<Vec<u8>>; 2] = [None, None];
    let mutate: Mutate = Box::new(move |from_a, packet| {
        let slot = &mut held[usize::from(from_a)];
        match slot.take() {
            Some(earlier) => vec![packet, earlier],
            None => {
                *slot = Some(packet);
                vec![]
            }
        }
    });
    let mut duo = Duo::new(mutate);
    assert!(duo.run_until(5_000, |d| d.established()));
    let data = pattern(60_000);
    assert!(duo.transfer(&data) == data);
}

#[test]
fn the_first_tampered_packet_of_each_kind_is_repaired() {
    let mut seen = [false; 8];
    let mutate: Mutate = Box::new(move |_, mut packet| {
        let kind = usize::from(packet[0]);
        if kind < seen.len() && !seen[kind] {
            seen[kind] = true;
            let at = packet.len() / 2;
            packet[at] ^= 0x40;
        }
        vec![packet]
    });
    let mut duo = Duo::new(mutate);
    assert!(duo.run_until(5_000, |d| d.established()));
    let data = pattern(40_000);
    assert!(duo.transfer(&data) == data);
}

#[test]
fn a_relay_that_tampers_with_every_handshake_packet_gets_nothing() {
    let mutate: Mutate = Box::new(|_, mut packet| {
        if packet[0] != DATA {
            let at = packet.len() / 2;
            packet[at] ^= 1;
        }
        vec![packet]
    });
    let mut duo = Duo::new(mutate);
    duo.run_until(3_000, |d| d.a.failed);
    assert!(duo.a.link.is_none() && duo.b.link.is_none());
}

#[test]
fn a_relay_cannot_impersonate_the_destination() {
    // The relay answers the dial itself with its own identity.
    let intruder = Side {
        key: key(7),
        dest: DestId::of(&key(7).peer_id().unwrap()),
        ..side(7)
    };
    let honest = side(2).dest;
    let mut duo = Duo::with(clean(), intruder, Some(honest));
    duo.run_until(3_000, |d| d.a.failed);
    assert!(duo.a.failed);
    assert!(duo.a.link.is_none());
}

#[test]
fn a_relay_cannot_change_the_data_of_a_session() {
    let mut state = 12345u64;
    let mutate: Mutate = Box::new(move |_, mut packet| {
        if packet[0] != DATA {
            return vec![packet];
        }
        // Flip a bit in a third of the data packets.
        if lcg(&mut state).is_multiple_of(3) {
            let at = 1 + (lcg(&mut state) as usize) % (packet.len() - 1);
            packet[at] ^= 1 << (lcg(&mut state) % 8);
        }
        vec![packet]
    });
    let mut duo = Duo::new(mutate);
    assert!(duo.run_until(1_000, |d| d.established()));
    let data = pattern(60_000);
    assert!(duo.transfer(&data) == data);
}

#[test]
fn replayed_packets_are_not_delivered_twice() {
    let mut recorded: Vec<Vec<u8>> = Vec::new();
    let mut state = 99u64;
    let mutate: Mutate = Box::new(move |from_a, packet| {
        let mut out = vec![packet.clone()];
        if packet[0] == DATA {
            recorded.push(packet);
            // Replay an old packet of a random earlier position each time.
            let index = (lcg(&mut state) as usize) % recorded.len();
            let old = recorded[index].clone();
            if from_a {
                out.push(old);
            }
        }
        out
    });
    let mut duo = Duo::new(mutate);
    assert!(duo.run_until(1_000, |d| d.established()));
    let data = pattern(50_000);
    let got = duo.transfer(&data);
    assert!(got == data, "received {} bytes", got.len());
}

#[test]
fn a_lossy_reordering_tampering_path_still_delivers_exactly() {
    let mut state = 7u64;
    let mut held: Option<Vec<u8>> = None;
    let mutate: Mutate = Box::new(move |_, mut packet| {
        if packet[0] != DATA {
            return vec![packet];
        }
        let roll = lcg(&mut state) % 100;
        if roll < 8 {
            return vec![];
        }
        if roll < 14 {
            let at = 1 + (lcg(&mut state) as usize) % (packet.len() - 1);
            packet[at] ^= 0x10;
        }
        if roll < 22 {
            return vec![packet.clone(), packet];
        }
        if roll < 30 {
            return match held.take() {
                Some(earlier) => vec![packet, earlier],
                None => {
                    held = Some(packet);
                    vec![]
                }
            };
        }
        vec![packet]
    });
    let mut duo = Duo::new(mutate);
    assert!(duo.run_until(1_000, |d| d.established()));
    let data = pattern(150_000);
    assert!(duo.transfer(&data) == data);
}

#[test]
fn a_lost_responder_proof_is_repeated() {
    // Drop the first two proofs of the responder.
    let mut dropped = 0;
    let mutate: Mutate = Box::new(move |from_a, packet| {
        if !from_a && packet[0] == PROOF_RESPONDER && dropped < 2 {
            dropped += 1;
            return vec![];
        }
        vec![packet]
    });
    let mut duo = Duo::new(mutate);
    assert!(duo.run_until(3_000, |d| d.established()));
}
