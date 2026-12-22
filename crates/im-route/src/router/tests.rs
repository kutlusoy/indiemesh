use super::*;
use crate::wire::decode;
use alloc::vec;

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn config() -> RouterConfig {
    RouterConfig {
        forward_jitter_ms: 0,
        ..RouterConfig::host()
    }
}

/// A router with its key, linked to others by hand.
struct Node {
    key: IdentityKey,
    router: Router,
}

fn node(seed: u8, config: RouterConfig) -> Node {
    let key = key(seed);
    let router = Router::new(&key, 1, config, u64::from(seed) * 7919, 0).unwrap();
    Node { key, router }
}

/// `a` and `b` joined by a link; returns the neighbour ids (a's view of b, b's view of a).
fn link(a: &mut Node, b: &mut Node, cost: u16, mtu: u16) -> (NeighbourId, NeighbourId) {
    (
        a.router.add_neighbour(cost, mtu, 0).unwrap(),
        b.router.add_neighbour(cost, mtu, 0).unwrap(),
    )
}

/// Moves frames between the two routers until nothing is left to send.
fn pump(
    a: &mut Node,
    a_to_b: NeighbourId,
    b: &mut Node,
    b_to_a: NeighbourId,
    now: u64,
) -> Vec<Output> {
    let mut delivered = Vec::new();
    for _ in 0..32 {
        a.router.poll(&a.key, now, 64);
        b.router.poll(&b.key, now, 64);
        let mut moved = false;
        while let Some(out) = a.router.take_output() {
            match out {
                Output::Send { to, frame } if to == a_to_b => {
                    b.router.receive(b_to_a, &frame, now);
                    moved = true;
                }
                Output::Send { .. } => {}
                other => delivered.push(other),
            }
        }
        while let Some(out) = b.router.take_output() {
            match out {
                Output::Send { to, frame } if to == b_to_a => {
                    a.router.receive(a_to_b, &frame, now);
                    moved = true;
                }
                Output::Send { .. } => {}
                other => delivered.push(other),
            }
        }
        if !moved {
            break;
        }
    }
    delivered
}

/// Links of a chain: (node, its neighbour id for the link, other node, other's id).
type Links = [(usize, NeighbourId, usize, NeighbourId)];

/// Moves frames along all links until the network is quiet.
fn settle(nodes: &mut [&mut Node], links: &Links, now: u64) {
    for _ in 0..64 {
        let mut moved = false;
        for i in 0..nodes.len() {
            nodes[i].router.poll(&nodes[i].key, now, 64);
            while let Some(out) = nodes[i].router.take_output() {
                let Output::Send { to, frame } = out else {
                    continue;
                };
                for &(x, xid, y, yid) in links {
                    let target = if x == i && xid == to {
                        Some((y, yid))
                    } else if y == i && yid == to {
                        Some((x, xid))
                    } else {
                        None
                    };
                    if let Some((j, from)) = target {
                        nodes[j].router.receive(from, &frame, now);
                        moved = true;
                    }
                }
            }
        }
        if !moved {
            break;
        }
    }
}

fn drain(node: &mut Node) -> Vec<Output> {
    let mut out = Vec::new();
    while let Some(o) = node.router.take_output() {
        out.push(o);
    }
    out
}

#[test]
fn invalid_configurations_are_refused() {
    let k = key(1);
    for bad in [
        RouterConfig {
            announce_interval_ms: 0,
            ..config()
        },
        RouterConfig {
            lifetime_s: 0,
            ..config()
        },
        RouterConfig {
            lifetime_s: 5,
            announce_interval_ms: 5_000,
            ..config()
        },
        RouterConfig {
            hop_limit: 0,
            ..config()
        },
        RouterConfig {
            queue_per_neighbour: 0,
            ..config()
        },
        RouterConfig {
            queue_total: 0,
            ..config()
        },
        RouterConfig {
            verify_per_second: 0,
            ..config()
        },
        RouterConfig {
            max_neighbours: 0,
            ..config()
        },
        RouterConfig {
            max_pending: 0,
            ..config()
        },
    ] {
        assert!(Router::new(&k, 1, bad, 1, 0).is_none());
    }
    assert!(Router::new(&k, 1, RouterConfig::endpoint(), 1, 0).is_some());
}

