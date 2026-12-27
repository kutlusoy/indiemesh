use super::*;
use crate::{
    gateway::tests::{join, key},
    Config, RouterConfig,
};
use im_core::trust::Caps;
use std::time::Duration;

const TICK: Duration = Duration::from_millis(5);

struct Side {
    node: Node,
    requests: Requests,
    trust: TrustStore<8>,
}

fn fast() -> RouterConfig {
    RouterConfig {
        announce_interval_ms: 500,
        lifetime_s: 10,
        forward_jitter_ms: 20,
        ..RouterConfig::host()
    }
}

/// a, b, c in a line over TCP: a and c are not neighbours.
fn line() -> [Side; 3] {
    let mut sides = [1, 2, 3].map(|seed| {
        let node = Node::new(key(seed), Config::default()).unwrap();
        let trust = TrustStore::new(node.peer_id());
        Side {
            node,
            requests: Requests::new(),
            trust,
        }
    });
    let [a, b, c] = &mut sides;
    join(&mut a.node, &mut b.node);
    join(&mut b.node, &mut c.node);
    for side in &mut sides {
        side.node.enable_routing(fast()).unwrap();
        side.node.accept_routed(|_| true);
    }
    sides
}

/// Like `line`, and a and c are neighbours too: sessions need no route and no fallback dial,
/// so the tests do not depend on the clock.
fn triangle() -> [Side; 3] {
    let mut sides = [1, 2, 3].map(|seed| {
        let node = Node::new(key(seed), Config::default()).unwrap();
        let trust = TrustStore::new(node.peer_id());
        Side {
            node,
            requests: Requests::new(),
            trust,
        }
    });
    let [a, _, c] = &mut sides;
    join(&mut a.node, &mut c.node);
    sides
}

fn run(sides: &mut [Side; 3], from: u64, rounds: u64, done: impl Fn(&[Side; 3]) -> bool) -> bool {
    for i in 0..rounds {
        for side in sides.iter_mut() {
            let events = side.node.poll(TICK);
            side.requests
                .poll(&mut side.node, &side.trust, &events, from + i * 100);
        }
        if done(sides) {
            return true;
        }
    }
    false
}

#[test]
fn a_request_reaches_a_node_that_is_not_a_neighbour_and_the_receiver_decides() {
    let mut sides = line();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    sides[0].trust.trust_verified(c, Caps::MESSAGE).unwrap();
    sides[0].requests.set_nick("Anna");
    let id = sides[0].requests.send(c, "We met at the pass", 0).unwrap();
    assert!(run(&mut sides, 0, 600, |s| !s[2]
        .requests
        .pending()
        .is_empty()));
    let got = &sides[2].requests.pending()[0];
    assert_eq!(
        (got.peer, got.nick.as_str(), got.message.as_str(), got.id),
        (a, "Anna", "We met at the pass", id)
    );
    assert!(run(&mut sides, 100_000, 600, |s| s[0].requests.sent()[0]
        .delivered));
    // It is only a request: C is no contact of A, A no contact of C, and nothing else is served.
    assert!(sides[2].trust.get(&a).is_none());
    let taken = sides[2].requests.take(&a).unwrap();
    assert_eq!(taken.message, "We met at the pass");
    assert!(sides[2].requests.pending().is_empty());
}

#[test]
fn a_request_waits_until_the_receiver_can_be_reached() {
    let mut sides = line();
    let c = sides[2].node.peer_id();
    sides[0].trust.trust_verified(c, Caps::MESSAGE).unwrap();
    sides[0].requests.send(c, "Hello", 0).unwrap();
    let b = sides[1].node.peer_id();
    sides[1].node.close_peer(sides[2].node.peer_id()).unwrap();
    assert!(!run(&mut sides, 0, 100, |s| !s[2]
        .requests
        .pending()
        .is_empty()));
    assert!(!sides[0].requests.sent()[0].delivered);
    // The request is saved and still waiting after a restart.
    let again = Requests::restore(&sides[0].requests.save()).unwrap();
    assert_eq!(again.sent().len(), 1);
    let _ = b;
}

