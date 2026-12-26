//! Bounded route table with the loop-freedom rule of IM-Routing: routing.
//!
//! An update is accepted only when its sequence number is newer than the
//! stored one, or equal with a metric strictly below the feasibility
//! distance: the smallest metric this node ever advertised for that
//! sequence number. Together with a hop limit in every data frame this keeps
//! forwarding loop-free while topology changes.

use crate::wire::{Announcement, DestId};
use alloc::{collections::BTreeMap, vec::Vec};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, PartialOrd, Ord)]
pub struct NeighbourId(pub u32);

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub max_destinations: usize,
    pub max_next_hops: usize,
    /// Destinations whose best route may run through one neighbour.
    pub neighbour_quota: usize,
    /// Minimum time between two new sequence numbers of one destination from one neighbour.
    pub min_interval_ms: u64,
    pub max_lifetime_s: u16,
    pub max_pinned: usize,
    /// Metric credit of a preferred neighbour when routes are ranked. It
    /// only chooses among feasible routes; announcements and the feasibility
    /// rule use the real metric.
    pub preference_bonus: u16,
}

impl Config {
    pub fn host() -> Self {
        Self {
            max_destinations: 4096,
            max_next_hops: 3,
            neighbour_quota: 1024,
            min_interval_ms: 1_000,
            max_lifetime_s: 3_600,
            max_pinned: 64,
            preference_bonus: 50,
        }
    }

    pub fn lite() -> Self {
        Self {
            max_destinations: 256,
            max_next_hops: 2,
            neighbour_quota: 64,
            min_interval_ms: 5_000,
            max_lifetime_s: 3_600,
            max_pinned: 8,
            preference_bonus: 50,
        }
    }

