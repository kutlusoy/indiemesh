use super::{Association, ConfigError, IoError, Managed, Policy, ReconnectError, Stats, Status};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RouteId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProvisionError {
    Duplicate,
    Capacity,
    IdExhausted,
    InvalidPolicy,
}

#[derive(Debug, Eq, PartialEq)]
pub enum RouteError<E> {
    Suspended,
    UnknownRoute,
    Io(IoError<E>),
}

#[derive(Debug, Eq, PartialEq)]
pub struct Maintenance<E> {
    pub id: RouteId,
    pub result: Result<Status, ReconnectError<E>>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Snapshot<B, A> {
    pub id: RouteId,
    pub binding: B,
    pub locator: A,
    pub connected: bool,
    pub stats: Option<Stats>,
}

struct Entry<L: Association, A> {
    id: RouteId,
    locator: A,
    managed: Managed<L>,
}

/// A bounded set of explicitly provisioned routes. No discovery, dialing or
/// payload replay occurs without a caller operation.
pub struct RoutePool<L: Association, A, const N: usize> {
    entries: [Option<Entry<L, A>>; N],
    policy: Policy,
    next_id: u64,
    cursor: usize,
    running: bool,
}

impl<L: Association, A: Copy + Eq, const N: usize> RoutePool<L, A, N> {
    pub fn new(policy: Policy) -> Result<Self, ConfigError> {
        Ok(Self {
            entries: [const { None }; N],
            policy: policy.validate()?,
            next_id: 0,
            cursor: 0,
            running: false,
        })
    }

    pub fn provision(
        &mut self,
        binding: L::Binding,
        locator: A,
    ) -> Result<RouteId, ProvisionError> {
        if self
            .entries
            .iter()
            .flatten()
            .any(|e| e.managed.binding() == binding && e.locator == locator)
        {
            return Err(ProvisionError::Duplicate);
        }
        let slot = self
            .entries
            .iter_mut()
            .find(|entry| entry.is_none())
            .ok_or(ProvisionError::Capacity)?;
        let next = self
            .next_id
            .checked_add(1)
            .ok_or(ProvisionError::IdExhausted)?;
        let id = RouteId(self.next_id);
        let managed = Managed::disconnected(binding, self.policy)
            .map_err(|_| ProvisionError::InvalidPolicy)?;
        *slot = Some(Entry {
            id,
            locator,
            managed,
        });
        self.next_id = next;
        Ok(id)
    }

    pub fn remove(&mut self, id: RouteId) -> bool {
        if let Some(slot) = self
            .entries
            .iter_mut()
            .find(|e| e.as_ref().is_some_and(|entry| entry.id == id))
        {
            *slot = None;
            true
        } else {
            false
        }
    }

    pub fn resume(&mut self) {
        self.running = true;
    }

    /// Drop every association immediately; retain provisioned bindings and backoff.
    pub fn suspend(&mut self) {
        self.running = false;
        for entry in self.entries.iter_mut().flatten() {
            entry.managed.disconnect();
        }
    }

    pub fn snapshots(&self) -> impl Iterator<Item = Snapshot<L::Binding, A>> + '_ {
        self.entries.iter().flatten().map(|e| Snapshot {
            id: e.id,
            binding: e.managed.binding(),
            locator: e.locator,
            connected: self.running && e.managed.is_open(),
            stats: e.managed.stats(),
        })
    }

    /// Visit at most one provisioned route per tick in round-robin order.
    /// The caller must bound poll frequency and enforce connector deadlines.
    pub fn maintain_next<D, F>(&mut self, drained: D, connect: F) -> Option<Maintenance<L::Error>>
    where
        D: FnOnce(RouteId) -> bool,
        F: FnOnce(L::Binding, A, Duration) -> Result<L, L::Error>,
    {
        if !self.running {
            return None;
        }
        for _ in 0..N {
            let index = self.cursor;
            self.cursor = if index + 1 == N { 0 } else { index + 1 };
            if let Some(entry) = self.entries[index].as_mut() {
                let id = entry.id;
                let binding = entry.managed.binding();
                let locator = entry.locator;
                let result = entry
                    .managed
                    .maintain(drained(id), |timeout| connect(binding, locator, timeout));
                return Some(Maintenance { id, result });
            }
        }
        None
    }

    fn route(&mut self, id: RouteId) -> Result<&mut Managed<L>, RouteError<L::Error>> {
        if !self.running {
            return Err(RouteError::Suspended);
        }
        self.entries
            .iter_mut()
            .flatten()
            .find(|e| e.id == id)
            .map(|e| &mut e.managed)
            .ok_or(RouteError::UnknownRoute)
    }

    pub fn send_on(
        &mut self,
        id: RouteId,
        data: &[u8],
        timeout: Duration,
    ) -> Result<(), RouteError<L::Error>> {
        self.route(id)?.send(data, timeout).map_err(RouteError::Io)
    }

    pub fn receive_on(
        &mut self,
        id: RouteId,
        output: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, RouteError<L::Error>> {
        let result = self
            .route(id)
            .and_then(|route| route.receive(output, timeout).map_err(RouteError::Io));
        if result.is_err() {
            output.fill(0);
        }
        result
    }
}