#[test]
fn senders_are_limited_and_the_inbox_is_bounded() {
    let mut sides = line();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    sides[0].trust.trust_verified(c, Caps::MESSAGE).unwrap();
    // The receiver listens to one request per sender and hour; the newer replaces the older.
    sides[0].requests.send(c, "one", 0).unwrap();
    assert!(run(&mut sides, 0, 600, |s| !s[2]
        .requests
        .pending()
        .is_empty()));
    sides[0].requests.send(c, "two", 10).unwrap();
    assert!(run(&mut sides, 100_000, 600, |s| s[0]
        .requests
        .sent()
        .iter()
        .all(|r| r.delivered)));
    assert_eq!(sides[2].requests.pending().len(), 1);
    assert_eq!(sides[2].requests.pending()[0].message, "one");
    // After a decline the sender is not heard for a day; the memory survives a restart.
    assert!(sides[2].requests.decline(&a, 20));
    let restored = Requests::restore(&sides[2].requests.save()).unwrap();
    assert!(restored.declined.contains_key(&a));
    // Bad input is refused.
    assert_eq!(
        sides[0].requests.send(c, " ", 0),
        Err(RequestError::InvalidMessage)
    );
    assert_eq!(
        sides[0].requests.send(c, &"x".repeat(MAX_MESSAGE + 1), 0),
        Err(RequestError::InvalidMessage)
    );
    for i in 0..MAX_OUTBOX {
        let _ = sides[0].requests.send(c, "more", 100 + i as u64);
    }
    assert_eq!(
        sides[0].requests.send(c, "too many", 200),
        Err(RequestError::OutboxFull)
    );
    let mut bytes = Requests::new().save();
    bytes.push(0);
    assert!(Requests::restore(&bytes).is_err());
    assert!(Requests::restore(&bytes[..5]).is_err());
}

#[test]
fn a_secret_nobody_asked_for_is_refused_and_a_held_secret_is_kept() {
    let mut sides = triangle();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    // C sends a secret to A without a request of A: refused, nothing is stored.
    sides[2].trust.trust_verified(a, Caps::MESSAGE).unwrap();
    sides[2]
        .requests
        .grant(&mut sides[2].node, a, [7; 8], 0)
        .unwrap();
    assert!(sides[2].node.has_psk(a));
    run(&mut sides, 0, 300, |_| false);
    assert!(!sides[0].node.has_psk(c));
    // A asked C but already holds another secret for C: it stays, the answer is a conflict, and
    // C ends its duty but keeps the secret (removing it would free protected services).
    sides[0].node.set_psk(c, [1; 32]);
    let id = sides[0].requests.send(c, "hello", 100_000).unwrap();
    sides[2].node.remove_psk(a);
    sides[2].requests.owed.clear();
    sides[2]
        .requests
        .grant(&mut sides[2].node, a, id, 100_000)
        .unwrap();
    assert!(sides[2].node.has_psk(a));
    run(&mut sides, 100_000, 300, |s| s[2].requests.owed.is_empty());
    assert_eq!(sides[0].node.psk_state(), vec![(c, [1; 32])]);
    assert!(sides[2].node.has_psk(a) && sides[2].requests.owed.is_empty());
    // The state keeps the debt, and an old state file without it still reads.
    let saved = sides[2].requests.save();
    assert!(Requests::restore(&saved).is_ok());
    let mut old = b"IMRQ".to_vec();
    old.push(1);
    old.extend_from_slice(&[0; 6]);
    assert!(Requests::restore(&old).unwrap().owed.is_empty());
}

