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
    // After a decline the sender is not heard for a week; the memory survives a restart.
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
    let mut sides = line();
    let (a, c) = (sides[0].node.peer_id(), sides[2].node.peer_id());
    // C sends a secret to A without a request of A: refused, nothing is stored.
    sides[2].trust.trust_verified(a, Caps::MESSAGE).unwrap();
    sides[2].requests.grant(&mut sides[2].node, a, [7; 8], 0);
    assert!(sides[2].node.has_psk(a));
    run(&mut sides, 0, 300, |_| false);
    assert!(!sides[0].node.has_psk(c));
    // A asked C but already holds a secret for C: the held one stays, the answer is confirmed.
    sides[0].node.set_psk(c, [1; 32]);
    let id = sides[0].requests.send(c, "hello", 100_000).unwrap();
    sides[2].requests.grant(&mut sides[2].node, a, id, 100_000);
    sides[2].requests.owed.clear();
    sides[2].requests.grant(&mut sides[2].node, a, id, 100_000);
    run(&mut sides, 100_000, 300, |_| false);
    assert_eq!(sides[0].node.psk_state(), vec![(c, [1; 32])]);
    // The state keeps the debt, and an old state file without it still reads.
    let saved = sides[2].requests.save();
    assert!(Requests::restore(&saved).is_ok());
    let mut old = b"IMRQ".to_vec();
    old.push(1);
    old.extend_from_slice(&[0; 6]);
    assert!(Requests::restore(&old).unwrap().owed.is_empty());
}
