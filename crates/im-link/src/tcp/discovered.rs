use super::{Endpoint, LinkError, TcpLink};
use crate::lifecycle::{
    routes::{Maintenance, ProvisionError, RouteError, RouteId, RoutePool, Snapshot},
    ConfigError, Policy,
};
use im_core::{
    identity::{IdentityKey, PeerId},
    trust::TrustStore,
};
use im_discovery::{
    mdns::{Mdns, MdnsError},
    Discovery, DiscoveryError,
};
use std::net::TcpStream;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub enum Error {
    Discovery(DiscoveryError),
    Mdns(MdnsError),
    Provision(ProvisionError),
    Identity,
    Route(RouteError<LinkError>),
}

/// An opt-in bridge between scoped discovery hints and authenticated TCP routes.
pub struct DiscoveredRoutes<'a, const N: usize> {
    cache: Discovery<'a, Endpoint, N>,
    pool: RoutePool<TcpLink, Endpoint, N>,
    last_dial: Option<Instant>,
}

impl<'a, const N: usize> DiscoveredRoutes<'a, N> {
    pub fn new(
        local: PeerId,
        trusted: &'a [PeerId],
        per_peer: usize,
        max_lifetime_ms: u64,
        policy: Policy,
    ) -> Result<Self, ConfigError> {
        Ok(Self {
            cache: Discovery::new(local, trusted, per_peer, max_lifetime_ms),
            pool: RoutePool::new(policy)?,
            last_dial: None,
        })
    }

    /// The caller must enforce the discovery adapter's scope and input rate limits.
    pub fn observe(
        &mut self,
        advertised: &[u8],
        locator: Endpoint,
        now_ms: u64,
        lifetime_ms: u64,
    ) -> Result<(), DiscoveryError> {
        self.cache.observe(advertised, locator, now_ms, lifetime_ms)
    }

    /// Like `observe`, but admits only identities the trust store authorizes for sessions.
    /// Construct the bridge with an empty static list when the store is the only authority.
    pub fn observe_trusted<const M: usize>(
        &mut self,
        store: &TrustStore<M>,
        advertised: &[u8],
        locator: Endpoint,
        now_ms: u64,
        lifetime_ms: u64,
    ) -> Result<(), DiscoveryError> {
        self.cache
            .observe_trusted(store, advertised, locator, now_ms, lifetime_ms)
    }

    /// Open admission (IM-0035): any well-formed identity is a hint, bounded by
    /// the cache size and the per identity locator limit; `keep` protects
    /// identities that a full cache must not displace.
    pub fn observe_open(
        &mut self,
        advertised: &[u8],
        locator: Endpoint,
        now_ms: u64,
        lifetime_ms: u64,
        keep: &dyn Fn(&PeerId) -> bool,
    ) -> Result<(), DiscoveryError> {
        self.cache
            .observe_open(advertised, locator, now_ms, lifetime_ms, keep)
    }

    pub fn poll_mdns_open(
        &mut self,
        mdns: &Mdns,
        keep: &dyn Fn(&PeerId) -> bool,
        now_ms: u64,
    ) -> Result<usize, Error> {
        if let Err(error) = self.cache.expire(now_ms) {
            self.pool.suspend();
            return Err(Error::Discovery(error));
        }
        mdns.poll_open(&mut self.cache, keep, now_ms)
            .map_err(Error::Mdns)
    }

    pub fn poll_mdns_trusted<const M: usize>(
        &mut self,
        mdns: &Mdns,
        store: &TrustStore<M>,
        now_ms: u64,
    ) -> Result<usize, Error> {
        if let Err(error) = self.cache.expire(now_ms) {
            self.pool.suspend();
            return Err(Error::Discovery(error));
        }
        mdns.poll_trusted(&mut self.cache, store, now_ms)
            .map_err(Error::Mdns)
    }

    /// Drops hints for identities the store no longer authorizes and returns how many were
    /// removed. Routes built from them are retired at the next reconciliation, which closes
    /// their links. Call after every trust change and after advancing the store clock.
    pub fn refresh_trust<const M: usize>(&mut self, store: &TrustStore<M>) -> usize {
        self.cache.prune_untrusted(store)
    }

    pub fn poll_mdns(&mut self, mdns: &Mdns, now_ms: u64) -> Result<usize, Error> {
        if let Err(error) = self.cache.expire(now_ms) {
            self.pool.suspend();
            return Err(Error::Discovery(error));
        }
        mdns.poll(&mut self.cache, now_ms).map_err(Error::Mdns)
    }

    pub fn resume(&mut self) {
        self.pool.resume();
    }

    pub fn suspend(&mut self) {
        self.pool.suspend();
    }

