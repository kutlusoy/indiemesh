//! A standalone relay between two ordinary nodes: neither node hears the other directly, yet
//! routes form across the relay, which only runs the pieces of `im-relay`.

use im_app::{Config, Node, RouterConfig};
use im_core::identity::IdentityKey;
use im_radio::{
    frame::Region,
    soft::{Medium, Soft},
    Dongle, Info, RadioPort, ESP_NOW,
};
use im_relay::{
    update::{Sink, Status, Updater},
    Radio, Relay, Settings, State, BEACON_LEN, BEACON_TAG,
};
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
    let (status, written) = fetch(true);
    assert!(matches!(status, Status::Ready(_)));
    assert_eq!(written.len(), 20_000);
}

/// With auto update off the relay stops at the signed manifest and downloads nothing.
#[test]
fn with_auto_update_off_a_relay_only_reports_the_image() {
    let (status, written) = fetch(false);
    assert!(matches!(status, Status::Available(m) if m.version == 9));
    assert!(written.is_empty());
}

/// The owner secret is all a board needs: the image comes over the radio and installs.
#[test]
fn a_relay_installs_an_image_its_owner_authorized() {
    let (status, written) = fetch_with(true, false, Some(([5; 32], [5; 32])));
    assert!(matches!(status, Status::Ready(_)));
    assert_eq!(written.len(), 20_000);
    let (status, written) = fetch_with(false, false, Some(([5; 32], [5; 32])));
    assert!(matches!(status, Status::Available(m) if m.version == 9));
    assert!(written.is_empty());
}

/// A neighbour that holds nothing answers that it lacks the image; the relay goes on to the
/// neighbour that has it instead of waiting for the silent one.
#[test]
fn a_relay_skips_a_neighbour_that_lacks_the_image() {
    let (status, written) = fetch_with(true, true, None);
    assert!(matches!(status, Status::Ready(_)));
    assert_eq!(written.len(), 20_000);
}

fn fetch(auto: bool) -> (Status, Vec<u8>) {
    fetch_with(auto, false, None)
}