/// A secret is confirmed only once the receiver saved it: before, the sender keeps its duty.
#[test]
fn a_secret_is_confirmed_only_after_it_is_saved() {
    let mut sides = triangle();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    sides[2].trust.trust_verified(a, Caps::MESSAGE).unwrap();
    sides[0].trust.trust_verified(c, Caps::MESSAGE).unwrap();
    let id = sides[0].requests.send(c, "hello", 0).unwrap();
    sides[2]
        .requests
        .grant(&mut sides[2].node, a, id, 0)
        .unwrap();
    assert!(run(&mut sides, 0, 400, |s| s[0].node.has_psk(c)));
    run(&mut sides, 40_000, 100, |_| false);
    assert!(
        sides[2].requests.owed.iter().any(|o| o.peer == a),
        "not confirmed before saved"
    );
    let [a_side, ..] = &mut sides;
    a_side.requests.confirm_saved(&mut a_side.node);
    assert!(run(&mut sides, 50_000, 400, |s| s[2]
        .requests
        .owed
        .is_empty()));
}

/// A secret made for one request is never replaced on the wire by a later, personal one.
#[test]
fn manual_pairing_cancels_a_pending_secret() {
    let mut sides = line();
    let a = sides[0].node.peer_id();
    sides[2].trust.trust_verified(a, Caps::MESSAGE).unwrap();
    sides[2]
        .requests
        .grant(&mut sides[2].node, a, [5; 8], 0)
        .unwrap();
    assert_eq!(sides[2].requests.owed.len(), 1);
    // The secret is replaced by hand, in person, before the answer came.
    sides[2].node.set_psk(a, [9; 32]);
    run(&mut sides, 0, 200, |_| false);
    assert!(sides[2].requests.owed.is_empty());
    assert!(!sides[0].node.has_psk(sides[2].node.peer_id()));
    // A removed secret ends the duty as well.
    sides[2].node.remove_psk(a);
    sides[2]
        .requests
        .grant(&mut sides[2].node, a, [6; 8], 100_000)
        .unwrap();
    sides[2].node.remove_psk(a);
    run(&mut sides, 100_000, 5, |_| false);
    assert!(sides[2].requests.owed.is_empty());
}

/// Both sides asked each other at the same time: one secret is made, by the smaller identity.
#[test]
fn simultaneous_requests_make_one_secret() {
    let mut sides = triangle();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    sides[0].trust.trust_verified(c, Caps::MESSAGE).unwrap();
    sides[2].trust.trust_verified(a, Caps::MESSAGE).unwrap();
    sides[0].requests.send(c, "from a", 0).unwrap();
    sides[2].requests.send(a, "from c", 0).unwrap();
    let both = |s: &[Side; 3]| s[0].node.has_psk(c) && s[2].node.has_psk(a);
    for _ in 0..12 {
        run(&mut sides, 0, 300, both);
        for side in &mut sides {
            side.requests.confirm_saved(&mut side.node);
        }
    }
    assert!(both(&sides));
    assert_eq!(
        sides[0].node.psk_state()[0].1,
        sides[2].node.psk_state()[0].1
    );
}

/// Owed secrets, inbound channels and malformed records stay inside their bounds.
#[test]
fn the_request_service_stays_inside_its_limits() {
    let mut node = Node::new(key(1), Config::default()).unwrap();
    let mut requests = Requests::new();
    for seed in 10..(10 + 20) {
        let peer = key(seed).peer_id().unwrap();
        let _ = requests.grant(&mut node, peer, [seed; 8], 0);
    }
    assert_eq!(requests.owed.len(), MAX_OUTBOX);
    assert!(matches!(
        requests.grant(&mut node, key(99).peer_id().unwrap(), [1; 8], 0),
        Err(RequestError::OutboxFull)
    ));
    for garbage in [
        &[][..],
        &[1][..],
        &[1, 3][..],
        &[1, 3, 0, 0][..],
        &[1, 4, 9][..],
        &[9; 200][..],
    ] {
        assert!(decode(garbage).is_none());
        assert!(decode_grant(garbage).is_none());
        assert!(decode_conflict(garbage).is_none());
    }
    for damaged in [&b"IMRQ"[..], &b"IMRQ\x03\xff\xff"[..], &b"XXXX\x03"[..]] {
        assert!(Requests::restore(damaged).is_err());
    }
    assert!(Requests::restore(&requests.save()).is_ok());
}

