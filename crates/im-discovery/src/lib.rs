#![no_std]
#![forbid(unsafe_code)]

use im_core::{
    identity::{PeerId, PEER_ID_LEN},
    trust::TrustStore,
};

#[cfg(any(feature = "mdns", feature = "beacon"))]
extern crate std;
#[cfg(feature = "beacon")]
pub mod beacon;
#[cfg(feature = "mdns")]
pub mod mdns;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiscoveryError {
    InvalidIdentity,
    UntrustedIdentity,
    SelfIdentity,
    InvalidLifetime,
    ClockRegression,
    PeerCapacity,
    Capacity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Candidate<A> {
    peer: PeerId,
    locator: A,
    expires_at: u64,
}

impl<A> Candidate<A> {
    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn locator(&self) -> &A {
        &self.locator
    }

    pub fn expires_at(&self) -> u64 {
        self.expires_at
    }
}

/// Discovery hints only; no entry is an authenticated or validated path.
pub struct Discovery<'a, A, const N: usize> {
    local: PeerId,
    trusted: &'a [PeerId],
    entries: [Option<Candidate<A>>; N],
    per_peer: usize,
    max_lifetime: u64,
    last_now: u64,
}

impl<'a, A: Copy + Eq, const N: usize> Discovery<'a, A, N> {
    pub const fn new(
        local: PeerId,
        trusted: &'a [PeerId],
        per_peer: usize,
        max_lifetime_ms: u64,
    ) -> Self {
        Self {
            local,
            trusted,
            entries: [None; N],
            per_peer,
            max_lifetime: max_lifetime_ms,
            last_now: 0,
        }
    }

    pub fn local(&self) -> PeerId {
        self.local
    }

    /// The caller must enforce adapter policy and rate limits before admission.
    pub fn observe(
        &mut self,
        advertised: &[u8],
        locator: A,
        now_ms: u64,
        lifetime_ms: u64,
    ) -> Result<(), DiscoveryError> {
        if advertised.len() != PEER_ID_LEN {
            return Err(DiscoveryError::InvalidIdentity);
        }
        if advertised == self.local.as_bytes() {
            return Err(DiscoveryError::SelfIdentity);
        }
        let peer = self
            .trusted
            .iter()
            .copied()
            .find(|p| advertised == p.as_bytes())
            .ok_or(DiscoveryError::UntrustedIdentity)?;
        self.record(peer, locator, now_ms, lifetime_ms, None)
    }

    /// Like `observe`, but admits an identity only while the local trust store authorizes
    /// sessions with it. Advertised bytes are matched before any key decoding.
    pub fn observe_trusted<const M: usize>(
        &mut self,
        store: &TrustStore<M>,
        advertised: &[u8],
        locator: A,
        now_ms: u64,
        lifetime_ms: u64,
    ) -> Result<(), DiscoveryError> {
        if advertised.len() != PEER_ID_LEN {
            return Err(DiscoveryError::InvalidIdentity);
        }
        if advertised == self.local.as_bytes() {
            return Err(DiscoveryError::SelfIdentity);
        }
        let peer = store
            .admitted(advertised)
            .ok_or(DiscoveryError::UntrustedIdentity)?;
        self.record(peer, locator, now_ms, lifetime_ms, None)
    }

    /// Open admission (IM-0035): any well-formed identity is a hint, whether
    /// or not anybody trusts it. The bounds are what keep this safe: `per_peer`
    /// locators per identity and `N` hints in total. A full book replaces the
    /// hint that expires first, but never one that `keep` protects (for
    /// example identities in the local trust store). The caller still enforces
    /// the adapter's scope and rate limits; a hint proves nothing about the
    /// identity, the session handshake does.
    pub fn observe_open(
        &mut self,
        advertised: &[u8],
        locator: A,
        now_ms: u64,
        lifetime_ms: u64,
        keep: &dyn Fn(&PeerId) -> bool,
    ) -> Result<(), DiscoveryError> {
        if advertised.len() != PEER_ID_LEN {
            return Err(DiscoveryError::InvalidIdentity);
        }
        if advertised == self.local.as_bytes() {
            return Err(DiscoveryError::SelfIdentity);
        }
        let peer = PeerId::decode(advertised).map_err(|_| DiscoveryError::InvalidIdentity)?;
        self.record(peer, locator, now_ms, lifetime_ms, Some(keep))
    }

