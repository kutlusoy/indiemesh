//! Heap use of an idle node with the limits meant for a small relay
//! (IM-Radio: standalone ESP32 relay). Run with
//! `cargo test -p im-app --release --test footprint -- --ignored --nocapture`.

use im_app::{Config, Node, RouterConfig};
use im_core::identity::IdentityKey;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Duration;

struct Counting;
static LIVE: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size(), Relaxed);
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
fn an_idle_small_node_stays_small() {
    let key = IdentityKey::from_seed(&[1; 32]).unwrap();
    let before = LIVE.load(Relaxed);
    let mut node = Node::new(
        key,
        Config {
            max_peers: 4,
            max_channels_per_peer: 4,
            max_listeners: 4,
            window: 2048,
            max_events: 32,
            io_timeout: Duration::from_millis(50),
        },
    )
    .unwrap();
    node.enable_routing(RouterConfig::lite()).unwrap();
    println!(
        "idle node, struct {} bytes, heap {} KiB",
        std::mem::size_of::<Node>(),
        (LIVE.load(Relaxed) - before) / 1024
    );
}
