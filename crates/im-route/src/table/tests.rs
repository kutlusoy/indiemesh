use super::*;
use im_core::identity::IdentityKey;

fn ann(seed: u8, sequence: u32, metric: u16) -> Announcement {
    let key = IdentityKey::from_seed(&[seed; 32]).unwrap();
    let mut a = Announcement::sign(&key, sequence, 60, 0).unwrap();
    // Equal work, so that eviction order is decided by use, not by luck.
    while a.work() != 0 {
        a.nonce += 1;
    }
    a.metric = metric;
    a.hops = 1;
    a
}

fn dest(seed: u8) -> DestId {
    ann(seed, 0, 0).dest()
}

fn small() -> Config {
    Config {
        max_destinations: 8,
        max_next_hops: 2,
        neighbour_quota: 4,
        min_interval_ms: 1_000,
        max_lifetime_s: 120,
        max_pinned: 2,
        preference_bonus: 50,
    }
}

const A: NeighbourId = NeighbourId(1);
const B: NeighbourId = NeighbourId(2);
const C: NeighbourId = NeighbourId(3);

#[test]
fn the_best_metric_wins_and_failover_exists() {
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 5, 300), 1200, 0).unwrap();
    let out = t.accept(B, &ann(1, 5, 200), 1200, 0).unwrap();
    assert!(out.best_changed);
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, B);
    assert_eq!(t.next_hop(&dest(1), Some(B), 0).unwrap().neighbour, A);
    let out = t.accept(C, &ann(1, 5, 250), 1200, 0).unwrap();
    // Only two candidates are kept: the worst of three is dropped.
    assert!(!out.best_changed);
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, B);
    assert_eq!(t.next_hop(&dest(1), Some(B), 0).unwrap().neighbour, C);
}

#[test]
fn stale_duplicate_and_bad_lifetime_are_rejected() {
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 5, 300), 1200, 0).unwrap();
    assert_eq!(t.precheck(A, &ann(1, 4, 100), 0), Err(Reject::Stale));
    assert_eq!(t.precheck(A, &ann(1, 5, 300), 0), Err(Reject::Duplicate));
    assert_eq!(t.precheck(A, &ann(1, 5, 400), 0), Err(Reject::Duplicate));
    let mut zero = ann(1, 6, 100);
    zero.lifetime = 0;
    assert_eq!(t.precheck(B, &zero, 0), Err(Reject::BadLifetime));
    zero.lifetime = 121;
    assert_eq!(t.precheck(B, &zero, 0), Err(Reject::BadLifetime));
}

#[test]
fn sequence_numbers_wrap_around() {
    assert!(newer(1, 0));
    assert!(newer(0, u32::MAX));
    assert!(!newer(u32::MAX, 0));
    assert!(!newer(5, 5));
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, u32::MAX - 1, 300), 1200, 0).unwrap();
    t.accept(A, &ann(1, 2, 300), 1200, 5_000).unwrap();
    assert_eq!(t.best(&dest(1), 5_000).unwrap().sequence, 2);
    assert_eq!(
        t.precheck(B, &ann(1, u32::MAX - 1, 10), 5_000),
        Err(Reject::Stale)
    );
}

#[test]
fn a_newer_sequence_is_feasible_whatever_its_metric() {
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 5, 300), 1200, 0).unwrap();
    t.note_advertised(&dest(1), 5, 300);
    assert_eq!(t.precheck(B, &ann(1, 5, 300), 0), Err(Reject::Infeasible));
    assert_eq!(t.precheck(B, &ann(1, 5, 900), 0), Err(Reject::Infeasible));
    assert!(t.accept(B, &ann(1, 5, 299), 1200, 0).is_ok());
    assert!(t.accept(C, &ann(1, 6, 5_000), 1200, 0).is_ok());
    assert_eq!(t.best(&dest(1), 0).unwrap().sequence, 6);
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, C);
}

#[test]
fn feasibility_prevents_a_route_through_a_node_that_follows_us() {
    // We advertised 100. A neighbour that routes through us must advertise
    // at least 100 plus its link cost, so it can never be feasible.
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 5, 100), 1200, 0).unwrap();
    t.note_advertised(&dest(1), 5, 100);
    t.drop_neighbour(A);
    assert!(t.best(&dest(1), 0).is_none());
    assert_eq!(t.precheck(B, &ann(1, 5, 150), 0), Err(Reject::Infeasible));
    assert!(t.accept(C, &ann(1, 5, 90), 1200, 0).is_ok());
}

#[test]
fn new_sequence_numbers_are_rate_limited_per_neighbour() {
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 1, 100), 1200, 0).unwrap();
    assert_eq!(
        t.precheck(A, &ann(1, 2, 100), 500),
        Err(Reject::RateLimited)
    );
    assert!(t.accept(A, &ann(1, 2, 100), 1200, 1_000).is_ok());
}

