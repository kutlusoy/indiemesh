//! Deterministic network simulator for the routing layer (routing/routing section 10).
//!
//! Routers run unchanged. The simulator moves frames between them over links
//! with delay, loss and a cost, advances time in fixed ticks and records
//! forwarding loops: a data frame must never leave the same router twice.

use crate::{
    router::{Output, Router, RouterConfig},
    table::NeighbourId,
    wire::{self, DestId, Frame},
};
use alloc::{collections::BTreeMap, vec::Vec};
use im_core::identity::IdentityKey;

pub const TICK_MS: u64 = 10;

#[derive(Clone, Copy, Debug)]
pub struct LinkSpec {
    pub a: usize,
    pub b: usize,
    pub cost: u16,
    pub mtu: u16,
    pub delay_ms: u64,
    pub loss_permille: u64,
}

impl LinkSpec {
    pub fn new(a: usize, b: usize) -> Self {
        Self {
            a,
            b,
            cost: 100,
            mtu: 1200,
            delay_ms: 20,
            loss_permille: 0,
        }
    }
}

struct Link {
    spec: LinkSpec,
    ids: Option<(NeighbourId, NeighbourId)>,
}

struct Flight {
    at: u64,
    to: usize,
    from: NeighbourId,
    frame: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Delivery {
    pub to: usize,
    pub source: DestId,
    pub payload: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Traffic {
    pub announcements: u64,
    pub data: u64,
    pub errors: u64,
    pub lost: u64,
}

pub struct Sim {
    pub routers: Vec<Router>,
    pub(crate) keys: Vec<IdentityKey>,
    links: Vec<Link>,
    inflight: Vec<Flight>,
    pub now: u64,
    rng: u64,
    pub delivered: Vec<Delivery>,
    visits: BTreeMap<u64, Vec<usize>>,
    pub loops: usize,
    pub traffic: Traffic,
    pub budget_per_tick: usize,
    pub max_queue_seen: usize,
    /// Nodes that accept data frames for others and silently drop them.
    pub black_holes: alloc::collections::BTreeSet<usize>,
    /// Nodes that rewrite the metric of every announcement they send to 1.
    pub liars: alloc::collections::BTreeSet<usize>,
    pub swallowed: u64,
    /// Topic messages delivered to subscribers: (node, payload).
    pub heard: Vec<(usize, Vec<u8>)>,
}

impl Sim {
    pub fn new(nodes: usize, config: RouterConfig, seed: u64) -> Self {
        let keys: Vec<IdentityKey> = (0..nodes)
            .map(|i| {
                let mut key_seed = [0u8; 32];
                key_seed[..8].copy_from_slice(&(i as u64 + 1).to_be_bytes());
                key_seed[8..16].copy_from_slice(&seed.to_be_bytes());
                IdentityKey::from_seed(&key_seed).unwrap()
            })
            .collect();
        let routers = keys
            .iter()
            .enumerate()
            .map(|(i, key)| {
                Router::new(key, 0, config, seed ^ (i as u64 * 0x9E37_79B9) ^ 1, 0).unwrap()
            })
            .collect();
        Self {
            routers,
            keys,
            links: Vec::new(),
            inflight: Vec::new(),
            now: 0,
            rng: seed | 1,
            delivered: Vec::new(),
            visits: BTreeMap::new(),
            loops: 0,
            traffic: Traffic::default(),
            budget_per_tick: 4,
            max_queue_seen: 0,
            black_holes: alloc::collections::BTreeSet::new(),
            liars: alloc::collections::BTreeSet::new(),
            swallowed: 0,
            heard: Vec::new(),
        }
    }

    fn random(&mut self, below: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        self.rng % below.max(1)
    }

    /// Adds a link and brings it up; returns its index.
    pub fn link(&mut self, spec: LinkSpec) -> usize {
        self.links.push(Link { spec, ids: None });
        let index = self.links.len() - 1;
        self.up(index);
        index
    }

    pub fn up(&mut self, index: usize) {
        if self.links[index].ids.is_some() {
            return;
        }
        let spec = self.links[index].spec;
        let a = self.routers[spec.a].add_neighbour(spec.cost, spec.mtu, self.now);
        let b = self.routers[spec.b].add_neighbour(spec.cost, spec.mtu, self.now);
        if let (Some(a), Some(b)) = (a, b) {
            self.links[index].ids = Some((a, b));
        }
    }

    pub fn down(&mut self, index: usize) {
        if let Some((a, b)) = self.links[index].ids.take() {
            let spec = self.links[index].spec;
            self.routers[spec.a].remove_neighbour(a);
            self.routers[spec.b].remove_neighbour(b);
        }
    }

    /// Takes a node off the network by cutting all its links.
    pub fn kill(&mut self, node: usize) {
        for i in 0..self.links.len() {
            let spec = self.links[i].spec;
            if spec.a == node || spec.b == node {
                self.down(i);
            }
        }
    }

    pub fn revive(&mut self, node: usize) {
        for i in 0..self.links.len() {
            let spec = self.links[i].spec;
            if spec.a == node || spec.b == node {
                self.up(i);
            }
        }
    }

    fn peer_of(&self, from: usize, id: NeighbourId) -> Option<(usize, NeighbourId, LinkSpec)> {
        self.links.iter().find_map(|l| {
            let (a, b) = l.ids?;
            if l.spec.a == from && a == id {
                Some((l.spec.b, b, l.spec))
            } else if l.spec.b == from && b == id {
                Some((l.spec.a, a, l.spec))
            } else {
                None
            }
        })
    }

    fn collect(&mut self, node: usize) {
        while let Some(output) = self.routers[node].take_output() {
            match output {
                Output::Deliver {
                    source, payload, ..
                } => self.delivered.push(Delivery {
                    to: node,
                    source,
                    payload,
                }),
                Output::Topic { message } => self.heard.push((node, message.payload().to_vec())),
                Output::Send { to, frame } => {
                    let Some((peer, from, spec)) = self.peer_of(node, to) else {
                        continue;
                    };
                    let mut frame = frame;
                    if self.liars.contains(&node) {
                        if let Ok(Frame::Announce {
                            hop_limit,
                            mut announcement,
                        }) = wire::decode(&frame)
                        {
                            announcement.metric = 1;
                            frame = wire::encode_announce(hop_limit, &announcement);
                        }
                    }
                    if self.black_holes.contains(&node) {
                        if let Ok(Frame::Data { source, .. }) = wire::decode(&frame) {
                            if source != self.routers[node].id() {
                                self.swallowed += 1;
                                continue;
                            }
                        }
                    }
                    match wire::decode(&frame) {
                        Ok(Frame::Announce { .. }) => self.traffic.announcements += 1,
                        Ok(Frame::Error { .. }) => self.traffic.errors += 1,
                        Ok(Frame::Services { .. } | Frame::Topic { .. }) => {}
                        Ok(Frame::Data { payload, .. }) => {
                            self.traffic.data += 1;
                            if payload.len() >= 8 {
                                let mut id = [0; 8];
                                id.copy_from_slice(&payload[..8]);
                                let visited =
                                    self.visits.entry(u64::from_be_bytes(id)).or_default();
                                if visited.contains(&node) {
                                    self.loops += 1;
                                }
                                visited.push(node);
                            }
                        }
                        Err(_) => {}
                    }
                    if self.random(1000) < spec.loss_permille {
                        self.traffic.lost += 1;
                        continue;
                    }
                    self.inflight.push(Flight {
                        at: self.now + spec.delay_ms,
                        to: peer,
                        from,
                        frame,
                    });
                }
            }
        }
    }

    pub fn step(&mut self) {
        for node in 0..self.routers.len() {
            self.routers[node].poll(&self.keys[node], self.now, self.budget_per_tick);
            self.max_queue_seen = self.max_queue_seen.max(self.routers[node].queued());
            self.collect(node);
        }
        let now = self.now;
        let (due, later): (Vec<_>, Vec<_>) = self.inflight.drain(..).partition(|f| f.at <= now);
        self.inflight = later;
        for flight in due {
            self.routers[flight.to].receive(flight.from, &flight.frame, now);
            self.collect(flight.to);
        }
        self.now += TICK_MS;
    }

    pub fn run(&mut self, ms: u64) {
        let end = self.now + ms;
        while self.now < end {
            self.step();
        }
    }

    /// Publishes `payload` on `topic` from `node`.
    pub fn publish(&mut self, node: usize, topic: [u8; 16], payload: &[u8]) -> bool {
        self.routers[node]
            .publish(&self.keys[node], topic, payload)
            .is_ok()
    }

    /// How many times `node` heard exactly `payload`.
    pub fn heard_count(&self, node: usize, payload: &[u8]) -> usize {
        self.heard
            .iter()
            .filter(|(n, p)| *n == node && p == payload)
            .count()
    }

    pub fn id(&self, node: usize) -> DestId {
        self.routers[node].id()
    }

    /// Sends a data frame whose payload starts with `tag`.
    pub fn send(&mut self, from: usize, to: usize, tag: u64, extra: usize) -> bool {
        let mut payload = tag.to_be_bytes().to_vec();
        payload.resize(8 + extra, 0xA5);
        let dest = self.id(to);
        self.routers[from]
            .send_data(&dest, &payload, self.now)
            .is_ok()
    }

    pub fn received(&self, to: usize, tag: u64) -> usize {
        self.delivered
            .iter()
            .filter(|d| d.to == to && d.payload.len() >= 8 && d.payload[..8] == tag.to_be_bytes())
            .count()
    }

    /// Router indices on the route of a frame, in order.
    pub fn path(&self, tag: u64) -> Vec<usize> {
        self.visits.get(&tag).cloned().unwrap_or_default()
    }

    /// Breadth-first hop distances over links that are up.
    pub fn distances(&self, from: usize) -> Vec<Option<u32>> {
        let mut dist = alloc::vec![None; self.routers.len()];
        dist[from] = Some(0);
        let mut queue = alloc::collections::VecDeque::from([from]);
        while let Some(n) = queue.pop_front() {
            for l in self.links.iter().filter(|l| l.ids.is_some()) {
                let other = if l.spec.a == n {
                    l.spec.b
                } else if l.spec.b == n {
                    l.spec.a
                } else {
                    continue;
                };
                if dist[other].is_none() {
                    dist[other] = Some(dist[n].unwrap() + 1);
                    queue.push_back(other);
                }
            }
        }
        dist
    }

    pub fn line(nodes: usize, config: RouterConfig, seed: u64) -> Self {
        let mut sim = Self::new(nodes, config, seed);
        for i in 1..nodes {
            sim.link(LinkSpec::new(i - 1, i));
        }
        sim
    }

    pub fn grid(width: usize, height: usize, config: RouterConfig, seed: u64) -> Self {
        let mut sim = Self::new(width * height, config, seed);
        for y in 0..height {
            for x in 0..width {
                let n = y * width + x;
                if x + 1 < width {
                    sim.link(LinkSpec::new(n, n + 1));
                }
                if y + 1 < height {
                    sim.link(LinkSpec::new(n, n + width));
                }
            }
        }
        sim
    }

    /// Random geometric graph, joined into one component by a chain through
    /// the nodes in index order where needed.
    pub fn random_graph(nodes: usize, degree: usize, config: RouterConfig, seed: u64) -> Self {
        let mut sim = Self::new(nodes, config, seed);
        let mut have = alloc::collections::BTreeSet::new();
        for a in 1..nodes {
            let b = sim.random(a as u64) as usize;
            have.insert((b, a));
        }
        for _ in 0..nodes * degree / 2 {
            let a = sim.random(nodes as u64) as usize;
            let b = sim.random(nodes as u64) as usize;
            if a != b {
                have.insert((a.min(b), a.max(b)));
            }
        }
        for (a, b) in have {
            let mut spec = LinkSpec::new(a, b);
            spec.cost = 50 + sim.random(200) as u16;
            spec.delay_ms = 5 + sim.random(60);
            sim.link(spec);
        }
        sim
    }
}

#[cfg(test)]
mod tests;
