//! Choosing a gateway and keeping one (applications/gateway section 2, architecture/principles principle 6).
//!
//! The client picks by its own rules: gateways its trust store authorizes
//! come first, then the nearest that the network announces. It uses a
//! directly connected gateway as it is and opens an end-to-end session to a
//! routed one. A gateway that fails is not used again before a back-off that
//! doubles with every failure, and never silently: the failure is counted.

use crate::{socks::Proxy, Event, Node};
use im_core::{identity::PeerId, trust::TrustStore};
use im_route::wire::DestId;
use std::collections::HashMap;

const SESSION_WAIT_MS: u64 = 20_000;
const FIRST_BACKOFF_MS: u64 = 5_000;
const MAX_BACKOFF_MS: u64 = 300_000;
const MAX_REMEMBERED: usize = 64;
/// Faults of the current gateway in a row before it is dropped.
const FAULT_LIMIT: u64 = 3;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub selections: u64,
    pub failovers: u64,
    pub session_failures: u64,
}

pub struct Client {
    current: Option<(PeerId, DestId)>,
    /// A session being opened, and when to give up on it.
    pending: Option<(DestId, u64)>,
    /// Earliest next use and failures so far, per gateway destination.
    backoff: HashMap<DestId, (u64, u32)>,
    faults: u64,
    stats: Stats,
}

impl Default for Client {
    fn default() -> Self {
        Self::new()
    }
}

impl Client {
    pub fn new() -> Self {
        Self {
            current: None,
            pending: None,
            backoff: HashMap::new(),
            faults: 0,
            stats: Stats::default(),
        }
    }

    pub fn current(&self) -> Option<PeerId> {
        self.current.map(|(peer, _)| peer)
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    /// Whether `dest` may be used at `now_ms`.
    pub fn usable(&self, dest: &DestId, now_ms: u64) -> bool {
        self.backoff
            .get(dest)
            .is_none_or(|(next, _)| now_ms >= *next)
    }

    fn fail(&mut self, dest: DestId, now_ms: u64) {
        let failures = self.backoff.get(&dest).map_or(0, |(_, n)| *n) + 1;
        let wait = FIRST_BACKOFF_MS
            .saturating_mul(1 << (failures - 1).min(6))
            .min(MAX_BACKOFF_MS);
        if self.backoff.len() >= MAX_REMEMBERED && !self.backoff.contains_key(&dest) {
            self.backoff.clear();
        }
        self.backoff
            .insert(dest, (now_ms.saturating_add(wait), failures));
    }

    /// Reports tunnels that ended without an answer from the current
    /// gateway. After a few in a row the gateway is dropped and its session
    /// closed.
    pub fn report_faults(&mut self, node: &mut Node, faults: u64, now_ms: u64) {
        if self.current.is_none() {
            return;
        }
        self.faults += faults;
        if self.faults >= FAULT_LIMIT {
            self.drop_current(node, now_ms);
        }
    }

    /// A tunnel worked: the gateway is fine, clear its fault count and history.
    pub fn report_success(&mut self) {
        self.faults = 0;
        if let Some((_, dest)) = self.current {
            self.backoff.remove(&dest);
        }
    }

    fn drop_current(&mut self, node: &mut Node, now_ms: u64) {
        if let Some((peer, dest)) = self.current.take() {
            self.fail(dest, now_ms);
            self.stats.failovers += 1;
            // A routed session is ours to close; a direct link is not.
            if node.is_routed(peer) {
                let _ = node.close_peer(peer);
            }
        }
        self.faults = 0;
    }

    /// Advances the selection. `now_ms` is a monotonic clock in milliseconds
    /// and the same one the trust store is judged at.
    pub fn poll<const N: usize>(
        &mut self,
        node: &mut Node,
        events: &[Event],
        store: &TrustStore<N>,
        now_ms: u64,
    ) {
        for event in events {
            match event {
                Event::PeerClosed(peer) if self.current() == Some(*peer) => {
                    self.drop_current(node, now_ms);
                }
                Event::Connected(peer) => {
                    if let Some((dest, _)) = self.pending {
                        if DestId::of(peer) == dest {
                            self.pending = None;
                            self.current = Some((*peer, dest));
                            self.stats.selections += 1;
                        }
                    }
                }
                Event::RoutedFailed(dest)
                    if self.pending.is_some_and(|(pending, _)| pending == *dest) =>
                {
                    self.pending = None;
                    self.stats.session_failures += 1;
                    self.fail(*dest, now_ms);
                }
                _ => {}
            }
        }
        if let Some((dest, deadline)) = self.pending {
            if now_ms >= deadline {
                self.pending = None;
                self.stats.session_failures += 1;
                self.fail(dest, now_ms);
            }
        }
        if self.current.is_some() || self.pending.is_some() {
            return;
        }
        // Trusted gateways first, then whatever the network announces.
        let mut candidates: Vec<DestId> = node
            .trusted_gateways(store, now_ms)
            .into_iter()
            .map(|(_, dest, _)| dest)
            .collect();
        for (dest, _) in node.announced_gateways() {
            if !candidates.contains(&dest) {
                candidates.push(dest);
            }
        }
        for dest in candidates {
            if !self.usable(&dest, now_ms) {
                continue;
            }
            if let Some(peer) = node.peer_for(&dest) {
                self.current = Some((peer, dest));
                self.stats.selections += 1;
                return;
            }
            if node.connect_routed(dest, None).is_ok() {
                self.pending = Some((dest, now_ms + SESSION_WAIT_MS));
                return;
            }
            // No route for now, or no room: this candidate is skipped, not blamed.
        }
    }

    /// One call for the usual wiring: selection, fault accounting and the
    /// proxy's gateway.
    pub fn drive<const N: usize>(
        &mut self,
        node: &mut Node,
        events: &[Event],
        store: &TrustStore<N>,
        now_ms: u64,
        proxy: &mut Proxy,
        faults_seen: &mut u64,
    ) {
        let total = proxy.stats().gateway_faults;
        self.report_faults(node, total.saturating_sub(*faults_seen), now_ms);
        *faults_seen = total;
        self.poll(node, events, store, now_ms);
        proxy.set_gateway(self.current());
    }
}

#[cfg(test)]
mod tests;