#[test]
fn a_neighbour_cannot_exceed_its_share() {
    let mut t = RouteTable::new(small()).unwrap();
    for seed in 1..=4 {
        t.accept(A, &ann(seed, 1, 100), 1200, u64::from(seed))
            .unwrap();
    }
    // A fifth destination from A replaces A's least recently used entry.
    t.accept(A, &ann(5, 1, 100), 1200, 10).unwrap();
    assert_eq!(t.len(), 4);
    assert!(t.best(&dest(1), 10).is_none());
    assert!(t.best(&dest(5), 10).is_some());
    t.accept(B, &ann(9, 1, 100), 1200, 11).unwrap();
    assert_eq!(t.len(), 5);
}

#[test]
fn a_full_table_evicts_from_the_heaviest_neighbour() {
    let mut t = RouteTable::new(small()).unwrap();
    for seed in 1..=4 {
        t.accept(A, &ann(seed, 1, 100), 1200, u64::from(seed))
            .unwrap();
    }
    for seed in 10..=13 {
        t.accept(B, &ann(seed, 1, 100), 1200, u64::from(seed))
            .unwrap();
    }
    assert_eq!(t.len(), 8);
    t.accept(C, &ann(20, 1, 100), 1200, 30).unwrap();
    assert_eq!(t.len(), 8);
    assert!(t.best(&dest(20), 30).is_some());
    let held_by_b = (10..=13)
        .filter(|s| t.best(&dest(*s), 30).is_some())
        .count();
    let held_by_a = (1..=4).filter(|s| t.best(&dest(*s), 30).is_some()).count();
    assert_eq!(held_by_a + held_by_b, 7);
}

#[test]
fn pinned_destinations_survive_pressure() {
    let mut t = RouteTable::new(Config {
        neighbour_quota: 2,
        ..small()
    })
    .unwrap();
    t.accept(A, &ann(1, 1, 100), 1200, 1).unwrap();
    t.accept(A, &ann(2, 1, 100), 1200, 2).unwrap();
    assert!(t.pin(dest(1)));
    assert!(t.pin(dest(2)));
    assert!(!t.pin(dest(3)));
    assert_eq!(t.accept(A, &ann(3, 1, 100), 1200, 3), Err(Reject::Quota));
    assert!(t.best(&dest(1), 3).is_some() && t.best(&dest(2), 3).is_some());
}

#[test]
fn routes_expire_and_records_are_forgotten_later() {
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 1, 100), 1200, 0).unwrap();
    assert!(t.best(&dest(1), 59_999).is_some());
    assert!(t.best(&dest(1), 60_000).is_none());
    t.expire(60_000);
    // The record stays for one maximum lifetime so old announcements stay stale.
    assert_eq!(t.len(), 1);
    assert_eq!(t.precheck(B, &ann(1, 0, 10), 60_000), Err(Reject::Stale));
    t.expire(121_000);
    assert!(t.is_empty());
}

#[test]
fn a_lost_neighbour_takes_its_routes_with_it() {
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 1, 100), 1200, 0).unwrap();
    t.accept(B, &ann(1, 1, 90), 1200, 0).unwrap();
    t.drop_neighbour(B);
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, A);
    t.remove_route(&dest(1), A);
    assert!(t.best(&dest(1), 0).is_none());
}

#[test]
fn path_mtu_is_the_smallest_along_the_way() {
    let mut t = RouteTable::new(small()).unwrap();
    let mut a = ann(1, 1, 100);
    a.path_mtu = 600;
    t.accept(A, &a, 1200, 0).unwrap();
    assert_eq!(t.best(&dest(1), 0).unwrap().path_mtu, 600);
    let mut b = ann(2, 1, 100);
    b.path_mtu = 1500;
    t.accept(A, &b, 400, 0).unwrap();
    assert_eq!(t.best(&dest(2), 0).unwrap().path_mtu, 400);
}

#[test]
fn a_preferred_neighbour_wins_close_calls_only() {
    let mut t = RouteTable::new(small()).unwrap();
    t.set_preferred(B, true);
    t.accept(A, &ann(1, 5, 200), 1200, 0).unwrap();
    // 40 worse, but within the credit of 50.
    t.accept(B, &ann(1, 5, 240), 1200, 0).unwrap();
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, B);
    // The real metric is unchanged.
    assert_eq!(t.best(&dest(1), 0).unwrap().metric, 240);
    // A much worse route does not win.
    t.accept(C, &ann(2, 5, 100), 1200, 0).unwrap();
    t.accept(B, &ann(2, 5, 400), 1200, 0).unwrap();
    assert_eq!(t.best(&dest(2), 0).unwrap().neighbour, C);
}

#[test]
fn changing_the_preference_reranks_stored_routes() {
    let mut t = RouteTable::new(small()).unwrap();
    t.accept(A, &ann(1, 5, 200), 1200, 0).unwrap();
    t.accept(B, &ann(1, 5, 230), 1200, 0).unwrap();
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, A);
    t.set_preferred(B, true);
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, B);
    t.set_preferred(B, false);
    assert_eq!(t.best(&dest(1), 0).unwrap().neighbour, A);
}

