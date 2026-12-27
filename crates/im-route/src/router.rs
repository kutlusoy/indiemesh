//! The forwarding engine of IM-Routing: routing: announces the local identity, relays
//! announcements and data for neighbours and delivers frames addressed to
//! this node. It owns no sockets and no clock.

use crate::{
    directory::Directory,
    table::{self, NeighbourId, Reject, RouteTable},
    wire::{
        self, Announcement, DestId, Frame, ServiceRecord, DATA_HEADER_LEN, FLAG_FORWARDING,
        FLAG_GATEWAY, MAX_SERVICES, SERVICE_LEN, TOPIC_LEN,
    },
    TopicMessage,
};
use alloc::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet, VecDeque},
    vec::Vec,
};
use im_core::identity::{IdentityKey, PeerId};

#[derive(Clone, Copy, Debug)]
pub struct RouterConfig {
    /// Forward announcements and data for others. Off for endpoints.
    pub forwarding: bool,
    /// Announce the gateway capability. Off by default; the
    /// flag is a claim, clients decide whom to use.
    pub gateway: bool,
    pub announce_interval_ms: u64,
    pub lifetime_s: u16,
    /// Leading zero bits of work to mine into the own announcements, at most
    /// `wire::MAX_WORK_BITS`. Zero costs nothing and is enough on a network
    /// whose tables are not full (IM-Routing: routing).
    pub work_bits: u8,
    pub hop_limit: u8,
    /// Announcements are relayed after a random delay up to this long.
    pub forward_jitter_ms: u64,
    pub queue_per_neighbour: usize,
    pub queue_total: usize,
    /// Announcements whose signature is verified per second.
    pub verify_per_second: u32,
    pub error_interval_ms: u64,
    pub max_neighbours: usize,
    pub max_pending: usize,
    /// Service records kept (IM-Applications: programs); zero keeps none and forwards none.
    pub max_service_records: usize,
    /// Topic messages remembered for duplicate suppression.
    pub max_topic_seen: usize,
    /// Neighbours a topic message is passed on to (the others hear it from
    /// someone else); zero turns topic forwarding off.
    pub topic_fanout: usize,
    pub table: table::Config,
}

impl RouterConfig {
    pub fn host() -> Self {
        Self {
            forwarding: true,
            gateway: false,
            announce_interval_ms: 20_000,
            lifetime_s: 90,
            work_bits: 0,
            hop_limit: 32,
            forward_jitter_ms: 200,
            queue_per_neighbour: 64,
            queue_total: 256,
            verify_per_second: 200,
            error_interval_ms: 1_000,
            max_neighbours: 32,
            max_pending: 16_384,
            max_service_records: 512,
            max_topic_seen: 4_096,
            topic_fanout: 32,
            table: table::Config::host(),
        }
    }

    pub fn lite() -> Self {
        Self {
            queue_per_neighbour: 8,
            queue_total: 16,
            verify_per_second: 5,
            max_neighbours: 4,
            max_pending: 512,
            max_service_records: 32,
            max_topic_seen: 256,
            topic_fanout: 8,
            table: table::Config::lite(),
            ..Self::host()
        }
    }

    pub fn endpoint() -> Self {
        Self {
            forwarding: false,
            ..Self::lite()
        }
    }

