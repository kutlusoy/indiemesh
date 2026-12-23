//! Every decoder must survive arbitrary and mutated input without panicking.
//! A cheap stand-in for fuzzing that runs in CI on stable.

use im_backup::{code, shares::Share};
use im_core::address::{self, Address};
use im_core::identity::PeerId;
use im_core::trust::{Introduction, Invitation, Revocation};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next() as u8).collect()
    }
}

fn run(seed: u64, mut f: impl FnMut(&[u8])) {
    let mut rng = Rng(seed);
    for len in 0..300 {
        for _ in 0..40 {
            f(&rng.bytes(len));
        }
    }
}

#[test]
fn identity_and_address_text() {
    run(1, |b| {
        let _ = PeerId::decode(b);
        let _ = Address::decode(b);
        let _ = address::parse_host(b);
    });
}

#[test]
fn trust_records() {
    run(2, |b| {
        let _ = Invitation::decode(b);
        let _ = Introduction::decode(b);
        let _ = Revocation::decode(b);
    });
}

#[test]
fn beacons_and_routing_frames() {
    run(3, |b| {
        let _ = im_discovery::beacon::Beacon::decode(b);
        let _ = im_route::wire::decode(b);
    });
}

#[test]
fn backup_formats() {
    run(4, |b| {
        let _ = code::decode(b);
        let _ = Share::decode(b);
    });
}

#[test]
fn names_and_the_address_book() {
    run(5, |b| {
        let _ = im_app::names::NameClaim::decode(b);
        let _ = im_app::book::Payload::decode(b);
    });
}
