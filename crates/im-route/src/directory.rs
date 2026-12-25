//! The directory of services other identities offer (IM-Applications: programs):
//! signed records of hashed service identifiers, bounded in number, expiring.

use crate::{
    table::newer,
    wire::{DestId, ServiceRecord, SERVICE_LEN},
};
use alloc::{collections::BTreeMap, vec::Vec};
use im_core::identity::PEER_ID_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    /// Not newer than the stored record.
    Stale,
    /// A new record from the same identity came too soon.
    RateLimited,
    /// The directory is full of unexpired records.
    Full,
}

struct Entry {
    record: ServiceRecord,
    expires: u64,
    received: u64,
}

pub struct Directory {
    max: usize,
    entries: BTreeMap<DestId, Entry>,
}

impl Directory {
    pub fn new(max: usize) -> Self {
        Self {
            max,
            entries: BTreeMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The checks that cost no public key operation.
    pub fn precheck(
        &self,
        record: &ServiceRecord,
        now: u64,
        min_interval_ms: u64,
    ) -> Result<(), Reject> {
        match self.entries.get(&record.dest()) {
            Some(entry) => {
                if !newer(record.sequence, entry.record.sequence) {
                    return Err(Reject::Stale);
                }
                if now.saturating_sub(entry.received) < min_interval_ms {
                    return Err(Reject::RateLimited);
                }
                Ok(())
            }
            None if self.entries.len() >= self.max => Err(Reject::Full),
            None => Ok(()),
        }
    }

    /// Stores a verified record. The caller has run `precheck`.
    pub fn insert(&mut self, record: ServiceRecord, now: u64) {
        let expires = now + u64::from(record.lifetime) * 1_000;
        self.entries.insert(
            record.dest(),
            Entry {
                record,
                expires,
                received: now,
            },
        );
    }

    pub fn expire(&mut self, now: u64) {
        self.entries.retain(|_, e| e.expires > now);
    }

    pub fn remove(&mut self, dest: &DestId) {
        self.entries.remove(dest);
    }

    pub fn record(&self, dest: &DestId) -> Option<&ServiceRecord> {
        self.entries.get(dest).map(|e| &e.record)
    }

    /// Entries of unexpired records that start with `prefix`, with the identity that signed them.
    pub fn with_prefix(
        &self,
        prefix: &[u8],
        now: u64,
    ) -> Vec<([u8; PEER_ID_LEN], [u8; SERVICE_LEN])> {
        let mut found = Vec::new();
        for entry in self.entries.values().filter(|e| e.expires > now) {
            for service in entry.record.offered() {
                if service.starts_with(prefix) {
                    found.push((entry.record.identity, *service));
                }
            }
        }
        found
    }

    /// Identities whose unexpired record lists `service`, with the hops the
    /// record travelled.
    pub fn offering(&self, service: &[u8; SERVICE_LEN], now: u64) -> Vec<(DestId, u8)> {
        self.entries
            .iter()
            .filter(|(_, e)| e.expires > now && e.record.offered().contains(service))
            .map(|(dest, e)| (*dest, e.record.hops))
            .collect()
    }
}