    fn is_valid(&self) -> bool {
        self.announce_interval_ms > 0
            && self.lifetime_s > 0
            && u64::from(self.lifetime_s) * 1_000 > self.announce_interval_ms
            && self.hop_limit > 0
            && self.queue_per_neighbour > 0
            && self.queue_total > 0
            && self.verify_per_second > 0
            && self.max_neighbours > 0
            && self.max_pending > 0
            && self.work_bits <= crate::wire::MAX_WORK_BITS
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Output {
    /// A frame for the link to `to`.
    Send { to: NeighbourId, frame: Vec<u8> },
    /// A data frame addressed to this node. `source` is not authenticated
    /// by the routers on the way; `via` is the neighbour it arrived from.
    Deliver {
        source: DestId,
        via: NeighbourId,
        payload: Vec<u8>,
    },
    /// A verified message on a topic this node subscribed to (IM-Applications: programs).
    Topic { message: TopicMessage },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SendError {
    NoRoute,
    TooLarge,
    QueueFull,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Stats {
    pub announcements_accepted: u64,
    pub announcements_rejected: u64,
    pub signatures_verified: u64,
    pub bad_signatures: u64,
    pub over_verify_budget: u64,
    pub malformed: u64,
    pub forwarded: u64,
    pub delivered: u64,
    pub dropped_queue: u64,
    pub dropped_hop_limit: u64,
    pub dropped_no_route: u64,
    pub dropped_too_large: u64,
    pub errors_sent: u64,
    pub services_accepted: u64,
    pub services_rejected: u64,
    pub topics_accepted: u64,
    pub topics_duplicate: u64,
    pub topics_invalid: u64,
}

struct Neighbour {
    id: NeighbourId,
    cost: u16,
    mtu: u16,
    last_error: Option<u64>,
}

struct Queue {
    from: Option<NeighbourId>,
    frames: VecDeque<(NeighbourId, Vec<u8>)>,
}

/// The application's check of a message on a topic it subscribed to; it
/// decides whether the message is delivered and passed on.
pub type TopicCheck = Box<dyn FnMut(&TopicMessage) -> bool + Send>;

pub struct Router {
    peer: PeerId,
    id: DestId,
    config: RouterConfig,
    table: RouteTable,
    neighbours: Vec<Neighbour>,
    next_neighbour: u32,
    sequence: u32,
    own: Option<Announcement>,
    next_announce: u64,
    outbox: VecDeque<Output>,
    queues: Vec<Queue>,
    cursor: usize,
    pending: BTreeMap<(DestId, Option<NeighbourId>), u64>,
    directory: Directory,
    services: Vec<[u8; SERVICE_LEN]>,
    services_dirty: bool,
    service_sequence: u32,
    next_services: u64,
    topics: Vec<[u8; TOPIC_LEN]>,
    topic_check: Option<TopicCheck>,
    topic_seen: BTreeSet<[u8; 16]>,
    topic_order: VecDeque<[u8; 16]>,
    topic_sequence: u32,
    /// Milli-tokens of signature verification.
    credit: u64,
    credit_at: u64,
    rng: u64,
    stats: Stats,
}

impl Router {
    /// `sequence` must be larger than any sequence number this identity used
    /// before, also across restarts (IM-Routing: routing).
    pub fn new(
        identity: &IdentityKey,
        sequence: u32,
        config: RouterConfig,
        seed: u64,
        now: u64,
    ) -> Option<Self> {
        if !config.is_valid() {
            return None;
        }
        let peer = identity.peer_id().ok()?;
        Some(Self {
            id: DestId::of(&peer),
            peer,
            table: RouteTable::new(config.table)?,
            config,
            neighbours: Vec::new(),
            next_neighbour: 1,
            sequence,
            own: None,
            next_announce: now,
            outbox: VecDeque::new(),
            queues: Vec::new(),
            cursor: 0,
            pending: BTreeMap::new(),
            directory: Directory::new(config.max_service_records),
            services: Vec::new(),
            services_dirty: false,
            service_sequence: sequence,
            next_services: now,
            topics: Vec::new(),
            topic_check: None,
            topic_seen: BTreeSet::new(),
            topic_order: VecDeque::new(),
            topic_sequence: sequence,
            credit: u64::from(config.verify_per_second) * 1_000,
            credit_at: now,
            rng: seed | 1,
            stats: Stats::default(),
        })
    }

    pub fn id(&self) -> DestId {
        self.id
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn table(&self) -> &RouteTable {
        &self.table
    }

    pub fn table_mut(&mut self) -> &mut RouteTable {
        &mut self.table
    }

    /// The services this node offers (at most `MAX_SERVICES`, the rest is
    /// ignored). They are published in a signed record every few
    /// announcement intervals; an empty list withdraws them.
    pub fn set_services(&mut self, services: &[[u8; SERVICE_LEN]]) {
        let mut list: Vec<[u8; SERVICE_LEN]> = Vec::new();
        for service in services.iter().take(MAX_SERVICES) {
            if !list.contains(service) {
                list.push(*service);
            }
        }
        if list != self.services {
            self.services = list;
            self.services_dirty = true;
            self.next_services = 0;
        }
    }

    /// Topics this node wants to hear (IM-Applications: programs). Every node passes
    /// topic messages on, subscribed or not; only subscribed topics are
    /// delivered and checked.
    pub fn set_topics(&mut self, topics: &[[u8; TOPIC_LEN]]) {
        self.topics = topics.to_vec();
        self.topics.sort_unstable();
        self.topics.dedup();
    }

    pub fn topics(&self) -> &[[u8; TOPIC_LEN]] {
        &self.topics
    }

    /// Sets the check applied to messages of subscribed topics before they
    /// are delivered and passed on. Without one every verified message passes.
    pub fn set_topic_check(&mut self, check: Option<TopicCheck>) {
        self.topic_check = check;
    }

    /// The sequence number of the last announcement.
    pub fn sequence(&self) -> u32 {
        self.sequence
    }

    /// Lifts the sequence numbers to at least `floor`: a node that starts with a clock that went
    /// backwards must still number above what it used before (peers drop an old number).
    pub fn raise_sequence(&mut self, floor: u32) {
        self.sequence = self.sequence.max(floor);
        self.service_sequence = self.service_sequence.max(floor);
        self.topic_sequence = self.topic_sequence.max(floor);
    }

    /// Signs and sends a message to the neighbours. The own subscribers are
    /// not told: the publisher knows what it published.
    pub fn publish(
        &mut self,
        identity: &IdentityKey,
        topic: [u8; TOPIC_LEN],
        payload: &[u8],
    ) -> Result<(), SendError> {
        self.topic_sequence = self.topic_sequence.wrapping_add(1);
        let message = TopicMessage::sign(identity, topic, self.topic_sequence, payload)
            .map_err(|_| SendError::TooLarge)?;
        self.remember_topic(message.id());
        let frame = wire::encode_topic(self.config.hop_limit, &message);
        let targets: Vec<NeighbourId> = self
            .neighbours
            .iter()
            .filter(|n| frame.len() <= usize::from(n.mtu))
            .map(|n| n.id)
            .collect();
        if targets.is_empty() {
            return Err(SendError::NoRoute);
        }
        for to in targets {
            if !self.enqueue(None, to, frame.clone()) {
                return Err(SendError::QueueFull);
            }
        }
        Ok(())
    }

    pub fn topic_seen_len(&self) -> usize {
        self.topic_seen.len()
    }

    fn remember_topic(&mut self, id: [u8; 16]) {
        if self.config.max_topic_seen == 0 {
            return;
        }
        if self.topic_seen.insert(id) {
            self.topic_order.push_back(id);
            while self.topic_order.len() > self.config.max_topic_seen {
                if let Some(old) = self.topic_order.pop_front() {
                    self.topic_seen.remove(&old);
                }
            }
        }
    }

    fn on_topic(&mut self, from: NeighbourId, hop_limit: u8, message: TopicMessage) {
        if hop_limit == 0 || message.publisher == *self.peer.as_bytes() {
            return;
        }
        if self.topic_seen.contains(&message.id()) {
            self.stats.topics_duplicate += 1;
            return;
        }
        if self.credit < 1_000 {
            self.stats.over_verify_budget += 1;
            return;
        }
        self.credit -= 1_000;
        self.stats.signatures_verified += 1;
        if message.verify().is_err() {
            self.stats.bad_signatures += 1;
            return;
        }
        self.remember_topic(message.id());
        if self.topics.binary_search(&message.topic).is_ok() {
            let allowed = match &mut self.topic_check {
                Some(check) => check(&message),
                None => true,
            };
            if !allowed {
                self.stats.topics_invalid += 1;
                return;
            }
            self.stats.topics_accepted += 1;
            self.outbox.push_back(Output::Topic { message });
        }
        if !self.config.forwarding || hop_limit <= 1 || self.config.topic_fanout == 0 {
            return;
        }
        let frame = wire::encode_topic(hop_limit - 1, &message);
        let mut targets: Vec<NeighbourId> = self
            .neighbours
            .iter()
            .filter(|n| n.id != from && frame.len() <= usize::from(n.mtu))
            .map(|n| n.id)
            .collect();
        // A random subset when there are more neighbours than the fanout.
        while targets.len() > self.config.topic_fanout {
            let drop = self.random(targets.len() as u64) as usize;
            targets.swap_remove(drop);
        }
        for to in targets {
            self.enqueue(Some(from), to, frame.clone());
        }
    }

    pub fn services(&self) -> &[[u8; SERVICE_LEN]] {
        &self.services
    }

    /// Service entries of other identities that start with `prefix` (entries that carry data
    /// instead of a hashed name, for example an endpoint), with the signer.
    pub fn entries_with_prefix(
        &self,
        prefix: &[u8],
        now: u64,
    ) -> Vec<([u8; im_core::identity::PEER_ID_LEN], [u8; SERVICE_LEN])> {
        self.directory.with_prefix(prefix, now)
    }

    /// Identities that offer `service` and are reachable, nearest first, with
    /// the hops and metric of the best route.
    pub fn providers(&self, service: &[u8; SERVICE_LEN], now: u64) -> Vec<(DestId, u8, u16)> {
        let mut found: Vec<(DestId, u8, u16)> = self
            .directory
            .offering(service, now)
            .into_iter()
            .filter_map(|(dest, _)| {
                self.table
                    .best(&dest, now)
                    .map(|best| (dest, best.hops, best.metric))
            })
            .collect();
        found.sort_by_key(|(dest, _, metric)| (*metric, *dest));
        found
    }

    pub fn directory_len(&self) -> usize {
        self.directory.len()
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn neighbours(&self) -> usize {
        self.neighbours.len()
    }

    pub fn queued(&self) -> usize {
        self.queues.iter().map(|q| q.frames.len()).sum()
    }

    pub fn pending_announcements(&self) -> usize {
        self.pending.len()
    }

    fn random(&mut self, below: u64) -> u64 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        if below == 0 {
            0
        } else {
            self.rng % below
        }
    }

    fn neighbour(&self, id: NeighbourId) -> Option<&Neighbour> {
        self.neighbours.iter().find(|n| n.id == id)
    }

    /// Adds an authenticated link. `cost` is the metric of the link, `mtu`
    /// the largest routed frame it carries.
    pub fn add_neighbour(&mut self, cost: u16, mtu: u16, now: u64) -> Option<NeighbourId> {
        if self.neighbours.len() >= self.config.max_neighbours {
            return None;
        }
        let id = NeighbourId(self.next_neighbour);
        self.next_neighbour = self.next_neighbour.wrapping_add(1);
        self.neighbours.push(Neighbour {
            id,
            cost,
            mtu,
            last_error: None,
        });
        if let Some(own) = self.own {
            self.send_own(id, own);
        }
        if self.config.forwarding {
            let dests: Vec<DestId> = self.table.routes(now).map(|(d, _, _)| d).collect();
            for dest in dests {
                let due = now + self.random(self.config.forward_jitter_ms + 1);
                self.schedule(dest, Some(id), due);
            }
        }
        Some(id)
    }

    /// Whether this node forwards for others.
    pub fn forwarding(&self) -> bool {
        self.config.forwarding
    }

    /// Turns forwarding for others on or off while running. Tables and queues
    /// keep the sizes chosen at the start; the next announcement carries the
    /// new capability flag.
    pub fn set_forwarding(&mut self, on: bool) {
        self.config.forwarding = on;
    }

    /// Announces or stops announcing the gateway capability; the next announcement carries it.
    pub fn set_gateway(&mut self, on: bool) {
        self.config.gateway = on;
    }

    /// Prefers or stops preferring a neighbour (IM-Architecture: principles: trust is a local
    /// preference). See `RouteTable::set_preferred`.
    pub fn set_preferred(&mut self, id: NeighbourId, preferred: bool) {
        if self.neighbour(id).is_some() {
            self.table.set_preferred(id, preferred);
        }
    }

    pub fn remove_neighbour(&mut self, id: NeighbourId) {
        self.neighbours.retain(|n| n.id != id);
        self.table.drop_neighbour(id);
        self.pending.retain(|(_, target), _| *target != Some(id));
        for queue in &mut self.queues {
            queue.frames.retain(|(next, _)| *next != id);
        }
        self.queues
            .retain(|q| q.from != Some(id) || !q.frames.is_empty());
    }

    fn schedule(&mut self, dest: DestId, target: Option<NeighbourId>, due: u64) {
        if let Some(existing) = self.pending.get_mut(&(dest, target)) {
            *existing = (*existing).min(due);
        } else if self.pending.len() < self.config.max_pending {
            self.pending.insert((dest, target), due);
        }
    }

    fn send_own(&mut self, to: NeighbourId, own: Announcement) {
        let Some(n) = self.neighbour(to) else { return };
        let mut ann = own;
        ann.hops = 0;
        ann.metric = n.cost;
        ann.path_mtu = n.mtu;
        let frame = wire::encode_announce(self.config.hop_limit, &ann);
        self.outbox.push_back(Output::Send { to, frame });
    }

    fn announce(&mut self, identity: &IdentityKey) {
        self.sequence = self.sequence.wrapping_add(1);
        let mut flags = 0;
        if self.config.forwarding {
            flags |= FLAG_FORWARDING;
        }
        if self.config.gateway {
            flags |= FLAG_GATEWAY;
        }
        let Ok(own) = Announcement::sign_with_work(
            identity,
            self.sequence,
            self.config.lifetime_s,
            flags,
            self.config.work_bits,
        ) else {
            return;
        };
        self.own = Some(own);
        let ids: Vec<NeighbourId> = self.neighbours.iter().map(|n| n.id).collect();
        for id in ids {
            self.send_own(id, own);
        }
    }

    /// Own announcement and relays are due, queues drain by at most `budget`
    /// frames. `identity` signs the own announcements and must be the key
    /// the router was created with.
    pub fn poll(&mut self, identity: &IdentityKey, now: u64, budget: usize) {
        self.table.expire(now);
        self.directory.expire(now);
        let elapsed = now.saturating_sub(self.credit_at);
        self.credit_at = now;
        let cap = u64::from(self.config.verify_per_second) * 1_000;
        self.credit = (self.credit + elapsed * u64::from(self.config.verify_per_second)).min(cap);
        if now >= self.next_announce {
            self.announce(identity);
            self.next_announce = now + self.config.announce_interval_ms;
        }
        if now >= self.next_services && (self.services_dirty || !self.services.is_empty()) {
            self.publish_services(identity);
            self.next_services = now + self.config.announce_interval_ms * 3;
        }
        let due: Vec<(DestId, Option<NeighbourId>)> = self
            .pending
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(key, _)| *key)
            .collect();
        for (dest, target) in due {
            self.pending.remove(&(dest, target));
            self.relay_announcement(dest, target, now);
        }
        self.drain(budget);
    }

    fn publish_services(&mut self, identity: &IdentityKey) {
        self.services_dirty = false;
        self.service_sequence = self.service_sequence.wrapping_add(1);
        let Ok(record) = ServiceRecord::sign(
            identity,
            self.service_sequence,
            self.config.lifetime_s,
            &self.services,
        ) else {
            return;
        };
        let frame = wire::encode_services(self.config.hop_limit, &record);
        let targets: Vec<NeighbourId> = self
            .neighbours
            .iter()
            .filter(|n| frame.len() <= usize::from(n.mtu))
            .map(|n| n.id)
            .collect();
        for to in targets {
            self.outbox.push_back(Output::Send {
                to,
                frame: frame.clone(),
            });
        }
    }

    fn on_services(&mut self, from: NeighbourId, hop_limit: u8, record: ServiceRecord, now: u64) {
        let table = self.table.config();
        if self.config.max_service_records == 0
            || record.dest() == self.id
            || hop_limit == 0
            || record.hops == u8::MAX
            || record.lifetime == 0
            || record.lifetime > table.max_lifetime_s
        {
            return;
        }
        let min_interval = table.min_interval_ms;
        // Only identities this node has a route to may list services: the
        // directory cannot grow with identities that are not on the mesh.
        // A record that arrives before the announcement is sent again later.
        if self.table.best(&record.dest(), now).is_none()
            || self.directory.precheck(&record, now, min_interval).is_err()
        {
            self.stats.services_rejected += 1;
            return;
        }
        if self.credit < 1_000 {
            self.stats.over_verify_budget += 1;
            return;
        }
        self.credit -= 1_000;
        self.stats.signatures_verified += 1;
        if record.verify().is_err() {
            self.stats.bad_signatures += 1;
            return;
        }
        self.directory.insert(record, now);
        self.stats.services_accepted += 1;
        if !self.config.forwarding || hop_limit <= 1 {
            return;
        }
        let mut relayed = record;
        relayed.hops = relayed.hops.saturating_add(1);
        let frame = wire::encode_services(hop_limit - 1, &relayed);
        let targets: Vec<NeighbourId> = self
            .neighbours
            .iter()
            .filter(|n| n.id != from && frame.len() <= usize::from(n.mtu))
            .map(|n| n.id)
            .collect();
        for to in targets {
            self.enqueue(Some(from), to, frame.clone());
        }
    }

    fn relay_announcement(&mut self, dest: DestId, target: Option<NeighbourId>, now: u64) {
        let Some(best) = self.table.best(&dest, now).copied() else {
            return;
        };
        let Some(stored) = self.table.announcement(&dest).copied() else {
            return;
        };
        if best.hops >= self.config.hop_limit {
            return;
        }
        let hop_limit = self.config.hop_limit - best.hops;
        let targets: Vec<(NeighbourId, u16, u16)> = self
            .neighbours
            .iter()
            .filter(|n| match target {
                Some(t) => n.id == t,
                None => true,
            })
            .filter(|n| n.id != best.neighbour)
            .map(|n| (n.id, n.cost, n.mtu))
            .collect();
        for (id, cost, mtu) in targets {
            let metric = best.metric.saturating_add(cost);
            if metric == u16::MAX {
                continue;
            }
            let mut ann = stored;
            ann.hops = best.hops.saturating_add(1);
            ann.metric = metric;
            ann.path_mtu = best.path_mtu.min(mtu);
            self.table.note_advertised(&dest, stored.sequence, metric);
            let frame = wire::encode_announce(hop_limit, &ann);
            self.outbox.push_back(Output::Send { to: id, frame });
        }
    }

    fn queue_index(&mut self, from: Option<NeighbourId>) -> usize {
        if let Some(i) = self.queues.iter().position(|q| q.from == from) {
            return i;
        }
        self.queues.push(Queue {
            from,
            frames: VecDeque::new(),
        });
        self.queues.len() - 1
    }

    fn enqueue(&mut self, from: Option<NeighbourId>, next: NeighbourId, frame: Vec<u8>) -> bool {
        if self.queued() >= self.config.queue_total {
            self.stats.dropped_queue += 1;
            return false;
        }
        let index = self.queue_index(from);
        if self.queues[index].frames.len() >= self.config.queue_per_neighbour {
            self.stats.dropped_queue += 1;
            return false;
        }
        self.queues[index].frames.push_back((next, frame));
        true
    }

    /// Round robin over the previous hops, so one neighbour cannot starve the others.
    fn drain(&mut self, budget: usize) {
        let mut sent = 0;
        let mut idle = 0;
        while sent < budget && !self.queues.is_empty() && idle < self.queues.len() {
            self.cursor %= self.queues.len();
            // A preferred previous hop gets two turns per round.
            let turns = match self.queues[self.cursor].from {
                Some(from) if self.table.is_preferred(from) => 2,
                _ => 1,
            };
            let mut any = false;
            for _ in 0..turns {
                if let Some((to, frame)) = self.queues[self.cursor].frames.pop_front() {
                    self.outbox.push_back(Output::Send { to, frame });
                    sent += 1;
                    any = true;
                }
            }
            if any {
                idle = 0;
            } else {
                idle += 1;
            }
            self.cursor += 1;
        }
        self.queues.retain(|q| !q.frames.is_empty());
        if self.cursor >= self.queues.len() {
            self.cursor = 0;
        }
    }

    pub fn take_output(&mut self) -> Option<Output> {
        self.outbox.pop_front()
    }

    /// Queues a data frame for `dest` on the best next hop.
    pub fn send_data(&mut self, dest: &DestId, payload: &[u8], now: u64) -> Result<(), SendError> {
        self.send_data_path(dest, payload, now, 0)
    }

    /// Number of feasible next hops for `dest`; each is a path for
    /// `send_data_path`. Only the first hop is chosen here, later routers
    /// choose their own.
    pub fn path_count(&self, dest: &DestId, now: u64) -> usize {
        self.table.ranked(dest, now).len()
    }

    /// Queues a data frame on the next hop of rank `path`, counted from the
    /// best; a rank beyond the candidates wraps around.
    pub fn send_data_path(
        &mut self,
        dest: &DestId,
        payload: &[u8],
        now: u64,
        path: usize,
    ) -> Result<(), SendError> {
        if *dest == self.id {
            return Err(SendError::NoRoute);
        }
        let ranked = self.table.ranked(dest, now);
        if ranked.is_empty() {
            return Err(SendError::NoRoute);
        }
        let hop = ranked[path % ranked.len()];
        self.table.next_hop(dest, None, now);
        if DATA_HEADER_LEN + payload.len() > usize::from(hop.path_mtu) {
            return Err(SendError::TooLarge);
        }
        let frame = wire::encode_data(self.config.hop_limit, dest, &self.id, payload);
        if self.enqueue(None, hop.neighbour, frame) {
            Ok(())
        } else {
            Err(SendError::QueueFull)
        }
    }

    /// Destinations that announce the gateway capability, nearest first, with
    /// the metric of the route. The flag is signed by the announcing identity
    /// but is only a claim.
    pub fn announced_gateways(&self, now: u64) -> Vec<(DestId, u16)> {
        let mut found: Vec<(DestId, u16)> = self
            .table
            .routes(now)
            .filter(|(_, announcement, _)| announcement.flags & FLAG_GATEWAY != 0)
            .map(|(dest, _, candidate)| (dest, candidate.metric))
            .collect();
        found.sort_by_key(|(dest, metric)| (*metric, *dest));
        found
    }

    /// Largest payload `send_data` accepts for `dest`.
    pub fn max_payload(&self, dest: &DestId, now: u64) -> Option<usize> {
        let hop = self.table.best(dest, now)?;
        usize::from(hop.path_mtu).checked_sub(DATA_HEADER_LEN)
    }

    /// Processes one frame that arrived on the authenticated link `from`.
    pub fn receive(&mut self, from: NeighbourId, frame: &[u8], now: u64) {
        if self.neighbour(from).is_none() {
            return;
        }
        match wire::decode(frame) {
            Err(_) => self.stats.malformed += 1,
            Ok(Frame::Announce {
                hop_limit,
                announcement,
            }) => self.on_announcement(from, hop_limit, announcement, now),
            Ok(Frame::Data {
                hop_limit,
                destination,
                source,
                payload,
            }) => self.on_data(from, hop_limit, destination, source, payload, frame, now),
            Ok(Frame::Error { destination }) => self.table.remove_route(&destination, from),
            Ok(Frame::Topic { hop_limit, message }) => self.on_topic(from, hop_limit, message),
            Ok(Frame::Services { hop_limit, record }) => {
                self.on_services(from, hop_limit, record, now)
            }
        }
    }

    fn on_announcement(
        &mut self,
        from: NeighbourId,
        hop_limit: u8,
        announcement: Announcement,
        now: u64,
    ) {
        if announcement.dest() == self.id
            || hop_limit == 0
            || announcement.hops == u8::MAX
            || announcement.metric == u16::MAX
        {
            return;
        }
        // A route through a neighbour costs at least the link to it. A
        // neighbour cannot claim to be closer than that.
        let mut announcement = announcement;
        let link_cost = self.neighbour(from).map_or(0, |n| n.cost);
        announcement.metric = announcement.metric.max(link_cost);
        // Everything that costs no public key operation comes first.
        if let Err(reject) = self.table.precheck(from, &announcement, now) {
            self.stats.announcements_rejected += 1;
            let _: Reject = reject;
            return;
        }
        // The same signed announcement arrives from every neighbour. It is
        // verified once and recognised afterwards.
        if !self.table.is_verified(&announcement) {
            if self.credit < 1_000 {
                self.stats.over_verify_budget += 1;
                return;
            }
            self.credit -= 1_000;
            self.stats.signatures_verified += 1;
            if announcement.verify().is_err() {
                self.stats.bad_signatures += 1;
                return;
            }
        }
        let mtu = self.neighbour(from).map_or(0, |n| n.mtu);
        match self.table.accept(from, &announcement, mtu, now) {
            Ok(outcome) => {
                self.stats.announcements_accepted += 1;
                if outcome.best_changed && self.config.forwarding {
                    let due = now + self.random(self.config.forward_jitter_ms + 1);
                    self.schedule(announcement.dest(), None, due);
                }
            }
            Err(_) => self.stats.announcements_rejected += 1,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn on_data(
        &mut self,
        from: NeighbourId,
        hop_limit: u8,
        destination: DestId,
        source: DestId,
        payload: &[u8],
        frame: &[u8],
        now: u64,
    ) {
        if destination == self.id {
            self.stats.delivered += 1;
            self.outbox.push_back(Output::Deliver {
                source,
                via: from,
                payload: payload.to_vec(),
            });
            return;
        }
        if !self.config.forwarding {
            self.route_error(from, &destination, now);
            return;
        }
        if hop_limit <= 1 {
            self.stats.dropped_hop_limit += 1;
            return;
        }
        // Never back to the neighbour it came from.
        let Some(hop) = self.table.next_hop(&destination, Some(from), now) else {
            self.stats.dropped_no_route += 1;
            self.route_error(from, &destination, now);
            return;
        };
        let too_large = self
            .neighbour(hop.neighbour)
            .is_none_or(|n| frame.len() > usize::from(n.mtu));
        if too_large {
            self.stats.dropped_too_large += 1;
            return;
        }
        let mut out = frame.to_vec();
        out[1] = hop_limit - 1;
        // Accounted to the previous hop, not to the unauthenticated source.
        if self.enqueue(Some(from), hop.neighbour, out) {
            self.stats.forwarded += 1;
        }
    }

    fn route_error(&mut self, to: NeighbourId, destination: &DestId, now: u64) {
        let interval = self.config.error_interval_ms;
        let Some(n) = self.neighbours.iter_mut().find(|n| n.id == to) else {
            return;
        };
        if n.last_error
            .is_some_and(|at| now.saturating_sub(at) < interval)
        {
            return;
        }
        n.last_error = Some(now);
        self.stats.errors_sent += 1;
        let frame = wire::encode_error(destination);
        self.outbox.push_back(Output::Send { to, frame });
    }
}

#[cfg(test)]
mod tests;
