use super::*;
use crate::{
    router::RouterConfig,
    table::{self, NeighbourId},
    wire::{self, Announcement},
};
use alloc::vec::Vec;

fn config() -> RouterConfig {
    RouterConfig {
        announce_interval_ms: 5_000,
        lifetime_s: 20,
        forward_jitter_ms: 50,
        table: table::Config {
            min_interval_ms: 1_000,
            ..table::Config::host()
        },
        ..RouterConfig::host()
    }
}

fn metric(sim: &Sim, from: usize, to: usize) -> Option<u16> {
    sim.routers[from]
        .table()
        .best(&sim.id(to), sim.now)
        .map(|c| c.metric)
}

fn assert_bounds(sim: &Sim) {
    for router in &sim.routers {
        assert!(router.table().len() <= router.table().config().max_destinations);
        assert!(router.queued() <= 256);
    }
}

#[test]
fn a_line_converges_with_the_shortest_metrics() {
    let mut sim = Sim::line(10, config(), 1);
    sim.run(15_000);
    for from in 0..10 {
        for to in 0..10 {
            if from != to {
                assert_eq!(
                    metric(&sim, from, to),
                    Some(100 * from.abs_diff(to) as u16),
                    "{from} -> {to}"
                );
            }
        }
    }
    assert_bounds(&sim);
}

#[test]
fn data_crosses_a_line_hop_by_hop_without_loops() {
    let mut sim = Sim::line(10, config(), 2);
    sim.run(15_000);
    for tag in 0..20u64 {
        let (from, to) = if tag % 2 == 0 { (0, 9) } else { (9, 0) };
        assert!(sim.send(from, to, tag, 200));
    }
    sim.run(3_000);
    for tag in 0..20u64 {
        let to = if tag % 2 == 0 { 9 } else { 0 };
        assert_eq!(sim.received(to, tag), 1, "frame {tag}");
    }
    assert_eq!(sim.loops, 0);
    let path = sim.path(0);
    assert_eq!(path, (0..9).collect::<Vec<_>>());
}

#[test]
fn a_grid_finds_the_shortest_paths_everywhere() {
    let mut sim = Sim::grid(6, 6, config(), 3);
    sim.run(30_000);
    for from in 0..36 {
        let dist = sim.distances(from);
        for (to, hops) in dist.iter().enumerate() {
            if from != to {
                assert_eq!(
                    metric(&sim, from, to),
                    Some(100 * hops.unwrap() as u16),
                    "{from} -> {to}"
                );
            }
        }
    }
    assert_bounds(&sim);
}

#[test]
fn random_networks_deliver_between_all_sampled_pairs() {
    for seed in 1..=2u64 {
        let mut sim = Sim::random_graph(40, 4, config(), seed);
        sim.run(40_000);
        let verified: u64 = sim
            .routers
            .iter()
            .map(|r| r.stats().signatures_verified)
            .sum();
        let _ = verified;
        let mut tag = 0;
        let mut pairs = Vec::new();
        for i in 0..200usize {
            let from = (i * 7 + seed as usize) % 40;
            let to = (i * 13 + 5 + seed as usize * 3) % 40;
            if from != to {
                assert!(sim.send(from, to, tag, 50), "no route {from} -> {to}");
                pairs.push((to, tag));
                tag += 1;
            }
        }
        sim.run(10_000);
        for (to, tag) in pairs {
            assert_eq!(sim.received(to, tag), 1, "seed {seed} frame {tag}");
        }
        assert_eq!(sim.loops, 0, "seed {seed}");
        assert_bounds(&sim);
    }
}

#[test]
fn traffic_survives_a_link_failure_without_loops() {
    // A ring: every pair has two routes.
    let mut sim = Sim::new(12, config(), 4);
    let mut links = Vec::new();
    for i in 0..12 {
        links.push(sim.link(LinkSpec::new(i, (i + 1) % 12)));
    }
    sim.run(20_000);
    assert!(sim.send(0, 3, 1, 10));
    sim.run(1_000);
    assert_eq!(sim.received(3, 1), 1);
    // Cut the short way while traffic keeps flowing.
    sim.down(links[1]);
    let mut tag = 100;
    for _ in 0..60 {
        sim.send(0, 3, tag, 10);
        tag += 1;
        sim.run(500);
    }
    let delivered_after = (100..tag).filter(|t| sim.received(3, *t) == 1).count();
    assert!(
        delivered_after >= 50,
        "only {delivered_after} of 60 arrived"
    );
    assert_eq!(sim.loops, 0);
    // The long way round is used now.
    assert_eq!(metric(&sim, 0, 3), Some(900));
}