    /// Drops hints for identities the store no longer authorizes and returns how many were
    /// removed. Call after any trust change; routes built from hints follow at their next
    /// reconciliation.
    pub fn prune_untrusted<const M: usize>(&mut self, store: &TrustStore<M>) -> usize {
        let mut removed = 0;
        for entry in &mut self.entries {
            if entry.as_ref().is_some_and(|e| !store.admits(&e.peer)) {
                *entry = None;
                removed += 1;
            }
        }
        removed
    }

    /// Active hints restricted to identities the store currently authorizes.
    pub fn trusted_candidates<'s, const M: usize>(
        &'s self,
        store: &'s TrustStore<M>,
        now_ms: u64,
    ) -> impl Iterator<Item = &'s Candidate<A>> {
        self.active(now_ms).filter(move |e| store.admits(&e.peer))
    }

    fn record(
        &mut self,
        peer: PeerId,
        locator: A,
        now_ms: u64,
        lifetime_ms: u64,
        keep: Option<&dyn Fn(&PeerId) -> bool>,
    ) -> Result<(), DiscoveryError> {
        if lifetime_ms == 0 || self.max_lifetime == 0 {
            return Err(DiscoveryError::InvalidLifetime);
        }
        let expires_at = now_ms
            .checked_add(lifetime_ms.min(self.max_lifetime))
            .ok_or(DiscoveryError::InvalidLifetime)?;
        self.expire(now_ms)?;
        if let Some(entry) = self
            .entries
            .iter_mut()
            .flatten()
            .find(|e| e.peer == peer && e.locator == locator)
        {
            entry.expires_at = expires_at;
            return Ok(());
        }
        if self
            .entries
            .iter()
            .flatten()
            .filter(|e| e.peer == peer)
            .count()
            >= self.per_peer
        {
            return Err(DiscoveryError::PeerCapacity);
        }
        let index = match self.entries.iter().position(|e| e.is_none()) {
            Some(index) => index,
            None => {
                // Open admission replaces the hint that expires first.
                let keep = keep.ok_or(DiscoveryError::Capacity)?;
                self.entries
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| e.as_ref().is_some_and(|e| !keep(&e.peer)))
                    .min_by_key(|(_, e)| e.as_ref().map_or(u64::MAX, |e| e.expires_at))
                    .map(|(i, _)| i)
                    .ok_or(DiscoveryError::Capacity)?
            }
        };
        let slot = &mut self.entries[index];
        *slot = Some(Candidate {
            peer,
            locator,
            expires_at,
        });
        Ok(())
    }

    pub fn expire(&mut self, now_ms: u64) -> Result<usize, DiscoveryError> {
        if now_ms < self.last_now {
            return Err(DiscoveryError::ClockRegression);
        }
        self.last_now = now_ms;
        let mut removed = 0;
        for entry in &mut self.entries {
            if entry.as_ref().is_some_and(|e| now_ms >= e.expires_at) {
                *entry = None;
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Unauthenticated hints that are still valid at the supplied monotonic time.
    pub fn active(&self, now_ms: u64) -> impl Iterator<Item = &Candidate<A>> {
        self.entries
            .iter()
            .flatten()
            .filter(move |e| now_ms >= self.last_now && now_ms < e.expires_at)
    }

    pub fn candidates(&self, peer: PeerId, now_ms: u64) -> impl Iterator<Item = &Candidate<A>> {
        self.entries
            .iter()
            .flatten()
            .filter(move |e| now_ms >= self.last_now && now_ms < e.expires_at && e.peer == peer)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use im_core::identity::IdentityKey;

    fn peer(seed: u8) -> PeerId {
        IdentityKey::from_seed(&[seed; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    }

    #[test]
    fn one_peer_multiple_locators_and_refresh() {
        let local = peer(1);
        let remote = peer(2);
        let allowed = [remote];
        let mut book = Discovery::<u32, 3>::new(local, &allowed, 2, 100);
        book.observe(remote.as_bytes(), 10, 0, 1000).unwrap();
        book.observe(remote.as_bytes(), 20, 1, 100).unwrap();
        book.observe(remote.as_bytes(), 10, 50, 100).unwrap();
        assert_eq!(book.candidates(remote, 50).count(), 2);
        assert_eq!(book.active(50).count(), 2);
        assert_eq!(book.candidates(remote, 101).count(), 1);
        assert_eq!(book.candidates(remote, 150).count(), 0);
        assert_eq!(book.active(150).count(), 0);
    }

    #[test]
    fn unknown_and_self_are_not_admitted() {
        let local = peer(1);
        let remote = peer(2);
        let allowed = [remote];
        let mut book = Discovery::<u32, 1>::new(local, &allowed, 1, 100);
        assert_eq!(
            book.observe(peer(3).as_bytes(), 10, 0, 10),
            Err(DiscoveryError::UntrustedIdentity)
        );
        assert_eq!(
            book.observe(local.as_bytes(), 10, 0, 10),
            Err(DiscoveryError::SelfIdentity)
        );
        assert_eq!(
            book.observe(&[0; 37], 10, 0, 10),
            Err(DiscoveryError::InvalidIdentity)
        );
        assert!(book.observe(remote.as_bytes(), 10, 0, 10).is_ok());
    }

    #[test]
    fn bounded_per_peer_and_global_capacity() {
        let (a, b) = (peer(2), peer(3));
        let allowed = [a, b];
        let mut book = Discovery::<u32, 2>::new(peer(1), &allowed, 1, 100);
        book.observe(a.as_bytes(), 1, 0, 10).unwrap();
        assert_eq!(
            book.observe(a.as_bytes(), 2, 0, 10),
            Err(DiscoveryError::PeerCapacity)
        );
        book.observe(b.as_bytes(), 1, 0, 10).unwrap();
        assert_eq!(book.candidates(a, 0).count(), 1);
        let mut full = Discovery::<u32, 1>::new(peer(1), &allowed, 2, 100);
        full.observe(a.as_bytes(), 1, 0, 10).unwrap();
        assert_eq!(
            full.observe(b.as_bytes(), 2, 0, 10),
            Err(DiscoveryError::Capacity)
        );
        assert!(full.observe(b.as_bytes(), 2, 10, 10).is_ok());
    }

    #[test]
    fn time_and_lifetime_are_bounded() {
        let remote = peer(2);
        let allowed = [remote];
        let mut book = Discovery::<u32, 1>::new(peer(1), &allowed, 1, 10);
        assert_eq!(
            book.observe(remote.as_bytes(), 1, 10, 0),
            Err(DiscoveryError::InvalidLifetime)
        );
        assert_eq!(
            book.observe(remote.as_bytes(), 1, u64::MAX, 1),
            Err(DiscoveryError::InvalidLifetime)
        );
        book.observe(remote.as_bytes(), 1, 10, 100).unwrap();
        assert_eq!(book.expire(9), Err(DiscoveryError::ClockRegression));
        assert_eq!(book.candidates(remote, 9).count(), 0);
        assert_eq!(book.active(9).count(), 0);
        assert_eq!(book.expire(19), Ok(0));
        assert_eq!(book.expire(20), Ok(1));
    }

    #[test]
    fn trust_store_admission_follows_local_decisions() {
        use im_core::trust::{Caps, Introduction};

        let local = peer(1);
        let (remote, other, third) = (peer(2), peer(3), peer(4));
        let mut store = TrustStore::<4>::new(local);
        let mut book = Discovery::<u32, 4>::new(local, &[], 2, 100);
        assert_eq!(
            book.observe_trusted(&store, remote.as_bytes(), 1, 0, 50),
            Err(DiscoveryError::UntrustedIdentity)
        );
        assert_eq!(
            book.observe_trusted(&store, local.as_bytes(), 1, 0, 50),
            Err(DiscoveryError::SelfIdentity)
        );
        assert_eq!(
            book.observe_trusted(&store, &[0; 5], 1, 0, 50),
            Err(DiscoveryError::InvalidIdentity)
        );
        store.trust_verified(remote, Caps::MESSAGE).unwrap();
        book.observe_trusted(&store, remote.as_bytes(), 1, 0, 50)
            .unwrap();
        store.trust_verified(other, Caps::RELAY).unwrap();
        assert_eq!(
            book.observe_trusted(&store, other.as_bytes(), 1, 0, 50),
            Err(DiscoveryError::UntrustedIdentity)
        );
        assert_eq!(book.trusted_candidates(&store, 10).count(), 1);

        store.block(remote).unwrap();
        assert_eq!(book.trusted_candidates(&store, 10).count(), 0);
        assert_eq!(book.active(10).count(), 1);
        assert_eq!(book.prune_untrusted(&store), 1);
        assert_eq!(book.active(10).count(), 0);
        assert_eq!(
            book.observe_trusted(&store, remote.as_bytes(), 1, 11, 50),
            Err(DiscoveryError::UntrustedIdentity)
        );

        let introducer = IdentityKey::from_seed(&[5; 32]).unwrap();
        store
            .trust_verified(
                introducer.peer_id().unwrap(),
                Caps::MESSAGE.union(Caps::INTRODUCE),
            )
            .unwrap();
        let statement = Introduction::create(&introducer, third, Caps::MESSAGE, 100).unwrap();
        store.accept_introduction(&statement, 0).unwrap();
        book.observe_trusted(&store, third.as_bytes(), 7, 12, 50)
            .unwrap();
        assert_eq!(book.trusted_candidates(&store, 20).count(), 1);
        store.advance(101).unwrap();
        assert_eq!(book.trusted_candidates(&store, 20).count(), 0);
        assert_eq!(book.prune_untrusted(&store), 1);
    }

    #[test]
    fn open_admission_takes_unknown_identities_within_bounds() {
        let local = peer(1);
        let none = |_: &PeerId| false;
        let mut book = Discovery::<u32, 8>::new(local, &[], 2, 1000);
        book.observe_open(peer(2).as_bytes(), 10, 0, 100, &none)
            .unwrap();
        assert_eq!(book.candidates(peer(2), 1).count(), 1);
        assert_eq!(
            book.observe_open(local.as_bytes(), 10, 0, 100, &none),
            Err(DiscoveryError::SelfIdentity)
        );
        assert_eq!(
            book.observe_open(&[1, 2, 3], 10, 0, 100, &none),
            Err(DiscoveryError::InvalidIdentity)
        );
        let mut bad = *peer(3).as_bytes();
        bad[5] ^= 0xFF;
        bad[6] ^= 0xFF;
        let _ = book.observe_open(&bad, 10, 0, 100, &none);
        // One identity cannot take more than its share of locators.
        book.observe_open(peer(2).as_bytes(), 11, 0, 100, &none)
            .unwrap();
        assert_eq!(
            book.observe_open(peer(2).as_bytes(), 12, 0, 100, &none),
            Err(DiscoveryError::PeerCapacity)
        );
    }

    #[test]
    fn a_full_book_replaces_the_oldest_unprotected_hint() {
        let local = peer(1);
        let protected = peer(2);
        let keep = move |p: &PeerId| *p == protected;
        let mut book = Discovery::<u32, 3>::new(local, &[], 1, 1000);
        book.observe_open(protected.as_bytes(), 1, 0, 50, &keep)
            .unwrap();
        book.observe_open(peer(3).as_bytes(), 2, 0, 200, &keep)
            .unwrap();
        book.observe_open(peer(4).as_bytes(), 3, 0, 300, &keep)
            .unwrap();
        // The protected hint expires first but stays; peer 3 goes.
        book.observe_open(peer(5).as_bytes(), 4, 1, 400, &keep)
            .unwrap();
        assert_eq!(book.candidates(protected, 2).count(), 1);
        assert_eq!(book.candidates(peer(3), 2).count(), 0);
        assert_eq!(book.candidates(peer(5), 2).count(), 1);
        // With everything protected, nothing is replaced.
        let all = |_: &PeerId| true;
        assert_eq!(
            book.observe_open(peer(6).as_bytes(), 5, 2, 100, &all),
            Err(DiscoveryError::Capacity)
        );
        // The closed policy keeps its strict behaviour.
        assert_eq!(
            book.observe(peer(7).as_bytes(), 6, 3, 100),
            Err(DiscoveryError::UntrustedIdentity)
        );
    }
}
