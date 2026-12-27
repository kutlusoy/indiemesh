//! Two nodes join over radio dongles (software dongles on one medium): the
//! compact handshake opens the link and routes form across it.

use im_app::{radio::RadioLink, Config, LinkKind, RouterConfig};
use im_core::identity::{IdentityKey, PeerId};
use im_radio::{
    frame::Region,
    soft::{Medium, Soft},
    Dongle, Info, RadioPort, BLE, LORA,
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
    dongle_of(air, INFO)
}

fn dongle_of(air: &Medium, info: Info) -> Box<dyn RadioPort + Send> {
    let mut d = Dongle::open(Soft::new(air, info)).unwrap();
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
    join_with(INFO);
}

/// A radio with 51 octet frames (LoRa at a slow rate) cannot carry the 96 octet handshake
/// message in one frame; the pieces layer makes the same join work.
#[test]
fn nodes_join_over_a_radio_with_tiny_frames() {
    join_with(Info { mtu: 51, ..INFO });
}

/// BLE with the smallest ATT payload (20 octets) works through the pieces layer, with no frame
/// size assumed, and shows as its own kind of link.
#[test]
fn nodes_join_over_ble_with_a_small_att_payload() {
    for mtu in [185, 23, 20] {
        join_with(Info {
            class: BLE,
            mtu,
            cost: 300,
            ..INFO
        });
    }
}

fn join_with(info: Info) {
    let air = Medium::default();
    let (ka, kb) = (key(1), key(2));
    let (pa, pb) = (dongle_of(&air, info), dongle_of(&air, info));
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
            let want = if info.class == BLE {
                LinkKind::Ble
            } else {
                LinkKind::Radio
            };
            assert_eq!(a.link_kind(a.peers().next().unwrap()), Some(want));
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

#[test]
fn a_public_address_travels_over_the_radio_in_the_service_record() {
    use im_app::book::Endpoint;
    use im_app::Node;
    let air = Medium::default();
    let (ka, kb) = (key(1), key(2));
    let (pa, pb) = (dongle(&air), dongle(&air));
    let (la, lb) = thread::scope(|s| {
        let accepted = s.spawn(|| RadioLink::accept(pb, &kb, entropy, lookup(&ka), WAIT));
        let a = RadioLink::connect(pa, &ka, kb.peer_id().unwrap(), entropy, WAIT).unwrap();
        (a, accepted.join().unwrap().unwrap())
    });
    let mut a = Node::new(ka, Config::default()).unwrap();
    let mut b = Node::new(kb, Config::default()).unwrap();
    a.attach_radio(la).unwrap();
    b.attach_radio(lb).unwrap();
    a.enable_routing(fast()).unwrap();
    b.enable_routing(fast()).unwrap();
    let public = Endpoint {
        addr: "93.184.216.34:47474".parse().unwrap(),
        udp: false,
    };
    // A private or unusable address is refused and nothing is published.
    let private = Endpoint {
        addr: "192.168.1.2:47474".parse().unwrap(),
        udp: false,
    };
    assert!(a.offer_endpoint(Some(private)).is_err());
    a.offer_endpoint(Some(public)).unwrap();
    assert!(a.offered_services().is_empty());
    for _ in 0..4_000 {
        a.poll(Duration::from_millis(1));
        b.poll(Duration::from_millis(1));
        if !b.heard_endpoints().is_empty() {
            break;
        }
    }
    assert_eq!(
        b.heard_endpoints(),
        vec![(a.peer_id(), public)],
        "the endpoint did not arrive"
    );
    // Withdrawn, it is no longer listed by the owner.
    a.offer_endpoint(None).unwrap();
    assert!(a.heard_endpoints().is_empty());
}

/// A calls B over radio; `setup` prepares B and returns the secret A names for B. Returns whether
/// A's call came through, and the secret B holds for A afterwards, once both sides had time to talk.
fn radio_session(
    setup: impl Fn(&mut im_app::Node, PeerId) -> Option<[u8; 32]>,
) -> (bool, Option<[u8; 32]>, bool) {
    let air = Medium::default();
    let (ka, kb) = (key(1), key(2));
    let (pa, pb) = (dongle(&air), dongle(&air));
    let (ida, idb) = (ka.peer_id().unwrap(), kb.peer_id().unwrap());
    let mut a = im_app::Node::new(ka, Config::default()).unwrap();
    let mut b = im_app::Node::new(kb, Config::default()).unwrap();
    if let Some(secret) = setup(&mut b, ida) {
        a.set_psk(idb, secret);
    }
    let short = Duration::from_millis(1500);
    let (called, answered) = thread::scope(|s| {
        let accepted = s.spawn(|| (b.accept_radio(pb, ida, short), &mut b));
        let called = a.connect_radio(pa, idb, short);
        (called, accepted.join().unwrap().0)
    });
    let _ = answered;
    a.enable_routing(fast()).unwrap();
    b.enable_routing(fast()).unwrap();
    for _ in 0..400 {
        a.poll(Duration::from_millis(1));
        b.poll(Duration::from_millis(1));
    }
    let held = b
        .psk_state()
        .into_iter()
        .find(|(p, _)| *p == ida)
        .map(|(_, current)| current);
    (called.is_ok(), held, b.limited(ida))
}

#[test]
fn a_radio_session_needs_the_secret_of_the_contact_that_calls() {
    // B holds a secret for A; A names that of somebody else, the pairing code, or nothing.
    // Whatever B did with the call, its secret for A stays what it was.
    let (up, held, _) = radio_session(|b, a| {
        b.set_psk(a, [9; 32]);
        b.set_psk(key(7).peer_id().unwrap(), [8; 32]);
        Some([8; 32])
    });
    assert!(!up);
    assert_eq!(held, Some([9; 32]));
    let (up, held, _) = radio_session(|b, a| {
        b.set_psk(a, [9; 32]);
        b.offer_pairing().ok()
    });
    assert!(!up);
    assert_eq!(held, Some([9; 32]));
    // A plain caller is a neighbour only: the link comes up, B keeps its secret and serves no
    // protected service over it.
    let (up, held, limited) = radio_session(|b, a| {
        b.set_psk(a, [9; 32]);
        None
    });
    assert!(up && limited);
    assert_eq!(held, Some([9; 32]));
    // Controls: the own secret works and stays; the pairing code of a newcomer binds it.
    let (up, held, limited) = radio_session(|b, a| {
        b.set_psk(a, [9; 32]);
        Some([9; 32])
    });
    assert!(up && !limited);
    assert_eq!(held, Some([9; 32]));
    let (up, held, _) = radio_session(|b, _| b.offer_pairing().ok());
    assert!(up);
    assert!(held.is_some());
}