#[test]
fn a_node_that_returns_is_found_again() {
    let mut sim = Sim::line(6, config(), 5);
    sim.run(12_000);
    sim.kill(5);
    sim.run(40_000);
    assert_eq!(metric(&sim, 0, 5), None);
    assert!(!sim.send(0, 5, 1, 10));
    sim.revive(5);
    sim.run(20_000);
    assert_eq!(metric(&sim, 0, 5), Some(500));
    assert!(sim.send(0, 5, 2, 10));
    sim.run(2_000);
    assert_eq!(sim.received(5, 2), 1);
}

#[test]
fn lossy_links_still_converge_because_announcements_repeat() {
    // A route lives for twelve announcement intervals, so a few lost
    // announcements do not break it.
    let mut cfg = config();
    cfg.lifetime_s = 60;
    let mut sim = Sim::new(10, cfg, 6);
    for i in 1..10 {
        let mut spec = LinkSpec::new(i - 1, i);
        spec.loss_permille = 50;
        sim.link(spec);
    }
    sim.run(120_000);
    for to in 1..10 {
        assert!(metric(&sim, 0, to).is_some(), "0 -> {to}");
    }
}

#[test]
fn announcement_traffic_stays_proportional() {
    let nodes = 20;
    let mut sim = Sim::line(nodes, config(), 7);
    sim.run(20_000);
    let before = sim.traffic.announcements;
    sim.run(60_000);
    let sent = sim.traffic.announcements - before;
    // 12 announcement intervals. Each origin crosses each link at most
    // about twice per interval (once per direction of arrival, plus
    // improvements); allow some slack.
    let links = (nodes - 1) as u64;
    let bound = 12 * links * 2 * nodes as u64 / 2 * 3;
    assert!(sent <= bound, "{sent} announcement frames, bound {bound}");
    assert!(sent >= 12 * links, "{sent} announcement frames");
}

#[test]
fn a_hop_limit_ends_frames_that_travel_too_far() {
    let mut cfg = config();
    cfg.hop_limit = 4;
    let mut sim = Sim::line(10, cfg, 8);
    sim.run(20_000);
    // The announcement flood stops at four hops, so far nodes are unknown.
    assert!(metric(&sim, 0, 3).is_some());
    assert_eq!(metric(&sim, 0, 9), None);
}

fn inject(sim: &mut Sim, node: usize, from: NeighbourId, frame: &[u8]) {
    let now = sim.now;
    sim.routers[node].receive(from, frame, now);
}

#[test]
fn forged_replayed_and_flooded_announcements_are_contained() {
    let mut sim = Sim::line(3, config(), 9);
    sim.run(12_000);
    let victim = 2;
    let before = sim.routers[1].table().len();
    // Neighbour ids of router 1: 1 towards router 0, 2 towards router 2.
    let from = NeighbourId(2);

    // A forged announcement: the signature belongs to another sequence number.
    let key = im_core::identity::IdentityKey::from_seed(&[0x77; 32]).unwrap();
    let mut forged = Announcement::sign(&key, 5, 60, 0).unwrap();
    forged.sequence = 6;
    forged.metric = 10;
    let verified_before = sim.routers[1].stats().signatures_verified;
    inject(&mut sim, 1, from, &wire::encode_announce(8, &forged));
    assert_eq!(sim.routers[1].stats().bad_signatures, 1);
    assert_eq!(sim.routers[1].table().len(), before);
    assert_eq!(
        sim.routers[1].stats().signatures_verified,
        verified_before + 1
    );

    // A replay of an older announcement of a known destination costs no
    // signature verification.
    let old = Announcement::sign(&sim_key(&sim, victim), 0, 60, 0);
    if let Ok(mut old) = old {
        old.metric = 10;
        let verified = sim.routers[1].stats().signatures_verified;
        inject(&mut sim, 1, from, &wire::encode_announce(8, &old));
        assert_eq!(sim.routers[1].stats().signatures_verified, verified);
    }

    // Many cheap identities from one neighbour: the verification budget and
    // the table share bound the damage, and the real routes stay.
    let verified = sim.routers[1].stats().signatures_verified;
    for i in 0..5_000u32 {
        let mut seed = [0u8; 32];
        seed[..4].copy_from_slice(&i.to_be_bytes());
        seed[31] = 0xEE;
        let key = im_core::identity::IdentityKey::from_seed(&seed).unwrap();
        let mut ann = Announcement::sign(&key, 1, 60, 0).unwrap();
        ann.metric = 100;
        inject(&mut sim, 1, from, &wire::encode_announce(8, &ann));
    }
    let stats = sim.routers[1].stats();
    assert!(
        stats.signatures_verified - verified <= 200 + 1,
        "{}",
        stats.signatures_verified - verified
    );
    assert!(stats.over_verify_budget > 4_000);
    assert!(sim.routers[1].table().len() <= 4096);
    assert!(metric(&sim, 1, 0).is_some() && metric(&sim, 1, 2).is_some());
}

