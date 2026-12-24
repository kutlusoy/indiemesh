//! Two nodes join over radio dongles (software dongles on one medium): the
//! compact handshake opens the link and routes form across it.

use im_app::{radio::RadioLink, Config, RouterConfig};
use im_core::identity::{IdentityKey, PeerId};
use im_radio::{
    frame::Region,
    soft::{Medium, Soft},
    Dongle, Info, RadioPort, LORA,
};
use im_session::EntropyError;
use std::{thread, time::Duration};

const INFO: Info = Info {
    class: LORA,
    mtu: 200,
    budget: 1_000_000,
    cost: 900,
};
const WAIT: Duration = Duration::from_secs(5);

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn dongle(air: &Medium) -> Box<dyn RadioPort + Send> {
    let mut d = Dongle::open(Soft::new(air, INFO)).unwrap();
    d.set_region(Region::Eu868).unwrap();
    Box::new(d)
}

fn lookup(of: &IdentityKey) -> impl Fn(&[u8; 32]) -> Option<PeerId> {
    let id = of.peer_id().unwrap();
    move |s| (&id.x25519_public() == s).then_some(id)
}

fn fast() -> RouterConfig {
    RouterConfig {
        announce_interval_ms: 300,
        lifetime_s: 10,
        forward_jitter_ms: 10,
        ..RouterConfig::host()
    }
}

#[test]
fn nodes_join_over_radio_and_routes_form() {
    let air = Medium::default();
    let (ka, kb) = (key(1), key(2));
    let (pa, pb) = (dongle(&air), dongle(&air));
    let (la, lb) = thread::scope(|s| {
        let accepted = s.spawn(|| RadioLink::accept(pb, &kb, entropy, lookup(&ka), WAIT));
        let a = RadioLink::connect(pa, &ka, kb.peer_id().unwrap(), entropy, WAIT).unwrap();
        (a, accepted.join().unwrap().unwrap())
    });
    assert_eq!(la.peer(), kb.peer_id().unwrap());
    assert_eq!(lb.peer(), ka.peer_id().unwrap());
    let mut a = im_app::Node::new(ka, Config::default()).unwrap();
    let mut b = im_app::Node::new(kb, Config::default()).unwrap();
    a.attach_radio(la).unwrap();
    b.attach_radio(lb).unwrap();
    a.enable_routing(fast()).unwrap();
    b.enable_routing(fast()).unwrap();
    let (ida, idb) = (a.dest_id(), b.dest_id());
    for _ in 0..3_000 {
        a.poll(Duration::from_millis(1));
        b.poll(Duration::from_millis(1));
        if a.has_route(&idb) && b.has_route(&ida) {
            return;
        }
    }
    panic!("no routes over the radio link");
}

#[test]
fn a_stranger_is_not_served_and_a_silent_radio_times_out() {
    let air = Medium::default();
    let (ka, kb, kc) = (key(1), key(2), key(3));
    let (pa, pb) = (dongle(&air), dongle(&air));
    let short = Duration::from_millis(600);
    let accepted = thread::scope(|s| {
        let accept = s.spawn(|| RadioLink::accept(pb, &kb, entropy, lookup(&kc), short));
        let attempt = RadioLink::connect(pa, &ka, kb.peer_id().unwrap(), entropy, short);
        assert!(attempt.is_err());
        accept.join().unwrap()
    });
    assert!(accepted.is_err());
}

#[test]
fn a_shared_secret_protects_the_radio_link_and_plain_callers_are_refused() {
    let air = Medium::default();
    let (ka, kb) = (key(1), key(2));
    let (pa, pb) = (dongle(&air), dongle(&air));
    let (ida, idb) = (ka.peer_id().unwrap(), kb.peer_id().unwrap());
    let secret = [7u8; 32];
    let (la, lb) = thread::scope(|s| {
        let accepted = s.spawn(|| {
            RadioLink::accept_with(
                pb,
                &kb,
                entropy,
                lookup(&ka),
                |p| (p == ida).then_some(secret),
                |p| p == ida,
                WAIT,
            )
        });
        let a = RadioLink::connect_with(pa, &ka, idb, Some(secret), entropy, WAIT).unwrap();
        (a, accepted.join().unwrap().unwrap())
    });
    assert_eq!(la.next_psk(), lb.next_psk());
    assert!(la.next_psk().is_some());

    // The responder holds a secret for the caller: a plain first message is refused.
    let air = Medium::default();
    let (pa, pb) = (dongle(&air), dongle(&air));
    let short = Duration::from_millis(800);
    thread::scope(|s| {
        let accepted = s.spawn(|| {
            RadioLink::accept_with(
                pb,
                &kb,
                entropy,
                lookup(&ka),
                |p| (p == ida).then_some(secret),
                |p| p == ida,
                short,
            )
        });
        assert!(RadioLink::connect(pa, &ka, idb, entropy, short).is_err());
        assert!(accepted.join().unwrap().is_err());
    });
}
