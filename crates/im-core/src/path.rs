#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathId(u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PathError {
    DuplicateLocator,
    Full,
    IdExhausted,
    UnknownPath,
    LocatorMismatch,
    ClockRegression,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Locator<A> {
    pub adapter: u32,
    pub local: A,
    pub remote: A,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Path<A> {
    id: PathId,
    locator: Locator<A>,
    observed_at: u64,
    validated: bool,
}

impl<A> Path<A> {
    pub fn id(&self) -> PathId {
        self.id
    }

    pub fn locator(&self) -> &Locator<A> {
        &self.locator
    }

    pub fn is_usable(&self, now: u64, max_age: u64) -> bool {
        self.validated && now >= self.observed_at && now - self.observed_at < max_age
    }
}

/// One table per authenticated session. Times are monotonic milliseconds.
pub struct SessionPaths<A, const N: usize> {
    paths: [Option<Path<A>>; N],
    next_id: u64,
}

impl<A: Copy + Eq, const N: usize> Default for SessionPaths<A, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<A: Copy + Eq, const N: usize> SessionPaths<A, N> {
    pub const fn new() -> Self {
        Self {
            paths: [None; N],
            next_id: 0,
        }
    }

    /// Register only after authenticated session control and local policy checks.
    pub fn add_candidate(&mut self, locator: Locator<A>, now: u64) -> Result<PathId, PathError> {
        if self.paths.iter().flatten().any(|p| p.locator == locator) {
            return Err(PathError::DuplicateLocator);
        }
        let slot = self
            .paths
            .iter_mut()
            .find(|p| p.is_none())
            .ok_or(PathError::Full)?;
        let next = self.next_id.checked_add(1).ok_or(PathError::IdExhausted)?;
        let id = PathId(self.next_id);
        *slot = Some(Path {
            id,
            locator,
            observed_at: now,
            validated: false,
        });
        self.next_id = next;
        Ok(id)
    }

    /// Call only after a fresh, session-bound proof of reachability on this locator.
    pub fn confirm_reachability(
        &mut self,
        id: PathId,
        locator: &Locator<A>,
        now: u64,
    ) -> Result<(), PathError> {
        let path = self
            .paths
            .iter_mut()
            .flatten()
            .find(|p| p.id == id)
            .ok_or(PathError::UnknownPath)?;
        if path.locator != *locator {
            return Err(PathError::LocatorMismatch);
        }
        if now < path.observed_at {
            return Err(PathError::ClockRegression);
        }
        path.validated = true;
        path.observed_at = now;
        Ok(())
    }

    pub fn remove(&mut self, id: PathId) -> Result<(), PathError> {
        let slot = self
            .paths
            .iter_mut()
            .find(|p| p.as_ref().is_some_and(|p| p.id == id))
            .ok_or(PathError::UnknownPath)?;
        *slot = None;
        Ok(())
    }

    pub fn expire(&mut self, now: u64, max_age: u64) -> usize {
        let mut removed = 0;
        for slot in &mut self.paths {
            if slot
                .as_ref()
                .is_some_and(|p| now >= p.observed_at && now - p.observed_at >= max_age)
            {
                *slot = None;
                removed += 1;
            }
        }
        removed
    }

    pub fn usable_paths(&self, now: u64, max_age: u64) -> impl Iterator<Item = &Path<A>> {
        self.paths
            .iter()
            .flatten()
            .filter(move |p| p.is_usable(now, max_age))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn locator(adapter: u32) -> Locator<[u8; 6]> {
        Locator {
            adapter,
            local: [1; 6],
            remote: [2; 6],
        }
    }

    #[test]
    fn only_confirmed_paths_are_usable() {
        let mut paths = SessionPaths::<_, 2>::new();
        let a = paths.add_candidate(locator(1), 0).unwrap();
        let b = paths.add_candidate(locator(2), 0).unwrap();
        assert_eq!(paths.usable_paths(1, 100).count(), 0);
        paths.confirm_reachability(a, &locator(1), 2).unwrap();
        assert_eq!(paths.usable_paths(2, 100).next().unwrap().id(), a);
        paths.confirm_reachability(b, &locator(2), 3).unwrap();
        assert_eq!(paths.usable_paths(3, 100).count(), 2);
    }

    #[test]
    fn native_addresses_are_scoped_by_adapter_and_local_endpoint() {
        let mut paths = SessionPaths::<_, 3>::new();
        let first = locator(1);
        let another_local = Locator {
            local: [3; 6],
            ..first
        };
        paths.add_candidate(first, 0).unwrap();
        paths.add_candidate(locator(2), 0).unwrap();
        paths.add_candidate(another_local, 0).unwrap();
        assert_eq!(
            paths.add_candidate(first, 0),
            Err(PathError::DuplicateLocator)
        );
        assert_eq!(paths.add_candidate(locator(3), 0), Err(PathError::Full));
    }

    #[test]
    fn mismatched_locator_does_not_confirm_or_refresh() {
        let mut paths = SessionPaths::<_, 1>::new();
        let a = paths.add_candidate(locator(1), 0).unwrap();
        assert_eq!(
            paths.confirm_reachability(a, &locator(2), 1),
            Err(PathError::LocatorMismatch)
        );
        assert_eq!(paths.usable_paths(1, 10).count(), 0);
        paths.confirm_reachability(a, &locator(1), 2).unwrap();
        assert_eq!(
            paths.confirm_reachability(a, &locator(2), 10),
            Err(PathError::LocatorMismatch)
        );
        assert_eq!(paths.usable_paths(12, 10).count(), 0);
    }

    #[test]
    fn expired_path_does_not_interrupt_other_paths() {
        let mut paths = SessionPaths::<_, 2>::new();
        let a = paths.add_candidate(locator(1), 0).unwrap();
        let b = paths.add_candidate(locator(2), 0).unwrap();
        paths.confirm_reachability(a, &locator(1), 1).unwrap();
        paths.confirm_reachability(b, &locator(2), 9).unwrap();
        assert_eq!(paths.expire(11, 10), 1);
        assert_eq!(paths.usable_paths(11, 10).next().unwrap().id(), b);
        assert_eq!(
            paths.confirm_reachability(a, &locator(1), 11),
            Err(PathError::UnknownPath)
        );
    }

    #[test]
    fn removed_ids_are_not_reused() {
        let mut paths = SessionPaths::<_, 1>::new();
        let old = paths.add_candidate(locator(1), 0).unwrap();
        paths.remove(old).unwrap();
        let new = paths.add_candidate(locator(1), 1).unwrap();
        assert_ne!(old, new);
        assert_eq!(
            paths.confirm_reachability(old, &locator(1), 2),
            Err(PathError::UnknownPath)
        );
        assert_eq!(paths.usable_paths(2, 10).count(), 0);
    }

    #[test]
    fn candidate_expires_without_confirmation() {
        let mut paths = SessionPaths::<_, 1>::new();
        paths.add_candidate(locator(1), 5).unwrap();
        assert_eq!(paths.expire(14, 10), 0);
        assert_eq!(paths.expire(15, 10), 1);
        assert!(paths.add_candidate(locator(2), 15).is_ok());
    }

    #[test]
    fn clock_regression_cannot_confirm_or_enable_a_path() {
        let mut paths = SessionPaths::<_, 1>::new();
        let a = paths.add_candidate(locator(1), 10).unwrap();
        assert_eq!(
            paths.confirm_reachability(a, &locator(1), 9),
            Err(PathError::ClockRegression)
        );
        paths.confirm_reachability(a, &locator(1), 11).unwrap();
        assert_eq!(paths.usable_paths(10, 100).count(), 0);
        assert_eq!(paths.usable_paths(11, 100).count(), 1);
        assert_eq!(paths.usable_paths(11, 0).count(), 0);
    }

    #[test]
    fn capacity_and_id_exhaustion_are_bounded() {
        let mut empty = SessionPaths::<_, 0>::new();
        assert_eq!(empty.add_candidate(locator(1), 0), Err(PathError::Full));
        let mut paths = SessionPaths::<_, 1>::new();
        paths.next_id = u64::MAX;
        assert_eq!(
            paths.add_candidate(locator(1), 0),
            Err(PathError::IdExhausted)
        );
        assert_eq!(paths.paths, [None]);
    }
}
