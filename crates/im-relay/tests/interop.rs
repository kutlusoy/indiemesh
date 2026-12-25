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

/// A node that holds a signed image serves it to a relay over the radio, part by part; the
/// relay side checks everything and ends with the whole image.
#[test]
fn a_relay_fetches_a_signed_image_from_a_neighbour_over_the_radio() {
    use im_app::Event;
    use im_update::{
        fetch::{Client, Get, Held, Progress, Reply},
        Manifest, Policy, ESP32C3,
    };
    let signers = [key(11), key(12), key(13)];
    let image: Vec<u8> = (0..20_000u32).map(|i| (i * 31 + 5) as u8).collect();
    let (m, list) = Manifest::for_image(&image, 9, ESP32C3, 0).unwrap();
    let sigs: Vec<_> = (0..2u8)
        .map(|n| (n, signers[n as usize].sign(&m.signed_bytes())))
        .collect();
    let held = Held::new(im_update::encode(&m, &sigs), list, image.clone()).unwrap();
    let keys: Vec<[u8; 32]> = signers
        .iter()
        .map(|k| k.peer_id().unwrap().public_key())
        .collect();
    let policy = Policy {
        auto_update: true,
        version: 1,
        min_version: 0,
        target: ESP32C3,
        board: 0,
        slot_size: 1 << 20,
        keys: Box::leak(keys.into_boxed_slice()),
        threshold: 2,
    };

    let air = Medium::default();
    let mut relay = Relay::new(key(3), settings(), Port(dongle(&air)), entropy, 1 << 18).unwrap();
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let done = Arc::new(Mutex::new(Vec::<u8>::new()));
    let result = done.clone();
    // The relay side: asks its neighbour for the image and checks every answer.
    let handle = thread::spawn(move || {
        let start = Instant::now();
        let mut client = Client::new(policy);
        let mut written = Vec::new();
        let mut asked: Option<Get> = None;
        while !flag.load(Ordering::Relaxed) {
            relay.poll(start.elapsed().as_millis() as u64);
            while let Some((_, data)) = relay.take_update() {
                if let (Some(get), Some(reply)) = (asked, Reply::decode(&data)) {
                    let step = client.on_reply(&get, &reply);
                    if let Some(c) = client.take_chunk() {
                        written.extend(c);
                    }
                    if matches!(step, Ok(Progress::Complete(_))) {
                        *result.lock().unwrap() = written.clone();
                    }
                    asked = None;
                }
            }
            if asked.is_none() {
                if let (Some(get), Some(peer)) = (client.request(), relay.peers().first().copied())
                {
                    if relay.send_update(peer, &get.encode()) {
                        asked = Some(get);
                    }
                }
            }
            thread::sleep(Duration::from_millis(1));
        }
    });
    join(&mut a, dongle(&air), &key(1), &key(3));
    let end = Instant::now() + Duration::from_secs(60);
    while Instant::now() < end && done.lock().unwrap().is_empty() {
        for event in a.poll(Duration::from_millis(1)) {
            if let Event::Update { peer, data } = event {
                if let Some(get) = Get::decode(&data) {
                    let _ = a.send_update(peer, &held.serve(&get).encode());
                }
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    handle.join().unwrap();
    assert_eq!(*done.lock().unwrap(), image);
}