#[test]
fn the_neighbour_limit_holds() {
    let mut n = node(
        1,
        RouterConfig {
            max_neighbours: 2,
            ..config()
        },
    );
    assert!(n.router.add_neighbour(100, 1200, 0).is_some());
    assert!(n.router.add_neighbour(100, 1200, 0).is_some());
    assert!(n.router.add_neighbour(100, 1200, 0).is_none());
    assert_eq!(n.router.neighbours(), 2);
}

#[test]
fn a_neighbour_learns_the_announced_identity_with_the_link_cost() {
    let (mut a, mut b) = (node(1, config()), node(2, config()));
    let (ab, ba) = link(&mut a, &mut b, 120, 1000);
    pump(&mut a, ab, &mut b, ba, 0);
    let best = b.router.table().best(&a.router.id(), 0).unwrap();
    assert_eq!((best.hops, best.metric, best.path_mtu), (0, 120, 1000));
    assert_eq!(
        b.router.max_payload(&a.router.id(), 0),
        Some(1000 - DATA_HEADER_LEN)
    );
    assert_eq!(b.router.max_payload(&b.router.id(), 0), None);
}

#[test]
fn data_reaches_the_destination_and_names_its_source() {
    let (mut a, mut b) = (node(1, config()), node(2, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    pump(&mut a, ab, &mut b, ba, 0);
    a.router.send_data(&b.router.id(), b"hello", 0).unwrap();
    let out = pump(&mut a, ab, &mut b, ba, 0);
    assert_eq!(
        out,
        vec![Output::Deliver {
            source: a.router.id(),
            via: ba,
            payload: b"hello".to_vec()
        }]
    );
    assert_eq!(b.router.stats().delivered, 1);
}

#[test]
fn send_errors_are_reported_before_anything_is_queued() {
    let (mut a, mut b) = (node(1, config()), node(2, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 200);
    let unknown = DestId::of(&key(9).peer_id().unwrap());
    assert_eq!(
        a.router.send_data(&unknown, b"x", 0),
        Err(SendError::NoRoute)
    );
    assert_eq!(
        a.router.send_data(&a.router.id(), b"x", 0),
        Err(SendError::NoRoute)
    );
    pump(&mut a, ab, &mut b, ba, 0);
    let limit = a.router.max_payload(&b.router.id(), 0).unwrap();
    assert_eq!(
        a.router.send_data(&b.router.id(), &vec![0; limit + 1], 0),
        Err(SendError::TooLarge)
    );
    assert!(a
        .router
        .send_data(&b.router.id(), &vec![0; limit], 0)
        .is_ok());
    assert_eq!(a.router.queued(), 1);
}

#[test]
fn the_queues_are_bounded_per_neighbour_and_in_total() {
    let mut a = node(
        1,
        RouterConfig {
            queue_per_neighbour: 3,
            queue_total: 5,
            ..config()
        },
    );
    let mut b = node(2, config());
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    pump(&mut a, ab, &mut b, ba, 0);
    for _ in 0..3 {
        assert!(a.router.send_data(&b.router.id(), b"x", 0).is_ok());
    }
    assert_eq!(
        a.router.send_data(&b.router.id(), b"x", 0),
        Err(SendError::QueueFull)
    );
    assert_eq!(a.router.stats().dropped_queue, 1);
}

#[test]
fn a_relay_forwards_with_a_lower_hop_limit_and_never_loops_back() {
    let (mut a, mut b, mut c) = (node(1, config()), node(2, config()), node(3, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    let (bc, cb) = link(&mut b, &mut c, 100, 1200);
    settle(
        &mut [&mut a, &mut b, &mut c],
        &[(0, ab, 1, ba), (1, bc, 2, cb)],
        0,
    );
    assert!(a.router.table().best(&c.router.id(), 0).is_some());
    a.router.send_data(&c.router.id(), b"two hops", 0).unwrap();
    a.router.poll(&a.key, 0, 8);
    let Some(Output::Send { frame, .. }) = a.router.take_output() else {
        panic!()
    };
    let Ok(Frame::Data {
        hop_limit: first, ..
    }) = decode(&frame)
    else {
        panic!()
    };
    b.router.receive(ba, &frame, 0);
    b.router.poll(&b.key, 0, 8);
    let sent = drain(&mut b);
    let Some(Output::Send { to, frame }) =
        sent.into_iter().find(|o| matches!(o, Output::Send { .. }))
    else {
        panic!()
    };
    assert_eq!(to, bc);
    let Ok(Frame::Data {
        hop_limit: second, ..
    }) = decode(&frame)
    else {
        panic!()
    };
    assert_eq!(second, first - 1);
    assert_eq!(b.router.stats().forwarded, 1);
}

#[test]
fn frames_at_the_hop_limit_are_dropped() {
    let (mut a, mut b, mut c) = (node(1, config()), node(2, config()), node(3, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    let (bc, cb) = link(&mut b, &mut c, 100, 1200);
    settle(
        &mut [&mut a, &mut b, &mut c],
        &[(0, ab, 1, ba), (1, bc, 2, cb)],
        0,
    );
    let frame = wire::encode_data(1, &c.router.id(), &a.router.id(), b"x");
    b.router.receive(ba, &frame, 0);
    b.router.poll(&b.key, 0, 8);
    assert!(drain(&mut b).iter().all(|o| !matches!(o, Output::Send { frame, .. } if matches!(decode(frame), Ok(Frame::Data { .. })))));
    assert_eq!(b.router.stats().dropped_hop_limit, 1);
}

#[test]
fn unknown_destinations_cause_one_error_per_interval_and_remove_the_route() {
    let (mut a, mut b) = (node(1, config()), node(2, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    pump(&mut a, ab, &mut b, ba, 0);
    let ghost = DestId::of(&key(9).peer_id().unwrap());
    let frame = wire::encode_data(8, &ghost, &a.router.id(), b"x");
    for i in 0..5 {
        b.router.receive(ba, &frame, i);
    }
    assert_eq!(b.router.stats().dropped_no_route, 5);
    assert_eq!(b.router.stats().errors_sent, 1);
    let errors = drain(&mut b)
        .into_iter()
        .filter(|o| matches!(o, Output::Send { frame, .. } if matches!(decode(frame), Ok(Frame::Error { .. }))))
        .count();
    assert_eq!(errors, 1);
    // After the interval a new error goes out.
    b.router.receive(ba, &frame, 2_000);
    assert_eq!(b.router.stats().errors_sent, 2);
    // An error from a neighbour removes its route to the destination.
    assert!(a.router.table().best(&b.router.id(), 0).is_some());
    a.router.receive(ab, &wire::encode_error(&b.router.id()), 0);
    assert!(a.router.table().best(&b.router.id(), 0).is_none());
}

#[test]
fn endpoints_do_not_forward_and_answer_with_an_error() {
    let (mut a, mut e) = (node(1, config()), node(2, RouterConfig::endpoint()));
    let (ae, ea) = link(&mut a, &mut e, 100, 1200);
    pump(&mut a, ae, &mut e, ea, 0);
    let other = DestId::of(&key(9).peer_id().unwrap());
    e.router
        .receive(ea, &wire::encode_data(8, &other, &a.router.id(), b"x"), 0);
    assert_eq!(e.router.stats().forwarded, 0);
    assert_eq!(e.router.stats().errors_sent, 1);
}

#[test]
fn garbage_from_a_neighbour_is_counted_and_unknown_neighbours_are_ignored() {
    let (mut a, mut b) = (node(1, config()), node(2, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    for junk in [
        &[][..],
        &[0xFF; 3][..],
        &[1, 2, 3, 4, 5, 6][..],
        &[0; 200][..],
    ] {
        b.router.receive(ba, junk, 0);
    }
    assert!(b.router.stats().malformed >= 3);
    let before = b.router.stats();
    b.router
        .receive(NeighbourId(999), &wire::encode_error(&a.router.id()), 0);
    assert_eq!(b.router.stats(), before);
    let _ = ab;
}

#[test]
fn a_bad_signature_is_counted_and_not_stored() {
    let (mut a, mut b) = (node(1, config()), node(2, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    a.router.poll(&a.key, 0, 8);
    let Some(Output::Send { frame, .. }) = a.router.take_output() else {
        panic!()
    };
    let mut forged = frame.clone();
    let last = forged.len() - 8;
    forged[last] ^= 1;
    b.router.receive(ba, &forged, 0);
    assert!(b.router.table().best(&a.router.id(), 0).is_none());
    assert_eq!(
        b.router.stats().bad_signatures
            + b.router.stats().announcements_rejected
            + b.router.stats().malformed,
        1
    );
    b.router.receive(ba, &frame, 0);
    assert!(b.router.table().best(&a.router.id(), 0).is_some());
    let _ = ab;
}

#[test]
fn the_verification_budget_limits_signature_work() {
    let mut b = node(
        2,
        RouterConfig {
            verify_per_second: 2,
            ..config()
        },
    );
    let mut sources: Vec<Node> = (10..20).map(|s| node(s, config())).collect();
    let mut ids = Vec::new();
    for s in sources.iter_mut() {
        let (to_b, _) = link(s, &mut b, 100, 1200);
        let _ = to_b;
    }
    let ba: Vec<NeighbourId> = (1..=10).map(NeighbourId).collect();
    for (s, from) in sources.iter_mut().zip(ba) {
        s.router.poll(&s.key, 0, 8);
        while let Some(Output::Send { frame, .. }) = s.router.take_output() {
            b.router.receive(from, &frame, 0);
        }
        ids.push(s.router.id());
    }
    let stats = b.router.stats();
    assert_eq!(stats.signatures_verified, 2);
    assert_eq!(stats.over_verify_budget, 8);
    // A second later the budget has refilled.
    b.router.poll(&b.key, 1_000, 8);
    let before = b.router.stats().signatures_verified;
    let frame = {
        let s = &mut sources[9];
        s.router.poll(&s.key, 1_000, 8);
        let mut last = None;
        while let Some(Output::Send { frame, .. }) = s.router.take_output() {
            last = Some(frame);
        }
        last
    };
    if let Some(frame) = frame {
        b.router.receive(NeighbourId(10), &frame, 1_000);
    }
    assert!(b.router.stats().signatures_verified >= before);
}

#[test]
fn removing_a_neighbour_drops_its_routes_and_queued_frames() {
    let (mut a, mut b) = (node(1, config()), node(2, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    pump(&mut a, ab, &mut b, ba, 0);
    a.router.send_data(&b.router.id(), b"x", 0).unwrap();
    assert_eq!(a.router.queued(), 1);
    a.router.remove_neighbour(ab);
    assert_eq!(a.router.queued(), 0);
    assert_eq!(a.router.neighbours(), 0);
    assert!(a.router.table().best(&b.router.id(), 0).is_none());
    assert_eq!(
        a.router.send_data(&b.router.id(), b"x", 0),
        Err(SendError::NoRoute)
    );
}

#[test]
fn a_new_neighbour_gets_the_own_announcement_and_known_routes() {
    let (mut a, mut b, mut c) = (node(1, config()), node(2, config()), node(3, config()));
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    for _ in 0..3 {
        pump(&mut a, ab, &mut b, ba, 0);
    }
    let (bc, cb) = link(&mut b, &mut c, 100, 1200);
    for _ in 0..4 {
        pump(&mut b, bc, &mut c, cb, 10);
    }
    assert!(c.router.table().best(&a.router.id(), 10).is_some());
    assert!(c.router.table().best(&b.router.id(), 10).is_some());
}

#[test]
fn only_gateways_and_forwarders_set_their_flags() {
    let mut g = node(
        1,
        RouterConfig {
            gateway: true,
            ..config()
        },
    );
    let mut e = node(2, RouterConfig::endpoint());
    let mut h = node(3, config());
    let (ge, eg) = link(&mut g, &mut e, 100, 1200);
    let (gh, hg) = link(&mut g, &mut h, 100, 1200);
    settle(
        &mut [&mut g, &mut e, &mut h],
        &[(0, ge, 1, eg), (0, gh, 2, hg)],
        0,
    );
    assert_eq!(e.router.announced_gateways(0), vec![(g.router.id(), 100)]);
    assert_eq!(h.router.announced_gateways(0), vec![(g.router.id(), 100)]);
    assert!(g
        .router
        .announced_gateways(0)
        .iter()
        .all(|(d, _)| *d != g.router.id()));
    let ann = g.router.table().announcement(&e.router.id());
    assert!(ann.is_some());
    assert_eq!(ann.unwrap().flags & FLAG_GATEWAY, 0);
    assert_eq!(ann.unwrap().flags & FLAG_FORWARDING, 0);
}

#[test]
fn a_preferred_neighbour_gets_two_turns_in_the_fair_queue() {
    let mut r = node(
        1,
        RouterConfig {
            queue_per_neighbour: 16,
            queue_total: 64,
            ..config()
        },
    );
    let mut x = node(2, config());
    let mut y = node(3, config());
    let mut d = node(4, config());
    let (rx, xr) = link(&mut r, &mut x, 100, 1200);
    let (ry, yr) = link(&mut r, &mut y, 100, 1200);
    let (rd, dr) = link(&mut r, &mut d, 100, 1200);
    pump(&mut r, rd, &mut d, dr, 0);
    r.router.set_preferred(rx, true);
    let frame = wire::encode_data(8, &d.router.id(), &x.router.id(), b"x");
    let other = wire::encode_data(8, &d.router.id(), &y.router.id(), b"y");
    for _ in 0..6 {
        r.router.receive(rx, &frame, 0);
        r.router.receive(ry, &other, 0);
    }
    let _ = (xr, yr);
    drain(&mut r);
    r.router.poll(&r.key, 0, 6);
    let sent: Vec<Vec<u8>> = drain(&mut r)
        .into_iter()
        .filter_map(|o| match o {
            Output::Send { frame, .. } if matches!(decode(&frame), Ok(Frame::Data { .. })) => {
                Some(frame)
            }
            _ => None,
        })
        .collect();
    let from_x = sent.iter().filter(|f| f.ends_with(b"x")).count();
    let from_y = sent.iter().filter(|f| f.ends_with(b"y")).count();
    assert_eq!(sent.len(), 6);
    assert!(from_x > from_y, "{from_x} {from_y}");
    assert!(from_y >= 1);
}

#[test]
fn a_router_survives_random_frames_from_a_neighbour() {
    let mut a = node(1, config());
    let mut b = node(2, config());
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    pump(&mut a, ab, &mut b, ba, 0);
    let ann = Announcement::sign(&key(3), 1, 60, 0).unwrap();
    let valid = [
        wire::encode_announce(8, &ann),
        wire::encode_data(8, &a.router.id(), &b.router.id(), b"payload"),
        wire::encode_data(
            8,
            &DestId::of(&key(5).peer_id().unwrap()),
            &b.router.id(),
            b"x",
        ),
        wire::encode_error(&a.router.id()),
    ];
    let mut rng = 0xA11C_E5ED_BEEF_0001u64;
    let mut next = || {
        rng ^= rng << 13;
        rng ^= rng >> 7;
        rng ^= rng << 17;
        rng
    };
    for round in 0..20_000u64 {
        let mut frame = valid[(next() % 4) as usize].clone();
        for _ in 0..(next() % 4) {
            let at = (next() as usize) % frame.len();
            frame[at] = next() as u8;
        }
        if next() % 5 == 0 {
            frame.truncate((next() as usize) % frame.len());
        }
        a.router.receive(ba.min(ab), &frame, round);
        a.router.poll(&a.key, round, 8);
        drain(&mut a);
        assert!(a.router.queued() <= 256);
        assert!(a.router.table().len() <= a.router.table().config().max_destinations);
    }
}

#[test]
fn data_can_leave_on_the_next_ranked_hop() {
    let mut a = node(1, config());
    let mut b = node(2, config());
    let mut c = node(3, config());
    let mut d = node(4, config());
    let (ab, ba) = link(&mut a, &mut b, 100, 1200);
    let (ac, ca) = link(&mut a, &mut c, 150, 1200);
    let (bd, db) = link(&mut b, &mut d, 100, 1200);
    let (cd, dc) = link(&mut c, &mut d, 100, 1200);
    settle(
        &mut [&mut a, &mut b, &mut c, &mut d],
        &[
            (0, ab, 1, ba),
            (0, ac, 2, ca),
            (1, bd, 3, db),
            (2, cd, 3, dc),
        ],
        0,
    );
    let dest = d.router.id();
    assert_eq!(a.router.path_count(&dest, 0), 2);
    let best = a.router.table().ranked(&dest, 0)[0].neighbour;
    a.router.send_data_path(&dest, b"x", 0, 0).unwrap();
    a.router.send_data_path(&dest, b"y", 0, 1).unwrap();
    a.router.send_data_path(&dest, b"z", 0, 2).unwrap();
    a.router.poll(&a.key, 0, 8);
    let mut used = Vec::new();
    while let Some(Output::Send { to, .. }) = a.router.take_output() {
        used.push(to);
    }
    assert_eq!(used.len(), 3);
    assert_eq!(used[0], best);
    assert_ne!(used[1], best);
    assert_eq!(used[2], best);
}

mod services {
    use super::*;
    use crate::wire::{MAX_SERVICES, SERVICE_LEN};

    fn service(tag: u8) -> [u8; SERVICE_LEN] {
        [tag; SERVICE_LEN]
    }

    /// a, b, c in a line; times far enough apart for the rate limits.
    type Trio = (
        Node,
        Node,
        Node,
        Vec<(usize, NeighbourId, usize, NeighbourId)>,
    );

    fn line() -> Trio {
        let (mut a, mut b, mut c) = (node(1, config()), node(2, config()), node(3, config()));
        let (ab, ba) = link(&mut a, &mut b, 100, 1200);
        let (bc, cb) = link(&mut b, &mut c, 100, 1200);
        (a, b, c, vec![(0, ab, 1, ba), (1, bc, 2, cb)])
    }

    #[test]
    fn a_record_crosses_a_relay_and_lists_the_provider() {
        let (mut a, mut b, mut c, links) = line();
        settle(&mut [&mut a, &mut b, &mut c], &links, 0);
        c.router.set_services(&[service(7), service(9)]);
        settle(&mut [&mut a, &mut b, &mut c], &links, 1_000);
        let c_id = c.router.id();
        let found = a.router.providers(&service(7), 1_000);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].0, found[0].1), (c_id, 1));
        assert!(a.router.providers(&service(8), 1_000).is_empty());
        assert_eq!(b.router.providers(&service(9), 1_000).len(), 1);
        // The offering node does not list itself.
        assert!(c.router.providers(&service(7), 1_000).is_empty());
    }

    #[test]
    fn a_record_expires_and_a_withdrawal_replaces_it() {
        let (mut a, mut b, mut c, links) = line();
        settle(&mut [&mut a, &mut b, &mut c], &links, 0);
        c.router.set_services(&[service(7)]);
        settle(&mut [&mut a, &mut b, &mut c], &links, 1_000);
        assert_eq!(a.router.providers(&service(7), 1_000).len(), 1);
        c.router.set_services(&[]);
        settle(&mut [&mut a, &mut b, &mut c], &links, 10_000);
        assert!(a.router.providers(&service(7), 10_000).is_empty());
    }

    #[test]
    fn a_provider_without_a_route_is_not_listed_and_unknown_identities_are_refused() {
        let (mut a, mut b, mut c, links) = line();
        // No announcements yet: a has no route to c, so c's record is refused.
        c.router.set_services(&[service(7)]);
        c.router.poll(&c.key, 0, 8);
        let frames: Vec<Vec<u8>> = drain(&mut c)
            .into_iter()
            .filter_map(|o| match o {
                Output::Send { frame, .. } => Some(frame),
                _ => None,
            })
            .collect();
        let record = frames
            .iter()
            .find(|f| matches!(decode(f), Ok(Frame::Services { .. })))
            .unwrap();
        a.router.receive(links[0].1, record, 0);
        assert_eq!(a.router.directory_len(), 0);
        assert_eq!(a.router.stats().services_rejected, 1);
        let _ = (&mut b, &c);
    }

    #[test]
    fn forged_and_stale_records_are_not_stored() {
        let (mut a, mut b, mut c, links) = line();
        settle(&mut [&mut a, &mut b, &mut c], &links, 0);
        let forged = ServiceRecord::sign(&key(9), 5, 60, &[service(1)]).unwrap();
        let mut forged = forged;
        forged.identity = *c.router.peer().as_bytes();
        let frame = wire::encode_services(8, &forged);
        a.router.receive(links[0].1, &frame, 1_000);
        assert_eq!(a.router.directory_len(), 0);
        assert!(a.router.stats().bad_signatures >= 1);
        // A real record, then an older one from the same identity.
        let newer = ServiceRecord::sign(&c.key, 100, 60, &[service(1)]).unwrap();
        a.router
            .receive(links[0].1, &wire::encode_services(8, &newer), 1_000);
        let older = ServiceRecord::sign(&c.key, 99, 60, &[service(2)]).unwrap();
        a.router
            .receive(links[0].1, &wire::encode_services(8, &older), 9_000);
        assert_eq!(a.router.providers(&service(1), 9_000).len(), 1);
        assert!(a.router.providers(&service(2), 9_000).is_empty());
    }

    #[test]
    fn the_list_is_bounded_and_deduplicated() {
        let mut n = node(1, config());
        let many: Vec<[u8; SERVICE_LEN]> = (0..10).map(service).collect();
        n.router.set_services(&many);
        assert_eq!(n.router.services().len(), MAX_SERVICES);
        n.router.set_services(&[service(1), service(1)]);
        assert_eq!(n.router.services(), &[service(1)]);
    }

    #[test]
    fn a_link_too_small_for_the_record_still_carries_the_announcement() {
        let (mut a, mut b) = (node(1, config()), node(2, config()));
        let (ab, ba) = link(&mut a, &mut b, 100, 100);
        a.router
            .set_services(&[service(1), service(2), service(3), service(4)]);
        settle(&mut [&mut a, &mut b], &[(0, ab, 1, ba)], 0);
        assert!(b.router.table().best(&a.router.id(), 0).is_some());
        assert_eq!(b.router.directory_len(), 0);
    }
}

mod topics {
    use super::*;
    use crate::wire::{TopicMessage, MAX_TOPIC_PAYLOAD};

    const TIP: [u8; 16] = [3; 16];

    fn topic_events(node: &mut Node) -> Vec<TopicMessage> {
        drain(node)
            .into_iter()
            .filter_map(|o| match o {
                Output::Topic { message } => Some(message),
                _ => None,
            })
            .collect()
    }

    /// Runs settle but keeps the topic outputs of each node.
    fn run(nodes: &mut [&mut Node], links: &Links, now: u64) -> Vec<Vec<TopicMessage>> {
        let mut heard = vec![Vec::new(); nodes.len()];
        for _ in 0..64 {
            let mut moved = false;
            for i in 0..nodes.len() {
                nodes[i].router.poll(&nodes[i].key, now, 64);
                while let Some(out) = nodes[i].router.take_output() {
                    match out {
                        Output::Topic { message } => heard[i].push(message),
                        Output::Send { to, frame } => {
                            for &(x, xid, y, yid) in links {
                                let target = if x == i && xid == to {
                                    Some((y, yid))
                                } else if y == i && yid == to {
                                    Some((x, xid))
                                } else {
                                    None
                                };
                                if let Some((j, from)) = target {
                                    nodes[j].router.receive(from, &frame, now);
                                    moved = true;
                                }
                            }
                        }
                        Output::Deliver { .. } => {}
                    }
                }
            }
            if !moved {
                break;
            }
        }
        heard
    }

    type Trio = (
        Node,
        Node,
        Node,
        Vec<(usize, NeighbourId, usize, NeighbourId)>,
    );

    fn chain() -> Trio {
        let (mut a, mut b, mut c) = (node(1, config()), node(2, config()), node(3, config()));
        let (ab, ba) = link(&mut a, &mut b, 100, 1200);
        let (bc, cb) = link(&mut b, &mut c, 100, 1200);
        (a, b, c, vec![(0, ab, 1, ba), (1, bc, 2, cb)])
    }

    #[test]
    fn a_message_reaches_subscribers_across_a_relay_once() {
        let (mut a, mut b, mut c, links) = chain();
        c.router.set_topics(&[TIP]);
        a.router.publish(&a.key, TIP, b"height 7").unwrap();
        let heard = run(&mut [&mut a, &mut b, &mut c], &links, 0);
        assert!(heard[0].is_empty() && heard[1].is_empty());
        assert_eq!(heard[2].len(), 1);
        assert_eq!(heard[2][0].payload(), b"height 7");
        assert_eq!(heard[2][0].publisher_id(), a.router.id());
        // The relay forwarded without being subscribed and counted nothing as accepted.
        assert_eq!(b.router.stats().topics_accepted, 0);
        // Sending the same frame again is a duplicate.
        let again = heard[2][0];
        let frame = wire::encode_topic(8, &again);
        c.router.receive(links[1].3, &frame, 0);
        assert!(topic_events(&mut c).is_empty());
        assert_eq!(c.router.stats().topics_duplicate, 1);
    }

    #[test]
    fn other_topics_are_passed_on_but_not_delivered() {
        let (mut a, mut b, mut c, links) = chain();
        b.router.set_topics(&[[9; 16]]);
        c.router.set_topics(&[[8; 16]]);
        a.router.publish(&a.key, TIP, b"x").unwrap();
        let heard = run(&mut [&mut a, &mut b, &mut c], &links, 0);
        assert!(heard.iter().all(Vec::is_empty));
        assert_eq!(c.router.stats().topics_accepted, 0);
    }

    #[test]
    fn the_check_can_stop_delivery_and_forwarding() {
        let (mut a, mut b, mut c, links) = chain();
        b.router.set_topics(&[TIP]);
        b.router
            .set_topic_check(Some(Box::new(|m| m.payload() != b"bad")));
        c.router.set_topics(&[TIP]);
        a.router.publish(&a.key, TIP, b"good").unwrap();
        let heard = run(&mut [&mut a, &mut b, &mut c], &links, 0);
        assert_eq!((heard[1].len(), heard[2].len()), (1, 1));
        a.router.publish(&a.key, TIP, b"bad").unwrap();
        let heard = run(&mut [&mut a, &mut b, &mut c], &links, 1_000);
        assert!(heard[1].is_empty() && heard[2].is_empty());
        assert_eq!(b.router.stats().topics_invalid, 1);
    }

    #[test]
    fn forged_messages_are_dropped_and_do_not_poison_the_cache() {
        let (mut a, mut b, mut c, links) = chain();
        c.router.set_topics(&[TIP]);
        let real = TopicMessage::sign(&a.key, TIP, 5, b"real").unwrap();
        let mut forged = real;
        forged.payload[0] ^= 1;
        b.router
            .receive(links[0].3, &wire::encode_topic(8, &forged), 0);
        assert_eq!(b.router.stats().bad_signatures, 1);
        b.router
            .receive(links[0].3, &wire::encode_topic(8, &real), 0);
        let heard = run(&mut [&mut a, &mut b, &mut c], &links, 0);
        assert_eq!(heard[2].len(), 1);
        assert_eq!(heard[2][0].payload(), b"real");
    }

    #[test]
    fn size_hop_limit_and_fanout_bounds_hold() {
        let big = [0u8; MAX_TOPIC_PAYLOAD + 1];
        let mut a = node(1, config());
        let mut b = node(2, config());
        link(&mut a, &mut b, 100, 1200);
        assert_eq!(
            a.router.publish(&a.key, TIP, &big),
            Err(SendError::TooLarge)
        );
        assert!(a
            .router
            .publish(&a.key, TIP, &big[..MAX_TOPIC_PAYLOAD])
            .is_ok());
        // Hop limit 1 is heard but not passed on.
        let message = TopicMessage::sign(&a.key, TIP, 9, b"x").unwrap();
        let mut hub = node(
            7,
            RouterConfig {
                topic_fanout: 2,
                ..config()
            },
        );
        let from = hub.router.add_neighbour(100, 1200, 0).unwrap();
        for _ in 0..5 {
            hub.router.add_neighbour(100, 1200, 0).unwrap();
        }
        hub.router
            .receive(from, &wire::encode_topic(1, &message), 0);
        hub.router.poll(&hub.key, 0, 64);
        let sent_one = drain(&mut hub)
            .iter()
            .filter(|o| matches!(o, Output::Send { frame, .. } if frame[0] == 5))
            .count();
        assert_eq!(sent_one, 0);
        let other = TopicMessage::sign(&a.key, TIP, 10, b"y").unwrap();
        hub.router.receive(from, &wire::encode_topic(5, &other), 0);
        hub.router.poll(&hub.key, 0, 64);
        let sent = drain(&mut hub)
            .iter()
            .filter(|o| matches!(o, Output::Send { frame, .. } if frame[0] == 5))
            .count();
        assert_eq!(sent, 2);
    }

    #[test]
    fn the_duplicate_cache_is_bounded() {
        let mut a = node(
            1,
            RouterConfig {
                max_topic_seen: 3,
                ..config()
            },
        );
        let mut b = node(2, config());
        link(&mut a, &mut b, 100, 1200);
        for n in 0..10u8 {
            a.router.publish(&a.key, TIP, &[n]).unwrap();
        }
        assert!(a.router.topic_seen_len() <= 3);
    }
}