/// The receiver stopped before the secret was saved: the sender, never confirmed, sends the same
/// secret again and the restarted receiver takes it in.
#[test]
fn a_secret_not_saved_before_a_restart_is_sent_again() {
    let mut sides = triangle();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    sides[2].trust.trust_verified(a, Caps::MESSAGE).unwrap();
    sides[0].trust.trust_verified(c, Caps::MESSAGE).unwrap();
    let id = sides[0].requests.send(c, "hello", 0).unwrap();
    let kept = sides[0].requests.save();
    sides[2]
        .requests
        .grant(&mut sides[2].node, a, id, 0)
        .unwrap();
    assert!(run(&mut sides, 0, 400, |s| s[0].node.has_psk(c)));
    // A is gone before it saved anything and comes back with its old state.
    let node = Node::new(key(1), Config::default()).unwrap();
    sides[0] = Side {
        node,
        requests: Requests::restore(&kept).unwrap(),
        trust: {
            let mut trust = TrustStore::new(a);
            trust.trust_verified(c, Caps::MESSAGE).unwrap();
            trust
        },
    };
    let [a_side, _, c_side] = &mut sides;
    let _ = c_side.node.close_peer(a);
    join(&mut a_side.node, &mut c_side.node);
    assert!(!sides[0].node.has_psk(c));
    assert!(sides[2].requests.owed.iter().any(|o| o.peer == a));
    assert!(run(&mut sides, 200_000, 400, |s| s[0].node.has_psk(c)));
    let [a_side, ..] = &mut sides;
    a_side.requests.confirm_saved(&mut a_side.node);
    assert!(run(&mut sides, 500_000, 400, |s| s[2]
        .requests
        .owed
        .is_empty()));
}

/// Ignoring a sender holds for 24 hours, survives a restart and touches nobody else.
#[test]
fn an_ignored_sender_is_not_heard_for_a_day_and_nobody_else_is_affected() {
    let mut sides = triangle();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    let other = key(9).peer_id().unwrap();
    assert!(!sides[2].requests.decline(&a, 1_000));
    let mut restored = Requests::restore(&sides[2].requests.save()).unwrap();
    assert!(restored.declined.contains_key(&a) && !restored.declined.contains_key(&other));
    let [_, _, c_side] = &mut sides;
    let day = 24 * 3_600_000;
    restored.poll(&mut c_side.node, &c_side.trust, &[], 1_000 + day - 1);
    assert!(restored.declined.contains_key(&a));
    restored.poll(&mut c_side.node, &c_side.trust, &[], 1_000 + day);
    assert!(!restored.declined.contains_key(&a));
    // While ignored, a request of that sender is acknowledged and dropped, not shown.
    sides[2].requests.decline(&a, 0);
    sides[0].requests.send(c, "hello", 0).unwrap();
    run(&mut sides, 0, 300, |s| {
        s[0].requests.sent().iter().all(|r| r.delivered)
    });
    assert!(sides[2].requests.pending().is_empty());
}

/// A clock that jumped back (a device without a time source) does not make a request, a decline
/// or a retry last for as long as the jump.
#[test]
fn a_clock_that_went_back_does_not_keep_old_times_alive() {
    let mut sides = triangle();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    let year = 365 * 24 * 3_600_000u64;
    // everything was noted in the year 2 ...
    let future = 2 * year;
    sides[2].requests.decline(&a, future);
    sides[0].requests.send(c, "hello", future).unwrap();
    // ... and the clock now says the year 0
    let now = 1_000;
    let [side_a, _, side_c] = &mut sides;
    side_c
        .requests
        .poll(&mut side_c.node, &side_c.trust, &[], now);
    side_a
        .requests
        .poll(&mut side_a.node, &side_a.trust, &[], now);
    assert_eq!(side_c.requests.declined[&a], now);
    assert_eq!(side_a.requests.sent()[0].time_ms, now);
    // so the ignore ends a day from now, not a year from the old time
    side_c
        .requests
        .poll(&mut side_c.node, &side_c.trust, &[], now + 24 * 3_600_000);
    assert!(!side_c.requests.declined.contains_key(&a));
}
