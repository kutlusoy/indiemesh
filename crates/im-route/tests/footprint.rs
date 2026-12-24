//! Heap use of a router with the `lite` limits when its table is full
//! (IM-Radio: standalone ESP32 relay). Run with
//! `cargo test -p im-route --test footprint -- --ignored --nocapture`.

use im_core::identity::IdentityKey;
use im_route::{wire, Router, RouterConfig};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(live, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOC: Counting = Counting;

#[test]
#[ignore]
fn a_full_lite_router_stays_small() {
    let me = IdentityKey::from_seed(&[1; 32]).unwrap();
    let config = RouterConfig::lite();
    let frames: Vec<Vec<u8>> = (0..config.table.max_destinations as u32 + 64)
        .map(|i| {
            let mut seed = [0u8; 32];
            seed[..4].copy_from_slice(&(i + 10).to_le_bytes());
            let key = IdentityKey::from_seed(&seed).unwrap();
            let mut a = wire::Announcement::sign(&key, 1, 90, wire::FLAG_FORWARDING).unwrap();
            a.hops = 1;
            a.metric = 100;
            a.path_mtu = 200;
            wire::encode_announce(30, &a)
        })
        .collect();
    let before = LIVE.load(Relaxed);
    PEAK.store(before, Relaxed);
    let mut now = 1_000;
    let mut router = Router::new(&me, 1, config, 7, now).unwrap();
    let neighbours: Vec<_> = (0..config.max_neighbours)
        .map(|_| router.add_neighbour(100, 200, now).unwrap())
        .collect();
    for (i, frame) in frames.iter().enumerate() {
        now += 250;
        router.receive(neighbours[i % neighbours.len()], frame, now);
        router.poll(&me, now, 64);
        while router.take_output().is_some() {}
    }
    let live = LIVE.load(Relaxed) - before;
    let peak = PEAK.load(Relaxed) - before;
    println!(
        "lite router: {} destinations, heap live {} KiB, peak {} KiB",
        frames.len(),
        live / 1024,
        peak / 1024
    );
}