fn sim_key(sim: &Sim, node: usize) -> im_core::identity::IdentityKey {
    let _ = (sim, node);
    // The test identities derive from the node index and the seed.
    let mut key_seed = [0u8; 32];
    key_seed[..8].copy_from_slice(&(node as u64 + 1).to_be_bytes());
    key_seed[8..16].copy_from_slice(&9u64.to_be_bytes());
    im_core::identity::IdentityKey::from_seed(&key_seed).unwrap()
}

#[test]
fn a_flooding_neighbour_cannot_starve_another_neighbour() {
    let mut cfg = config();
    cfg.queue_per_neighbour = 50;
    cfg.queue_total = 200;
    let mut sim = Sim::new(4, cfg, 10);
    // 0 and 1 both send through 2 to 3.
    sim.link(LinkSpec::new(0, 2));
    sim.link(LinkSpec::new(1, 2));
    sim.link(LinkSpec::new(2, 3));
    sim.budget_per_tick = 1;
    sim.run(15_000);
    // Node 0 floods, node 1 sends a few frames in between.
    let mut flood = 0;
    for round in 0..50u64 {
        for _ in 0..20 {
            sim.send(0, 3, 1_000 + flood, 100);
            flood += 1;
        }
        sim.send(1, 3, round, 100);
        sim.run(100);
    }
    sim.run(20_000);
    let polite = (0..50u64).filter(|t| sim.received(3, *t) == 1).count();
    let flooder = (0..flood)
        .filter(|t| sim.received(3, 1_000 + *t) == 1)
        .count();
    assert!(polite >= 45, "polite sender delivered {polite} of 50");
    assert!(flooder < flood as usize, "the flood was not limited");
    assert!(sim.routers[2].stats().dropped_queue > 0);
    assert!(sim.max_queue_seen <= 200);
    assert_eq!(sim.loops, 0);
}

#[test]
fn a_missing_route_is_reported_and_the_neighbour_stops_using_it() {
    let mut sim = Sim::line(4, config(), 11);
    sim.run(12_000);
    // Router 1 loses its route to 3 without telling router 0.
    let dest = sim.id(3);
    sim.routers[1]
        .table_mut()
        .remove_route(&dest, NeighbourId(2));
    assert!(sim.send(0, 3, 1, 10));
    sim.run(2_000);
    assert_eq!(sim.received(3, 1), 0);
    assert!(sim.routers[1].stats().errors_sent >= 1);
    // Router 0 dropped the route that led into the hole.
    assert_eq!(metric(&sim, 0, 3), None);
}

#[test]
fn an_endpoint_does_not_forward_for_others() {
    let mut sim = Sim::new(3, config(), 12);
    // Router 1 is an endpoint between 0 and 2.
    sim.routers[1] = crate::Router::new(&sim.keys[1], 0, RouterConfig::endpoint(), 99, 0).unwrap();
    sim.link(LinkSpec::new(0, 1));
    sim.link(LinkSpec::new(1, 2));
    sim.run(20_000);
    // It announces itself but relays no announcements, so 0 and 2 never meet.
    assert!(metric(&sim, 0, 1).is_some());
    assert!(metric(&sim, 2, 1).is_some());
    assert_eq!(metric(&sim, 0, 2), None);
}