/// The owner authorizes with the first secret, the board holds the second.
fn fetch_with(auto: bool, decoy: bool, owner: Option<([u8; 32], [u8; 32])>) -> (Status, Vec<u8>) {
    use im_app::{Event, TopicId};
    use im_update::{
        announce::{topic, Announcement},
        fetch::{Get, Held, Reply},
        Manifest, Policy, ESP32C3,
    };
    let signers = [key(11), key(12), key(13)];
    let image: Vec<u8> = (0..20_000u32).map(|i| (i * 31 + 5) as u8).collect();
    let (m, list) = Manifest::for_image(&image, 9, ESP32C3, 0).unwrap();
    let sigs: Vec<_> = (0..2u8)
        .map(|n| (n, signers[n as usize].sign(&m.signed_bytes())))
        .collect();
    let manifest = match &owner {
        Some((secret, _)) => im_update::authorize(&m, secret),
        None => im_update::encode(&m, &sigs),
    };
    let held = Held::new(manifest, list, image.clone()).unwrap();
    let keys: Vec<[u8; 32]> = signers
        .iter()
        .map(|k| k.peer_id().unwrap().public_key())
        .collect();
    let policy = Policy {
        auto_update: auto,
        version: 1,
        min_version: 0,
        target: ESP32C3,
        board: 0,
        slot_size: 1 << 20,
        keys: Box::leak(keys.into_boxed_slice()),
        threshold: 2,
        secret: owner.map(|(_, board)| &*Box::leak(Box::new(board))),
    };

    let air = Medium::default();
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let announcement = Announcement {
        version: 9,
        target: ESP32C3,
        board: 0,
        image: m.image_hash,
    };
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let done = Arc::new(Mutex::new((Status::Idle, Vec::<u8>::new())));
    let result = done.clone();
    let relay_port = Port(dongle(&air));
    // The relay side: hears the announcement, asks its neighbour and writes what checks out.
    let handle = thread::spawn(move || {
        let mut relay = Relay::new(key(3), settings(), relay_port, entropy, 1 << 18).unwrap();
        let mut updater = Updater::new(&mut relay, policy, Slot(Vec::new()));
        let start = Instant::now();
        while !flag.load(Ordering::Relaxed) {
            let now = start.elapsed().as_millis() as u64;
            relay.poll(now);
            updater.step(&mut relay, now);
            if matches!(updater.status(), Status::Ready(_) | Status::Available(_)) {
                break;
            }
            thread::sleep(Duration::from_millis(1));
        }
        let status = updater.status();
        *result.lock().unwrap() = (status, updater.into_sink().0);
    });
    join(&mut a, dongle(&air), &key(1), &key(3));
    a.enable_routing(fast()).unwrap();
    let mut other = Node::new(key(2), Config::default()).unwrap();
    if decoy {
        join(&mut other, dongle(&air), &key(2), &key(3));
        other.enable_routing(fast()).unwrap();
    }
    let end = Instant::now() + Duration::from_secs(60);
    let mut last = Instant::now() - Duration::from_secs(1);
    while Instant::now() < end && done.lock().unwrap().0 == Status::Idle && !handle.is_finished() {
        for event in other.poll(Duration::from_millis(1)) {
            if let Event::Update { peer, data } = event {
                if let Some(get) = Get::decode(&data) {
                    let _ = other.send_update(peer, &Reply::Missing(get).encode());
                }
            }
        }
        if last.elapsed() > Duration::from_millis(500) {
            last = Instant::now();
            let _ = a.publish(TopicId::from_bytes(topic(ESP32C3)), &announcement.encode());
        }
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
    let (status, written) = done.lock().unwrap().clone();
    if auto {
        assert_eq!(written, image);
    }
    (status, written)
}

/// An announcement for another kind of device or an older version starts nothing.
#[test]
fn a_relay_ignores_announcements_that_are_not_for_it() {
    use im_app::{Event, TopicId};
    use im_update::{
        announce::{topic, Announcement},
        Policy, ESP32C3, ESP32C6,
    };
    let air = Medium::default();
    let mut a = Node::new(key(1), Config::default()).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let state = Arc::new(Mutex::new((false, Status::Idle)));
    let seen = state.clone();
    let relay_port = Port(dongle(&air));
    let handle = thread::spawn(move || {
        let mut relay = Relay::new(key(3), settings(), relay_port, entropy, 1 << 18).unwrap();
        let keys = [[1u8; 32]];
        let policy = Policy {
            auto_update: true,
            version: 5,
            min_version: 0,
            target: ESP32C3,
            board: 0,
            slot_size: 1 << 20,
            keys: &keys,
            threshold: 1,
            secret: None,
        };
        let mut updater = Updater::new(&mut relay, policy, Slot(Vec::new()));
        let start = Instant::now();
        while !flag.load(Ordering::Relaxed) {
            let now = start.elapsed().as_millis() as u64;
            relay.poll(now);
            updater.step(&mut relay, now);
            seen.lock().unwrap().1 = updater.status();
            thread::sleep(Duration::from_millis(1));
        }
    });
    join(&mut a, dongle(&air), &key(1), &key(3));
    a.enable_routing(fast()).unwrap();
    let old = Announcement {
        version: 5,
        target: ESP32C3,
        board: 0,
        image: [1; 32],
    };
    let other = Announcement {
        version: 9,
        target: ESP32C6,
        board: 0,
        image: [1; 32],
    };
    let end = Instant::now() + Duration::from_secs(3);
    while Instant::now() < end {
        let _ = a.publish(TopicId::from_bytes(topic(ESP32C3)), &old.encode());
        let _ = a.publish(TopicId::from_bytes(topic(ESP32C3)), &other.encode());
        for event in a.poll(Duration::from_millis(20)) {
            // The board greets its neighbour with its version; it must not ask for an image.
            if let Event::Update { data, .. } = event {
                assert!(
                    im_update::fetch::Get::decode(&data).is_none(),
                    "asked for an image"
                );
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    handle.join().unwrap();
    assert_eq!(state.lock().unwrap().1, Status::Idle);
}

/// A board that runs an image it got by an update serves it on: a node asks it part by part,
/// checks everything and ends with the whole image; the board announces the image on its own.
#[test]
fn a_board_serves_the_image_it_runs_and_announces_it() {
    use im_app::{Event, TopicId};
    use im_update::{
        announce::{topic, Announcement},
        fetch::{Client, Progress, Reply},
        Manifest, Policy, ESP32C3,
    };
    let signers = [key(11), key(12)];
    let image: Vec<u8> = (0..20_000u32).map(|i| (i * 17 + 9) as u8).collect();
    let (m, _) = Manifest::for_image(&image, 9, ESP32C3, 0).unwrap();
    let sigs: Vec<_> = (0..2u8)
        .map(|n| (n, signers[n as usize].sign(&m.signed_bytes())))
        .collect();
    let manifest = im_update::encode(&m, &sigs);
    let keys: &'static [[u8; 32]] = Box::leak(
        signers
            .iter()
            .map(|k| k.peer_id().unwrap().public_key())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let on_board = Policy {
        auto_update: false,
        version: 9,
        min_version: 0,
        target: ESP32C3,
        board: 0,
        slot_size: 1 << 20,
        keys,
        threshold: 2,
        secret: None,
    };
    let air = Medium::default();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let relay_port = Port(dongle(&air));
    let running = image.clone();
    let kept = manifest.clone();
    let handle = thread::spawn(move || {
        let mut relay = Relay::new(key(3), settings(), relay_port, entropy, 1 << 18).unwrap();
        let sink = Running {
            image: running,
            kept,
        };
        let mut updater = Updater::new(&mut relay, on_board, sink);
        let start = Instant::now();
        while !flag.load(Ordering::Relaxed) {
            let now = start.elapsed().as_millis() as u64;
            relay.poll(now);
            updater.step(&mut relay, now);
            thread::sleep(Duration::from_millis(1));
        }
    });
    let mut a = Node::new(key(1), Config::default()).unwrap();
    join(&mut a, dongle(&air), &key(1), &key(3));
    a.enable_routing(fast()).unwrap();
    a.keep_subscribed(&[TopicId::from_bytes(topic(ESP32C3))])
        .unwrap();
    let board = key(3).peer_id().unwrap();
    // The node is older (version 1) and takes the image by itself.
    let policy = Policy {
        auto_update: true,
        version: 1,
        ..on_board
    };
    let mut client = Client::new(policy);
    let mut pending = None;
    let mut sent = Instant::now() - Duration::from_secs(1);
    let mut heard = false;
    let mut image_back = Vec::new();
    let end = Instant::now() + Duration::from_secs(60);
    let mut complete = false;
    while Instant::now() < end && !(complete && heard) {
        if pending.is_none() || sent.elapsed() > Duration::from_secs(2) {
            if let Some(get) = client.request() {
                let _ = a.send_update(board, &get.encode());
                pending = Some(get);
                sent = Instant::now();
            }
        }
        for event in a.poll(Duration::from_millis(1)) {
            match event {
                Event::Update { data, .. } => {
                    if let (Some(get), Some(reply)) = (pending, Reply::decode(&data)) {
                        pending = None;
                        if let Ok(progress) = client.on_reply(&get, &reply) {
                            if let Some(chunk) = client.take_chunk() {
                                image_back.extend_from_slice(&chunk);
                            }
                            complete |= matches!(progress, Progress::Complete(_));
                        }
                    }
                }
                Event::Topic(t) => {
                    let a = Announcement::decode(&t.payload).unwrap();
                    heard |= a.version == 9 && a.image == m.image_hash;
                }
                _ => {}
            }
        }
    }
    stop.store(true, Ordering::Relaxed);
    handle.join().unwrap();
    assert!(complete, "the image did not arrive");
    assert_eq!(image_back, image);
    assert!(heard, "no announcement from the board");
}

/// A board that stops in the middle of a download (power cut) goes on where its slot stopped:
/// the second run does not ask for the chunks that the first one wrote.
#[test]
fn a_board_goes_on_with_a_download_after_a_restart() {
    use im_app::{Event, TopicId};
    use im_update::{
        announce::{topic, Announcement},
        fetch::{Get, Held, Kind},
        Manifest, Policy, CHUNK, ESP32C3,
    };
    let signers = [key(11), key(12)];
    let image: Vec<u8> = (0..30_000u32).map(|i| (i * 29 + 3) as u8).collect();
    let (m, list) = Manifest::for_image(&image, 9, ESP32C3, 0).unwrap();
    let sigs: Vec<_> = (0..2u8)
        .map(|n| (n, signers[n as usize].sign(&m.signed_bytes())))
        .collect();
    let held = Held::new(im_update::encode(&m, &sigs), list, image.clone()).unwrap();
    let keys: &'static [[u8; 32]] = Box::leak(
        signers
            .iter()
            .map(|k| k.peer_id().unwrap().public_key())
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    );
    let policy = Policy {
        auto_update: true,
        version: 1,
        min_version: 0,
        target: ESP32C3,
        board: 0,
        slot_size: 1 << 20,
        keys,
        threshold: 2,
        secret: None,
    };
    let announcement = Announcement {
        version: 9,
        target: ESP32C3,
        board: 0,
        image: m.image_hash,
    };
    let flash = Arc::new(Mutex::new(Flash::default()));
    let mut asked_chunks: Vec<Vec<u16>> = Vec::new();
    for run in 0..2 {
        let air = Medium::default();
        let mut a = Node::new(key(1), Config::default()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let relay_port = Port(dongle(&air));
        let shared = flash.clone();
        let handle = thread::spawn(move || {
            let mut relay = Relay::new(key(3), settings(), relay_port, entropy, 1 << 18).unwrap();
            let mut updater = Updater::new(&mut relay, policy, Shared(shared));
            let start = Instant::now();
            while !flag.load(Ordering::Relaxed) {
                let now = start.elapsed().as_millis() as u64;
                relay.poll(now);
                updater.step(&mut relay, now);
                if matches!(updater.status(), Status::Ready(_)) {
                    break;
                }
                thread::sleep(Duration::from_millis(1));
            }
        });
        join(&mut a, dongle(&air), &key(1), &key(3));
        a.enable_routing(fast()).unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        let mut last = Instant::now() - Duration::from_secs(1);
        let mut asked = Vec::new();
        while Instant::now() < end && !handle.is_finished() {
            // The first run is cut after two chunks were written: the power goes.
            if run == 0 && flash.lock().unwrap().slot.len() >= 2 * CHUNK {
                break;
            }
            if last.elapsed() > Duration::from_millis(500) {
                last = Instant::now();
                let _ = a.publish(TopicId::from_bytes(topic(ESP32C3)), &announcement.encode());
            }
            for event in a.poll(Duration::from_millis(1)) {
                if let Event::Update { peer, data } = event {
                    if let Some(get) = Get::decode(&data) {
                        if get.kind == Kind::Chunk && get.part == 0 {
                            asked.push(get.index);
                        }
                        let _ = a.send_update(peer, &held.serve(&get).encode());
                    }
                }
            }
        }
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
        asked_chunks.push(asked);
    }
    assert!(asked_chunks[0].contains(&0));
    let second = &asked_chunks[1];
    assert!(!second.contains(&0) && !second.contains(&1), "{second:?}");
    assert!(second.contains(&7), "{second:?}");
    let flash = flash.lock().unwrap();
    assert_eq!(flash.slot[..image.len()], image[..]);
    assert!(flash.partial.is_none());
    assert!(flash.kept.is_some());
}

/// The flash of a board that outlives a restart: the slot being written and the two manifests.
#[derive(Default)]
struct Flash {
    slot: Vec<u8>,
    partial: Option<Vec<u8>>,
    kept: Option<Vec<u8>>,
}

struct Shared(Arc<Mutex<Flash>>);

impl Sink for Shared {
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        let mut f = self.0.lock().unwrap();
        f.slot.resize(offset as usize, 0);
        f.slot.extend_from_slice(data);
        true
    }
    fn keep(&mut self, manifest: &[u8]) {
        self.0.lock().unwrap().kept = Some(manifest.to_vec());
    }
    fn keep_partial(&mut self, manifest: &[u8]) {
        self.0.lock().unwrap().partial = (!manifest.is_empty()).then(|| manifest.to_vec());
    }
    fn partial(&mut self) -> Option<Vec<u8>> {
        self.0.lock().unwrap().partial.clone()
    }
    fn read_written(&mut self, offset: u32, out: &mut [u8]) -> bool {
        let f = self.0.lock().unwrap();
        let from = offset as usize;
        match f.slot.get(from..from + out.len()) {
            Some(src) => {
                out.copy_from_slice(src);
                true
            }
            None => false,
        }
    }
}

/// A board whose running image came by an update: the kept manifest and the slot it runs from.
struct Running {
    image: Vec<u8>,
    kept: Vec<u8>,
}

impl Sink for Running {
    fn write(&mut self, _: u32, _: &[u8]) -> bool {
        false
    }
    fn kept(&mut self) -> Option<Vec<u8>> {
        Some(self.kept.clone())
    }
    fn read_running(&mut self, offset: u32, out: &mut [u8]) -> bool {
        let from = offset as usize;
        match self.image.get(from..from + out.len()) {
            Some(src) => {
                out.copy_from_slice(src);
                true
            }
            None => false,
        }
    }
}

struct Slot(Vec<u8>);

impl Sink for Slot {
    fn write(&mut self, offset: u32, data: &[u8]) -> bool {
        assert_eq!(offset as usize, self.0.len());
        self.0.extend_from_slice(data);
        true
    }
}
