use super::*;
use crate::gateway::tests::{join, key};
use crate::{Config as NodeConfig, RouterConfig};
use im_core::trust::{Caps, TrustStore};
use std::time::Duration;

const TICK: Duration = Duration::from_millis(3);

fn fast(gateway: bool) -> RouterConfig {
    RouterConfig {
        announce_interval_ms: 500,
        lifetime_s: 10,
        forward_jitter_ms: 20,
        gateway,
        ..RouterConfig::host()
    }
}

/// A client `a` and a relay `b` with two gateways `c` and `d` behind it.
struct Net {
    nodes: Vec<Node>,
    events: Vec<Vec<Event>>,
}

impl Net {
    fn new() -> Self {
        let mut nodes: Vec<Node> = (1..=4)
            .map(|i| Node::new(key(i), NodeConfig::default()).unwrap())
            .collect();
        for (from, to) in [(0, 1), (1, 2), (1, 3)] {
            let (low, high) = nodes.split_at_mut(to);
            join(&mut low[from], &mut high[0]);
        }
        for (i, node) in nodes.iter_mut().enumerate() {
            node.enable_routing(fast(i >= 2)).unwrap();
            if i >= 2 {
                node.accept_routed(|_| true);
            }
        }
        let events = vec![Vec::new(); 4];
        Self { nodes, events }
    }

    fn run(&mut self, client: &mut Client, store: &TrustStore<8>, now: &mut u64, steps: usize) {
        for _ in 0..steps {
            *now += 5;
            for (i, node) in self.nodes.iter_mut().enumerate() {
                let events = node.poll(TICK);
                if i == 0 {
                    client.poll(node, &events, store, *now);
                }
                self.events[i].extend(events);
            }
        }
    }

    fn until(
        &mut self,
        client: &mut Client,
        store: &TrustStore<8>,
        now: &mut u64,
        mut done: impl FnMut(&Client, &Net) -> bool,
    ) -> bool {
        for _ in 0..1500 {
            if done(client, self) {
                return true;
            }
            self.run(client, store, now, 1);
        }
        done(client, self)
    }
}

#[test]
fn an_announced_gateway_is_found_and_a_session_is_opened() {
    let mut net = Net::new();
    let store = TrustStore::<8>::new(net.nodes[0].peer_id());
    let mut client = Client::new();
    let mut now = 0;
    let gateways = [net.nodes[2].peer_id(), net.nodes[3].peer_id()];
    assert!(net.until(&mut client, &store, &mut now, |c, _| c.current().is_some()));
    assert!(gateways.contains(&client.current().unwrap()));
    assert_eq!(client.stats().selections, 1);
    // A relay is no gateway, and the client never selects it.
    assert_ne!(client.current(), Some(net.nodes[1].peer_id()));
}

#[test]
fn a_trusted_gateway_is_preferred_over_the_nearest_announced_one() {
    let mut net = Net::new();
    let mut store = TrustStore::<8>::new(net.nodes[0].peer_id());
    let (c, d) = (net.nodes[2].peer_id(), net.nodes[3].peer_id());
    store
        .trust_verified(d, Caps::MESSAGE.union(Caps::GATEWAY))
        .unwrap();
    let mut client = Client::new();
    let mut now = 0;
    // The trusted gateway counts once a route to it exists.
    let dests = [net.nodes[2].dest_id(), net.nodes[3].dest_id()];
    for _ in 0..1500 {
        for node in net.nodes.iter_mut() {
            node.poll(TICK);
        }
        if dests.iter().all(|d| net.nodes[0].has_route(d)) {
            break;
        }
    }
    assert!(dests.iter().all(|d| net.nodes[0].has_route(d)));
    assert!(net.until(&mut client, &store, &mut now, |c, _| c.current().is_some()));
    assert_eq!(client.current(), Some(d));
    assert_ne!(client.current(), Some(c));
}

#[test]
fn a_failing_gateway_is_replaced_and_backed_off() {
    let mut net = Net::new();
    let store = TrustStore::<8>::new(net.nodes[0].peer_id());
    let mut client = Client::new();
    let mut now = 0;
    assert!(net.until(&mut client, &store, &mut now, |c, _| c.current().is_some()));
    let first = client.current().unwrap();
    let first_dest = DestId::of(&first);
    // The proxy reports tunnels that ended without an answer.
    client.report_faults(&mut net.nodes[0], 3, now);
    assert_eq!(client.current(), None);
    assert_eq!(client.stats().failovers, 1);
    assert!(!client.usable(&first_dest, now));
    assert!(net.until(&mut client, &store, &mut now, |c, _| c.current().is_some()));
    assert_ne!(client.current(), Some(first));
    assert_eq!(client.stats().selections, 2);
    // Back-off ends, and doubles with every failure.
    assert!(client.usable(&first_dest, now + FIRST_BACKOFF_MS));
    client.fail(first_dest, now);
    assert!(!client.usable(&first_dest, now + FIRST_BACKOFF_MS));
    assert!(client.usable(&first_dest, now + 2 * FIRST_BACKOFF_MS));
}

#[test]
fn single_faults_are_tolerated_and_success_clears_them() {
    let mut net = Net::new();
    let store = TrustStore::<8>::new(net.nodes[0].peer_id());
    let mut client = Client::new();
    let mut now = 0;
    assert!(net.until(&mut client, &store, &mut now, |c, _| c.current().is_some()));
    let chosen = client.current();
    client.report_faults(&mut net.nodes[0], 2, now);
    client.report_success();
    client.report_faults(&mut net.nodes[0], 2, now);
    assert_eq!(client.current(), chosen);
    assert_eq!(client.stats().failovers, 0);
}

#[test]
fn the_back_off_is_capped_and_its_memory_is_bounded() {
    let mut client = Client::new();
    let dest = DestId::of(&key(9).peer_id().unwrap());
    for _ in 0..40 {
        client.fail(dest, 0);
    }
    assert!(client.usable(&dest, MAX_BACKOFF_MS));
    for i in 0..200u8 {
        client.fail(DestId::of(&key(i).peer_id().unwrap()), 0);
    }
    assert!(client.backoff.len() <= MAX_REMEMBERED);
}

#[test]
fn a_session_that_never_opens_is_given_up_on() {
    // The announced gateway cannot be reached: the only routed session is
    // never accepted because the gateway does not accept routed sessions.
    let mut net = Net::new();
    for node in net.nodes.iter_mut().skip(2) {
        node.refuse_routed();
    }
    let store = TrustStore::<8>::new(net.nodes[0].peer_id());
    let mut client = Client::new();
    let mut now = 0;
    assert!(net.until(&mut client, &store, &mut now, |c, _| c.pending.is_some()));
    now += SESSION_WAIT_MS + 1;
    net.run(&mut client, &store, &mut now, 1);
    assert!(client.stats().session_failures >= 1);
    assert_eq!(client.current(), None);
}

#[test]
fn losing_the_peer_ends_the_selection() {
    let mut net = Net::new();
    let store = TrustStore::<8>::new(net.nodes[0].peer_id());
    let mut client = Client::new();
    let mut now = 0;
    assert!(net.until(&mut client, &store, &mut now, |c, _| c.current().is_some()));
    let chosen = client.current().unwrap();
    client.poll(&mut net.nodes[0], &[Event::PeerClosed(chosen)], &store, now);
    assert_eq!(client.stats().failovers, 1);
    assert_ne!(client.current(), Some(chosen));
}
