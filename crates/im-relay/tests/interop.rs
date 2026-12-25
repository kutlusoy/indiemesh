//! A standalone relay between two ordinary nodes: neither node hears the other directly, yet
//! routes form across the relay, which only runs the pieces of `im-relay`.

use im_app::{Config, Node, RouterConfig};
use im_core::identity::IdentityKey;
use im_radio::{
    frame::Region,
    soft::{Medium, Soft},
    Dongle, Info, RadioPort, ESP_NOW,
};
use im_relay::{Radio, Relay, Settings, State, BEACON_LEN, BEACON_TAG};
use im_session::EntropyError;
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

const INFO: Info = Info {
    class: ESP_NOW,
    mtu: 250,
    budget: u32::MAX,
    cost: 100,
};
const WAIT: Duration = Duration::from_secs(8);

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn dongle(air: &Medium) -> Box<dyn RadioPort + Send> {
    let mut d = Dongle::open(Soft::new(air, INFO)).unwrap();
    d.set_region(Region::Open).unwrap();
    Box::new(d)
}

struct Port(Box<dyn RadioPort + Send>);

impl Radio for Port {
    fn mtu(&self) -> usize {
        usize::from(self.0.info().mtu)
    }
    fn cost(&self) -> u16 {
        self.0.info().cost
    }
    fn send(&mut self, frame: &[u8]) -> bool {
        self.0.send(frame).is_ok()
    }
    fn receive(&mut self) -> Option<Vec<u8>> {
        self.0
            .receive(Duration::from_millis(1))
            .ok()
            .flatten()
            .map(|f| f.data)
    }
}

fn settings() -> Settings {
    let mut s = Settings::lite();
    s.beacon_ms = 200;
    s.router = RouterConfig {
        announce_interval_ms: 300,
        lifetime_s: 10,
        forward_jitter_ms: 10,
        ..s.router
    };
    s
}

fn fast() -> RouterConfig {
    RouterConfig {
        announce_interval_ms: 300,
        lifetime_s: 10,
        forward_jitter_ms: 10,
        ..RouterConfig::host()
    }
}

fn beacon(of: &IdentityKey) -> Vec<u8> {
    let mut b = vec![BEACON_TAG];
    b.extend_from_slice(&of.peer_id().unwrap().public_key());
    assert_eq!(b.len(), BEACON_LEN);
    b
}

/// Joins a node to the relay the way the program on a PC does: a beacon, then the smaller
/// identity opens the session.
fn join(
    node: &mut Node,
    mut port: Box<dyn RadioPort + Send>,
    mine: &IdentityKey,
    relay: &IdentityKey,
) {
    let (me, other) = (mine.peer_id().unwrap(), relay.peer_id().unwrap());
    port.send(&beacon(mine)).unwrap();
    if me.as_bytes() < other.as_bytes() {
        node.connect_radio(port, other, WAIT).unwrap();
    } else {
        node.accept_radio(port, other, WAIT).unwrap();
    }
}

/// Several relay identities, so that the relay is the smaller identity of a pair in some runs
/// and the larger one in others.
#[test]
fn routes_form_across_a_relay_that_runs_alone() {
    for seed in 3..9 {
        across(seed);
    }
}

fn across(seed: u8) {
    let air = Medium::default();
    let (ka, kb, kr) = (key(1), key(2), key(seed));
    let status = Arc::new(Mutex::new((0usize, State::Alone)));
    let stop = Arc::new(AtomicBool::new(false));
    let relay_port = Port(dongle(&air));
    let handle = {
        let (status, stop, kr) = (status.clone(), stop.clone(), key(seed));
        thread::spawn(move || {
            let mut relay = Relay::new(kr, settings(), relay_port, entropy, 1 << 18).unwrap();
            let start = Instant::now();
            while !stop.load(Ordering::Relaxed) {
                let now = start.elapsed().as_millis() as u64;
                relay.poll(now);
                *status.lock().unwrap() = (relay.neighbours(), relay.state(now));
                thread::sleep(Duration::from_millis(1));
            }
        })
    };
    let (mut a, mut b) = (
        Node::new(key(1), Config::default()).unwrap(),
        Node::new(key(2), Config::default()).unwrap(),
    );
    join(&mut a, dongle(&air), &ka, &kr);
    join(&mut b, dongle(&air), &kb, &kr);
    a.enable_routing(fast()).unwrap();
    b.enable_routing(fast()).unwrap();
    let (ida, idb) = (a.dest_id(), b.dest_id());
    let mut joined = false;
    for _ in 0..6_000 {
        a.poll(Duration::from_millis(1));
        b.poll(Duration::from_millis(1));
        if a.has_route(&idb) && b.has_route(&ida) {
            joined = true;
            break;
        }
    }
    let (links, state) = *status.lock().unwrap();
    stop.store(true, Ordering::Relaxed);
    handle.join().unwrap();
    assert!(joined, "no route across the relay (seed {seed})");
    assert_eq!(links, 2);
    assert_ne!(state, State::Alone);
}