    fn is_valid(&self) -> bool {
        self.max_destinations > 0
            && self.max_next_hops > 0
            && self.neighbour_quota > 0
            && self.max_lifetime_s > 0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    BadLifetime,
    /// Older than what is stored.
    Stale,
    /// Not below the feasibility distance.
    Infeasible,
    /// Nothing new compared with what this neighbour already told.
    Duplicate,
    RateLimited,
    /// The neighbour holds its share of the table.
    Quota,
    /// The table is full and nothing may be evicted.
    Full,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate {
    pub neighbour: NeighbourId,
    pub metric: u16,
    /// The metric less the credit of a preferred neighbour; ranks routes.
    pub score: u16,
    pub hops: u8,
    pub path_mtu: u16,
    pub sequence: u32,
    pub expires: u64,
    pub received: u64,
}

impl Candidate {
    fn rank(&self) -> (u16, u8, NeighbourId) {
        (self.score, self.hops, self.neighbour)
    }
}

struct Dest {
    announcement: Announcement,
    /// Work of the stored announcement, computed once.
    work: u8,
    /// Smallest metric advertised for the stored sequence number.
    feasibility: Option<u16>,
    candidates: Vec<Candidate>,
    last_used: u64,
    updated: u64,
}

impl Dest {
    fn best(&self, now: u64) -> Option<&Candidate> {
        self.candidates
            .iter()
            .filter(|c| c.expires > now)
            .min_by_key(|c| c.rank())
    }

    fn owner(&self, now: u64) -> Option<NeighbourId> {
        self.best(now).map(|c| c.neighbour)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Outcome {
    /// The best route changed: tell the other neighbours.
    pub best_changed: bool,
}

/// True when `a` is a later sequence number than `b`, with wrap around.
pub fn newer(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < 1 << 31
}

pub struct RouteTable {
    config: Config,
    dests: BTreeMap<DestId, Dest>,
    pinned: Vec<DestId>,
    preferred: Vec<NeighbourId>,
}

impl RouteTable {
    pub fn new(config: Config) -> Option<Self> {
        config.is_valid().then(|| Self {
            config,
            dests: BTreeMap::new(),
            pinned: Vec::new(),
            preferred: Vec::new(),
        })
    }

    pub fn len(&self) -> usize {
        self.dests.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dests.is_empty()
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Marks a destination the local trust store prefers; it is evicted last.
    pub fn is_pinned(&self, dest: &DestId) -> bool {
        self.pinned.contains(dest)
    }

    pub fn pin(&mut self, dest: DestId) -> bool {
        if self.pinned.contains(&dest) {
            return true;
        }
        if self.pinned.len() >= self.config.max_pinned {
            return false;
        }
        self.pinned.push(dest);
        true
    }

    /// The checks that cost no public key operation. A frame that fails them
    /// is dropped before its signature is verified.
    pub fn precheck(
        &self,
        from: NeighbourId,
        announcement: &Announcement,
        now: u64,
    ) -> Result<(), Reject> {
        if announcement.lifetime == 0 || announcement.lifetime > self.config.max_lifetime_s {
            return Err(Reject::BadLifetime);
        }
        let dest = announcement.dest();
        let Some(entry) = self.dests.get(&dest) else {
            return self.can_admit(from, now);
        };
        let stored = entry.announcement.sequence;
        if newer(stored, announcement.sequence) {
            return Err(Reject::Stale);
        }
        let own = entry.candidates.iter().find(|c| c.neighbour == from);
        if announcement.sequence == stored {
            if let Some(fd) = entry.feasibility {
                if announcement.metric >= fd {
                    return Err(Reject::Infeasible);
                }
            }
            if own.is_some_and(|c| c.metric <= announcement.metric) {
                return Err(Reject::Duplicate);
            }
            if own.is_none()
                && entry.candidates.len() >= self.config.max_next_hops
                && entry
                    .candidates
                    .iter()
                    .all(|c| c.metric <= announcement.metric)
            {
                return Err(Reject::Duplicate);
            }
        } else if own.is_some_and(|c| now.saturating_sub(c.received) < self.config.min_interval_ms)
        {
            return Err(Reject::RateLimited);
        }
        Ok(())
    }

    /// True when the signed fields and the signature equal what was verified
    /// before, so verifying again would prove nothing new.
    pub fn is_verified(&self, announcement: &Announcement) -> bool {
        self.dests.get(&announcement.dest()).is_some_and(|d| {
            let stored = &d.announcement;
            stored.identity == announcement.identity
                && stored.sequence == announcement.sequence
                && stored.lifetime == announcement.lifetime
                && stored.flags == announcement.flags
                && stored.nonce == announcement.nonce
                && stored.signature == announcement.signature
        })
    }

    /// Stores a verified announcement received from `from`.
    pub fn accept(
        &mut self,
        from: NeighbourId,
        announcement: &Announcement,
        link_mtu: u16,
        now: u64,
    ) -> Result<Outcome, Reject> {
        self.precheck(from, announcement, now)?;
        let dest = announcement.dest();
        let candidate = Candidate {
            neighbour: from,
            metric: announcement.metric,
            score: self.score(from, announcement.metric),
            hops: announcement.hops,
            path_mtu: announcement.path_mtu.min(link_mtu),
            sequence: announcement.sequence,
            expires: now + u64::from(announcement.lifetime) * 1_000,
            received: now,
        };
        if !self.dests.contains_key(&dest) {
            let work = announcement.work();
            self.make_room(from, work, now)?;
            self.dests.insert(
                dest,
                Dest {
                    announcement: *announcement,
                    work,
                    feasibility: None,
                    candidates: alloc::vec![candidate],
                    last_used: now,
                    updated: now,
                },
            );
            return Ok(Outcome { best_changed: true });
        }
        let max = self.config.max_next_hops;
        let entry = self.dests.get_mut(&dest).ok_or(Reject::Stale)?;
        let before = entry.best(now).map(|c| (c.neighbour, c.metric, c.sequence));
        if announcement.sequence != entry.announcement.sequence {
            entry.announcement = *announcement;
            entry.work = announcement.work();
            entry.feasibility = None;
            entry.candidates.clear();
        }
        entry.candidates.retain(|c| c.neighbour != from);
        entry.candidates.push(candidate);
        if entry.candidates.len() > max {
            // The worst candidate makes room.
            if let Some(worst) = entry
                .candidates
                .iter()
                .enumerate()
                .max_by_key(|(_, c)| c.rank())
                .map(|(i, _)| i)
            {
                entry.candidates.swap_remove(worst);
            }
        }
        entry.updated = now;
        entry.last_used = now;
        let after = entry.best(now).map(|c| (c.neighbour, c.metric, c.sequence));
        Ok(Outcome {
            best_changed: before != after,
        })
    }

    fn score(&self, neighbour: NeighbourId, metric: u16) -> u16 {
        if self.preferred.contains(&neighbour) {
            metric.saturating_sub(self.config.preference_bonus)
        } else {
            metric
        }
    }

    fn quota(&self, neighbour: NeighbourId) -> usize {
        if self.preferred.contains(&neighbour) {
            self.config.neighbour_quota.saturating_mul(2)
        } else {
            self.config.neighbour_quota
        }
    }

    /// Marks a neighbour as preferred (a forwarder the local trust store
    /// favours) or not. A preferred neighbour wins close calls between
    /// feasible routes and gets twice the quota. It never makes a route
    /// acceptable that the feasibility rule refuses.
    pub fn set_preferred(&mut self, neighbour: NeighbourId, preferred: bool) {
        self.preferred.retain(|n| *n != neighbour);
        if preferred {
            self.preferred.push(neighbour);
        }
        let bonus = self.config.preference_bonus;
        let flag = preferred;
        for dest in self.dests.values_mut() {
            for c in dest
                .candidates
                .iter_mut()
                .filter(|c| c.neighbour == neighbour)
            {
                c.score = if flag {
                    c.metric.saturating_sub(bonus)
                } else {
                    c.metric
                };
            }
        }
    }

    pub fn is_preferred(&self, neighbour: NeighbourId) -> bool {
        self.preferred.contains(&neighbour)
    }

    /// Removes every pin, so a changed trust store can pin anew.
    pub fn clear_pins(&mut self) {
        self.pinned.clear();
    }

    fn counts(&self, now: u64) -> BTreeMap<NeighbourId, usize> {
        let mut counts = BTreeMap::new();
        for dest in self.dests.values() {
            if let Some(owner) = dest.owner(now) {
                *counts.entry(owner).or_insert(0) += 1;
            }
        }
        counts
    }

    fn can_admit(&self, from: NeighbourId, now: u64) -> Result<(), Reject> {
        let counts = self.counts(now);
        let held = counts.get(&from).copied().unwrap_or(0);
        if held >= self.quota(from) {
            return self
                .victim(Some(from), now)
                .map(|_| ())
                .ok_or(Reject::Quota);
        }
        if self.dests.len() >= self.config.max_destinations {
            return self.victim(None, now).map(|_| ()).ok_or(Reject::Full);
        }
        Ok(())
    }

    /// Frees a slot for an announcement of `work` bits. Under pressure the
    /// entry with the least work goes first, and a newcomer with less work
    /// than that entry is the one that is refused (IM-Routing: routing).
    fn make_room(&mut self, from: NeighbourId, work: u8, now: u64) -> Result<(), Reject> {
        let counts = self.counts(now);
        let held = counts.get(&from).copied().unwrap_or(0);
        let (victim, refusal) = if held >= self.quota(from) {
            (
                self.victim(Some(from), now).ok_or(Reject::Quota)?,
                Reject::Quota,
            )
        } else if self.dests.len() >= self.config.max_destinations {
            (self.victim(None, now).ok_or(Reject::Full)?, Reject::Full)
        } else {
            return Ok(());
        };
        if self.dests.get(&victim).is_some_and(|d| d.work > work) {
            return Err(refusal);
        }
        self.dests.remove(&victim);
        Ok(())
    }

    /// The entry to evict: with `owner`, the least recently used entry of that
    /// neighbour; without, the least recently used entry of the neighbour that
    /// holds most (entries without a route go first). Pinned entries stay.
    fn victim(&self, owner: Option<NeighbourId>, now: u64) -> Option<DestId> {
        let target = match owner {
            Some(owner) => Some(owner),
            None => {
                if let Some((id, _)) = self
                    .dests
                    .iter()
                    .filter(|(id, d)| d.owner(now).is_none() && !self.pinned.contains(id))
                    .min_by_key(|(_, d)| (d.work, d.last_used))
                {
                    return Some(*id);
                }
                self.counts(now)
                    .into_iter()
                    .max_by_key(|(n, c)| (*c, *n))
                    .map(|(n, _)| n)
            }
        }?;
        self.dests
            .iter()
            .filter(|(id, d)| d.owner(now) == Some(target) && !self.pinned.contains(id))
            .min_by_key(|(_, d)| (d.work, d.last_used))
            .map(|(id, _)| *id)
    }

    /// Records that `metric` was advertised for the stored sequence number.
    pub fn note_advertised(&mut self, dest: &DestId, sequence: u32, metric: u16) {
        if let Some(entry) = self.dests.get_mut(dest) {
            if entry.announcement.sequence == sequence {
                let fd = entry.feasibility.map_or(metric, |fd| fd.min(metric));
                entry.feasibility = Some(fd);
            }
        }
    }

    pub fn best(&self, dest: &DestId, now: u64) -> Option<&Candidate> {
        self.dests.get(dest)?.best(now)
    }

    /// Best next hop that is not `exclude`, marking the destination as used.
    pub fn next_hop(
        &mut self,
        dest: &DestId,
        exclude: Option<NeighbourId>,
        now: u64,
    ) -> Option<Candidate> {
        let entry = self.dests.get_mut(dest)?;
        let found = entry
            .candidates
            .iter()
            .filter(|c| c.expires > now && Some(c.neighbour) != exclude)
            .min_by_key(|c| c.rank())
            .copied();
        if found.is_some() {
            entry.last_used = now;
        }
        found
    }

    /// The usable next hops of `dest`, best first.
    pub fn ranked(&self, dest: &DestId, now: u64) -> Vec<Candidate> {
        let mut found: Vec<Candidate> = self
            .dests
            .get(dest)
            .map(|d| {
                d.candidates
                    .iter()
                    .filter(|c| c.expires > now)
                    .copied()
                    .collect()
            })
            .unwrap_or_default();
        found.sort_by_key(Candidate::rank);
        found
    }

    /// The signed announcement stored for a destination.
    pub fn announcement(&self, dest: &DestId) -> Option<&Announcement> {
        self.dests.get(dest).map(|d| &d.announcement)
    }

    /// Destinations with a usable route, with the best candidate.
    pub fn routes(&self, now: u64) -> impl Iterator<Item = (DestId, &Announcement, &Candidate)> {
        self.dests
            .iter()
            .filter_map(move |(id, d)| d.best(now).map(|c| (*id, &d.announcement, c)))
    }

    /// A neighbour reported that it cannot reach `dest`.
    pub fn remove_route(&mut self, dest: &DestId, neighbour: NeighbourId) {
        if let Some(entry) = self.dests.get_mut(dest) {
            entry.candidates.retain(|c| c.neighbour != neighbour);
        }
    }

    pub fn drop_neighbour(&mut self, neighbour: NeighbourId) {
        self.preferred.retain(|n| *n != neighbour);
        for entry in self.dests.values_mut() {
            entry.candidates.retain(|c| c.neighbour != neighbour);
        }
    }

    pub fn expire(&mut self, now: u64) {
        let hold = u64::from(self.config.max_lifetime_s) * 1_000;
        self.dests.retain(|_, entry| {
            entry.candidates.retain(|c| c.expires > now);
            !entry.candidates.is_empty() || now.saturating_sub(entry.updated) < hold
        });
    }
}

#[cfg(test)]
mod tests;