#[test]
fn preference_does_not_relax_the_feasibility_rule() {
    let mut t = RouteTable::new(small()).unwrap();
    t.set_preferred(B, true);
    t.accept(A, &ann(1, 5, 100), 1200, 0).unwrap();
    t.note_advertised(&dest(1), 5, 100);
    assert_eq!(t.precheck(B, &ann(1, 5, 120), 0), Err(Reject::Infeasible));
}

#[test]
fn a_preferred_neighbour_has_twice_the_quota() {
    let mut t = RouteTable::new(Config {
        max_destinations: 20,
        ..small()
    })
    .unwrap();
    t.set_preferred(A, true);
    for seed in 1..=8 {
        t.accept(A, &ann(seed, 1, 100), 1200, u64::from(seed))
            .unwrap();
    }
    assert_eq!(t.len(), 8);
    for seed in 11..=14 {
        t.accept(B, &ann(seed, 1, 100), 1200, u64::from(seed))
            .unwrap();
    }
    t.accept(B, &ann(15, 1, 100), 1200, 20).unwrap();
    // B stayed at its quota of 4 by replacing its own entry.
    assert_eq!(
        (11..=15)
            .filter(|s| t.best(&dest(*s), 20).is_some())
            .count(),
        4
    );
}

#[test]
fn a_dropped_neighbour_is_no_longer_preferred() {
    let mut t = RouteTable::new(small()).unwrap();
    t.set_preferred(A, true);
    t.drop_neighbour(A);
    assert!(!t.is_preferred(A));
}

fn worked(seed: u8, bits: u8) -> Announcement {
    let key = IdentityKey::from_seed(&[seed; 32]).unwrap();
    let mut a = Announcement::sign_with_work(&key, 1, 60, 0, bits).unwrap();
    a.metric = 100;
    a.hops = 1;
    a
}

#[test]
fn entries_with_work_outlast_a_flood_without_it() {
    let mut t = RouteTable::new(small()).unwrap();
    for seed in 1..=4 {
        t.accept(A, &worked(seed, 6), 1200, u64::from(seed))
            .unwrap();
    }
    // Free identities are refused while the share is full of worked ones.
    let mut refused = 0;
    for seed in 10..60 {
        let mut free = ann(seed, 1, 100);
        free.nonce = 0;
        while free.work() >= 6 {
            free.nonce += 1;
        }
        if t.accept(A, &free, 1200, 20).is_err() {
            refused += 1;
        }
    }
    assert_eq!(refused, 50);
    for seed in 1..=4 {
        assert!(t.best(&dest(seed), 20).is_some(), "entry {seed}");
    }
    // An identity that mined at least as much takes the weakest slot.
    t.accept(A, &worked(70, 8), 1200, 21).unwrap();
    assert!(t.best(&dest(70), 21).is_some());
    assert_eq!(t.len(), 4);
}

#[test]
fn eviction_under_table_pressure_takes_the_least_work_first() {
    let mut t = RouteTable::new(small()).unwrap();
    // Two neighbours fill the table of eight.
    for seed in 1..=4 {
        t.accept(A, &worked(seed, 1 + seed), 1200, u64::from(seed))
            .unwrap();
        t.accept(B, &worked(seed + 20, 1 + seed), 1200, u64::from(seed))
            .unwrap();
    }
    assert_eq!(t.len(), 8);
    // C brings an entry with more work than the weakest: the weakest goes.
    t.accept(C, &worked(90, 9), 1200, 30).unwrap();
    assert_eq!(t.len(), 8);
    assert!(t.best(&dest(90), 30).is_some());
    let weakest = [1u8, 21]
        .iter()
        .filter(|s| t.best(&dest(**s), 30).is_none())
        .count();
    assert_eq!(weakest, 1);
}

#[test]
fn a_verification_is_reused_only_for_the_same_signed_fields() {
    let mut t = RouteTable::new(small()).unwrap();
    let a = ann(1, 5, 300);
    t.accept(A, &a, 1200, 0).unwrap();
    assert!(t.is_verified(&a));
    // What the wire lets a forwarder change does not matter.
    let mut moved = a;
    moved.metric = 10;
    moved.hops = 9;
    moved.path_mtu = 576;
    assert!(t.is_verified(&moved));
    // Every signed field and the signature do.
    let mut sequence = a;
    sequence.sequence += 1;
    let mut lifetime = a;
    lifetime.lifetime += 1;
    let mut flags = a;
    flags.flags ^= 1;
    let mut nonce = a;
    nonce.nonce ^= 1;
    let mut signature = a;
    signature.signature[0] ^= 1;
    for (name, changed) in [
        ("sequence", sequence),
        ("lifetime", lifetime),
        ("flags", flags),
        ("nonce", nonce),
        ("signature", signature),
    ] {
        assert!(!t.is_verified(&changed), "{name}");
    }
}