    pub fn snapshots(&self) -> impl Iterator<Item = Snapshot<(PeerId, PeerId), Endpoint>> + '_ {
        self.pool.snapshots()
    }

    /// Reconcile approved hints with the configured route set. No network I/O occurs.
    pub fn reconcile<P>(&mut self, now_ms: u64, permits: P) -> Result<(), Error>
    where
        P: Fn(Endpoint) -> bool,
    {
        if let Err(error) = self.cache.expire(now_ms) {
            self.pool.suspend();
            return Err(Error::Discovery(error));
        }
        let local = self.cache.local();
        let mut approved = [None; N];
        for (slot, candidate) in approved.iter_mut().zip(
            self.cache
                .active(now_ms)
                .filter(|candidate| permits(*candidate.locator())),
        ) {
            *slot = Some(((local, candidate.peer()), *candidate.locator()));
        }
        let mut removed = [None; N];
        let stale = self
            .pool
            .snapshots()
            .filter(|route| !approved.contains(&Some((route.binding, route.locator))));
        for (slot, route) in removed.iter_mut().zip(stale) {
            *slot = Some(route.id);
        }
        for id in removed.into_iter().flatten() {
            self.pool.remove(id);
        }
        for (binding, locator) in approved.into_iter().flatten() {
            if !self
                .pool
                .snapshots()
                .any(|route| route.binding == binding && route.locator == locator)
            {
                self.pool
                    .provision(binding, locator)
                    .map_err(Error::Provision)?;
            }
        }
        Ok(())
    }

    /// Dial at most one approved route per call. The adapter must bind the interface
    /// and honor its timeout; the Noise handshake also verifies the address tuple.
    pub fn maintain<P, D, F>(
        &mut self,
        identity: &IdentityKey,
        now_ms: u64,
        permits: P,
        drained: D,
        connect: F,
    ) -> Result<Option<Maintenance<LinkError>>, Error>
    where
        P: Fn(Endpoint) -> bool,
        D: FnOnce(RouteId) -> bool,
        F: FnOnce(Endpoint, Duration) -> Result<TcpStream, LinkError>,
    {
        if identity.peer_id().map_err(|_| Error::Identity)? != self.cache.local() {
            self.pool.suspend();
            return Err(Error::Identity);
        }
        self.reconcile(now_ms, &permits)?;
        if self
            .last_dial
            .is_some_and(|last| last.elapsed() < Duration::from_secs(1))
        {
            return Ok(None);
        }
        let cache = &self.cache;
        let last_dial = &mut self.last_dial;
        let dial = |binding: (PeerId, PeerId), endpoint, timeout: Duration| {
            let started = Instant::now();
            *last_dial = Some(started);
            let refreshed_time = || {
                let elapsed =
                    u64::try_from(started.elapsed().as_millis()).map_err(|_| LinkError::Timeout)?;
                now_ms.checked_add(elapsed).ok_or(LinkError::Timeout)
            };
            let current = |now| {
                permits(endpoint)
                    && cache
                        .candidates(binding.1, now)
                        .any(|candidate| candidate.locator() == &endpoint)
            };
            if !current(refreshed_time()?) {
                return Err(LinkError::CandidateMismatch);
            }
            let stream = connect(endpoint, timeout)?;
            let remaining = timeout.saturating_sub(started.elapsed());
            if remaining.is_zero() {
                return Err(LinkError::Timeout);
            }
            if !current(refreshed_time()?) {
                return Err(LinkError::CandidateMismatch);
            }
            let link = TcpLink::initiate_discovered(
                stream,
                identity,
                cache,
                binding.1,
                endpoint,
                refreshed_time()?,
                remaining,
            )?;
            if !current(refreshed_time()?) {
                return Err(LinkError::CandidateMismatch);
            }
            Ok(link)
        };
        Ok(self.pool.maintain_next(drained, dial))
    }

    pub fn send_on<P>(
        &mut self,
        id: RouteId,
        data: &[u8],
        timeout: Duration,
        now_ms: u64,
        permits: P,
    ) -> Result<(), Error>
    where
        P: Fn(Endpoint) -> bool,
    {
        self.reconcile(now_ms, permits)?;
        self.pool.send_on(id, data, timeout).map_err(Error::Route)
    }

    pub fn receive_on<P>(
        &mut self,
        id: RouteId,
        output: &mut [u8],
        timeout: Duration,
        now_ms: u64,
        permits: P,
    ) -> Result<usize, Error>
    where
        P: Fn(Endpoint) -> bool,
    {
        let result = self.reconcile(now_ms, permits).and_then(|()| {
            self.pool
                .receive_on(id, output, timeout)
                .map_err(Error::Route)
        });
        if result.is_err() {
            output.fill(0);
        }
        result
    }
}