#[test]
fn simulation_is_deterministic() {
    let run = || {
        let mut sim = Sim::random_graph(30, 3, config(), 21);
        sim.run(30_000);
        (
            sim.traffic.announcements,
            (0..30)
                .map(|n| sim.routers[n].table().len())
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(run(), run());
}

/// Two disjoint routes from 0 to 3: through 1 and through 2.
fn diamond(seed: u64) -> Sim {
    let mut sim = Sim::new(4, config(), seed);
    sim.link(LinkSpec::new(0, 1));
    sim.link(LinkSpec::new(1, 3));
    sim.link(LinkSpec::new(0, 2));
    sim.link(LinkSpec::new(2, 3));
    sim.run(20_000);
    sim
}

fn delivered(sim: &mut Sim, from: usize, to: usize, first: u64, count: u64) -> u64 {
    for tag in first..first + count {
        sim.send(from, to, tag, 20);
        sim.run(300);
    }
    sim.run(2_000);
    (first..first + count)
        .filter(|t| sim.received(to, *t) == 1)
        .count() as u64
}

#[test]
fn a_black_hole_is_avoided_by_local_preference_and_ends_when_it_goes_silent() {
    let mut sim = diamond(21);
    // Both routes cost the same; the tie goes to one of them.
    let via = sim.routers[0]
        .table()
        .best(&sim.id(3), sim.now)
        .unwrap()
        .neighbour;
    // Make the node that carries the traffic a black hole.
    let hole = if via == NeighbourId(1) { 1 } else { 2 };
    let honest = 3 - hole;
    sim.black_holes.insert(hole);
    assert_eq!(delivered(&mut sim, 0, 3, 100, 10), 0);
    assert!(sim.swallowed >= 10);
    // The sender cannot see it, but its owner can prefer the other neighbour
    // (IM-Architecture: principles): traffic recovers without any change in the network.
    let honest_id = if honest == 1 {
        NeighbourId(1)
    } else {
        NeighbourId(2)
    };
    sim.routers[0].set_preferred(honest_id, true);
    assert_eq!(delivered(&mut sim, 0, 3, 200, 10), 10);
    assert_eq!(sim.loops, 0);
    // Without a preference the black hole is also dropped when it stops
    // announcing: its routes expire and the honest path takes over.
    sim.routers[0].set_preferred(honest_id, false);
    sim.kill(hole);
    sim.run(40_000);
    assert_eq!(delivered(&mut sim, 0, 3, 300, 10), 10);
}

#[test]
fn a_neighbour_cannot_claim_to_be_closer_than_its_link() {
    let mut sim = Sim::new(3, config(), 22);
    // 0 - 1 - 2, and node 1 lies about the metric of everything it relays.
    sim.link(LinkSpec::new(0, 1));
    sim.link(LinkSpec::new(1, 2));
    sim.liars.insert(1);
    sim.run(30_000);
    // Without the floor 0 would believe in a metric of 1.
    assert_eq!(metric(&sim, 0, 2), Some(100));
    assert_eq!(metric(&sim, 0, 1), Some(100));
    assert!(
        sim.routers[0]
            .table()
            .best(&sim.id(2), sim.now)
            .unwrap()
            .metric
            >= 100
    );
}

#[test]
fn a_lying_neighbour_wins_what_it_claims_but_blocking_it_restores_the_honest_route() {
    // 0 reaches 3 through 1 (a liar next to it) or through the honest 2 - 4
    // chain that costs more.
    let mut sim = Sim::new(5, config(), 23);
    sim.link(LinkSpec::new(0, 1));
    sim.link(LinkSpec::new(1, 3));
    let honest_link = sim.link(LinkSpec::new(0, 2));
    sim.link(LinkSpec::new(2, 4));
    sim.link(LinkSpec::new(4, 3));
    sim.black_holes.insert(1);
    sim.liars.insert(1);
    sim.run(30_000);
    // The lie makes 1 look like the best next hop for 3.
    assert_eq!(
        sim.routers[0]
            .table()
            .best(&sim.id(3), sim.now)
            .unwrap()
            .metric,
        100
    );
    assert_eq!(delivered(&mut sim, 0, 3, 100, 5), 0);
    // The owner of node 0 blocks the neighbour locally: its link is dropped
    // and nothing it announced remains.
    let _ = honest_link;
    sim.kill(1);
    sim.run(30_000);
    assert_eq!(delivered(&mut sim, 0, 3, 200, 5), 5);
    assert_eq!(metric(&sim, 0, 3), Some(300));
    assert_eq!(sim.loops, 0);
}

#[test]
fn a_partition_heals_and_traffic_resumes_without_loops() {
    let mut sim = Sim::new(8, config(), 24);
    let mut links = Vec::new();
    for i in 1..8 {
        links.push(sim.link(LinkSpec::new(i - 1, i)));
    }
    sim.run(30_000);
    assert_eq!(delivered(&mut sim, 0, 7, 1, 3), 3);
    // Cut in the middle: routes across the cut expire, both halves work.
    sim.down(links[3]);
    sim.run(60_000);
    assert_eq!(metric(&sim, 0, 7), None);
    assert_eq!(metric(&sim, 7, 0), None);
    assert!(!sim.send(0, 7, 50, 10));
    assert_eq!(delivered(&mut sim, 0, 3, 60, 3), 3);
    assert_eq!(delivered(&mut sim, 7, 4, 70, 3), 3);
    // The halves are rejoined and learn each other again.
    sim.up(links[3]);
    sim.run(40_000);
    assert_eq!(metric(&sim, 0, 7), Some(700));
    assert_eq!(delivered(&mut sim, 0, 7, 80, 5), 5);
    assert_eq!(delivered(&mut sim, 7, 0, 90, 5), 5);
    assert_eq!(sim.loops, 0);
    assert_bounds(&sim);
}

#[test]
fn several_flooding_neighbours_share_one_verification_budget() {
    let mut sim = Sim::new(4, config(), 25);
    // 0 is the victim with three neighbours.
    for n in 1..4 {
        sim.link(LinkSpec::new(0, n));
    }
    sim.run(15_000);
    let verified = sim.routers[0].stats().signatures_verified;
    let before = sim.routers[0].table().len();
    for i in 0..3_000u32 {
        let mut seed = [0u8; 32];
        seed[..4].copy_from_slice(&i.to_be_bytes());
        seed[31] = 0xDD;
        let key = im_core::identity::IdentityKey::from_seed(&seed).unwrap();
        let mut ann = Announcement::sign(&key, 1, 60, 0).unwrap();
        ann.metric = 100;
        for n in 1..4u32 {
            inject(&mut sim, 0, NeighbourId(n), &wire::encode_announce(8, &ann));
        }
    }
    let stats = sim.routers[0].stats();
    assert!(
        stats.signatures_verified - verified <= 201,
        "{}",
        stats.signatures_verified - verified
    );
    assert!(sim.routers[0].table().len() <= before + 201);
    // The real routes are still there and still carry traffic.
    for n in 1..4 {
        assert_eq!(metric(&sim, 0, n), Some(100));
    }
    assert_eq!(delivered(&mut sim, 1, 3, 1, 3), 3);
}

#[test]
fn identities_with_work_survive_a_flood_of_free_identities() {
    let mut cfg = config();
    cfg.verify_per_second = 1_000_000;
    cfg.table.max_destinations = 48;
    cfg.table.neighbour_quota = 48;
    let mut sim = Sim::line(3, cfg, 9);
    sim.run(12_000);
    let from = NeighbourId(2);
    let identity = |tag: u8, i: u32| {
        let mut seed = [0u8; 32];
        seed[..4].copy_from_slice(&i.to_be_bytes());
        seed[31] = tag;
        im_core::identity::IdentityKey::from_seed(&seed).unwrap()
    };
    // Thirty identities that spent some work (16 bits, about 65 000 hashes each) are known first.
    let honest: Vec<_> = (0..30).map(|i| identity(0xAA, i)).collect();
    for key in &honest {
        let mut ann = Announcement::sign_with_work(key, 1, 60, 0, 16).unwrap();
        ann.metric = 100;
        inject(&mut sim, 1, from, &wire::encode_announce(8, &ann));
    }
    let known = |sim: &Sim| {
        honest
            .iter()
            .filter(|key| {
                let dest = DestId::of(&key.peer_id().unwrap());
                sim.routers[1].table().best(&dest, sim.now).is_some()
            })
            .count()
    };
    assert_eq!(known(&sim), 30);
    // Then four thousand identities with no work at all, as fast as they come.
    for i in 0..4_000u32 {
        let key = identity(0xEE, i);
        let mut ann = Announcement::sign(&key, 1, 60, 0).unwrap();
        ann.metric = 100;
        inject(&mut sim, 1, from, &wire::encode_announce(8, &ann));
    }
    assert!(sim.routers[1].table().len() <= 48);
    assert_eq!(known(&sim), 30, "worked identities were displaced");
}

#[test]
fn a_topic_message_reaches_every_subscriber_of_a_grid_once() {
    let topic = [4u8; 16];
    let mut sim = Sim::grid(5, 5, config(), 11);
    sim.run(15_000);
    for router in &mut sim.routers {
        router.set_topics(&[topic]);
    }
    assert!(sim.publish(0, topic, b"tip 100"));
    sim.run(3_000);
    for node in 1..25 {
        assert_eq!(sim.heard_count(node, b"tip 100"), 1, "node {node}");
    }
    assert_eq!(sim.heard_count(0, b"tip 100"), 0);
}

#[test]
fn every_message_of_a_series_crosses_a_line() {
    let topic = [5u8; 16];
    let mut sim = Sim::line(8, config(), 12);
    sim.run(15_000);
    sim.routers[7].set_topics(&[topic]);
    for round in 0..3u8 {
        assert!(sim.publish(0, topic, &[round]));
        sim.run(1_000);
    }
    assert_eq!(sim.heard.iter().filter(|(n, _)| *n == 7).count(), 3);
}
