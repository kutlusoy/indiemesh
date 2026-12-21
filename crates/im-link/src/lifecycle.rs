use std::time::{Duration, Instant};

pub mod routes;

pub const MAX_RECORDS: u64 = 1 << 20;
const MAX_DURATION: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Stats {
    pub established: Instant,
    pub sent: u64,
    pub received: u64,
}

impl Stats {
    pub fn new() -> Self {
        Self {
            established: Instant::now(),
            sent: 0,
            received: 0,
        }
    }

    pub fn record_sent(&mut self) {
        self.sent = self.sent.saturating_add(1);
    }

    pub fn record_received(&mut self) {
        self.received = self.received.saturating_add(1);
    }
}

impl Default for Stats {
    fn default() -> Self {
        Self::new()
    }
}

/// Implementations must expose only fully authenticated, independently keyed links.
/// Binding includes both identities and, where applicable, the TLS certificate and role.
pub trait Association: Sized {
    type Binding: Copy + Eq;
    type Error;

    fn binding(&self) -> Self::Binding;
    fn stats(&self) -> Stats;
    fn is_open(&self) -> bool;
    fn send(&mut self, data: &[u8], timeout: Duration) -> Result<(), Self::Error>;
    fn receive(&mut self, output: &mut [u8], timeout: Duration) -> Result<usize, Self::Error>;
    /// Only errors that leave framing and cryptographic state intact may be retried.
    fn receive_error_is_retryable(&self, _error: &Self::Error) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub renew_after: Duration,
    pub expire_after: Duration,
    pub renew_records: u64,
    pub expire_records: u64,
    pub connect_timeout: Duration,
    pub retry_initial: Duration,
    pub retry_max: Duration,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            renew_after: Duration::from_secs(30 * 60),
            expire_after: Duration::from_secs(60 * 60),
            renew_records: MAX_RECORDS / 2,
            expire_records: MAX_RECORDS,
            connect_timeout: Duration::from_secs(10),
            retry_initial: Duration::from_secs(1),
            retry_max: Duration::from_secs(30),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigError {
    InvalidPolicy,
    InvalidInitial,
}

impl Policy {
    fn validate(self) -> Result<Self, ConfigError> {
        if self.renew_after.is_zero()
            || self.expire_after <= self.renew_after
            || self.expire_after > MAX_DURATION
            || self.renew_records == 0
            || self.expire_records <= self.renew_records
            || self.expire_records > MAX_RECORDS
            || self.connect_timeout.is_zero()
            || self.connect_timeout > MAX_DURATION
            || self.retry_initial.is_zero()
            || self.retry_max < self.retry_initial
            || self.retry_max > MAX_DURATION
        {
            return Err(ConfigError::InvalidPolicy);
        }
        Ok(self)
    }

    fn expired(self, stats: Stats, now: Instant) -> bool {
        stats.established > now
            || now.saturating_duration_since(stats.established) >= self.expire_after
            || stats.sent >= self.expire_records
            || stats.received >= self.expire_records
    }

    fn due(self, stats: Stats, now: Instant) -> bool {
        now.saturating_duration_since(stats.established) >= self.renew_after
            || stats.sent >= self.renew_records
            || stats.received >= self.renew_records
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    Healthy,
    DrainRequired,
    Backoff(Duration),
    Connected,
    Replaced,
}

#[derive(Debug, Eq, PartialEq)]
pub enum ReconnectError<E> {
    Connect(E),
    Binding,
    NotFresh,
    Deadline,
}

#[derive(Debug, Eq, PartialEq)]
pub enum IoError<E> {
    Disconnected,
    Expired,
    InvalidTimeout,
    Transport(E),
}

/// Poll-driven lifecycle of one association, with no automatic application replay.
/// The connector is provided by the caller and must enforce its supplied time budget.
pub struct Managed<L: Association> {
    binding: L::Binding,
    policy: Policy,
    active: Option<L>,
    retry: Option<(Instant, Duration)>,
    next_delay: Duration,
}

impl<L: Association> Managed<L> {
    pub fn new(initial: L, policy: Policy) -> Result<Self, ConfigError> {
        let policy = policy.validate()?;
        if !initial.is_open() || policy.expired(initial.stats(), Instant::now()) {
            return Err(ConfigError::InvalidInitial);
        }
        Ok(Self {
            binding: initial.binding(),
            policy,
            active: Some(initial),
            retry: None,
            next_delay: policy.retry_initial,
        })
    }

    /// Provision a pinned binding before the first authenticated connection.
    pub fn disconnected(binding: L::Binding, policy: Policy) -> Result<Self, ConfigError> {
        let policy = policy.validate()?;
        Ok(Self {
            binding,
            policy,
            active: None,
            retry: None,
            next_delay: policy.retry_initial,
        })
    }

    /// Retire the current association without discarding its binding or retry history.
    pub fn disconnect(&mut self) {
        self.active = None;
    }

    pub fn binding(&self) -> L::Binding {
        self.binding
    }

    pub fn is_open(&self) -> bool {
        self.active.as_ref().is_some_and(|link| {
            link.is_open() && !self.policy.expired(link.stats(), Instant::now())
        })
    }

    pub fn stats(&self) -> Option<Stats> {
        self.active.as_ref().map(Association::stats)
    }

    fn retire_expired(&mut self, now: Instant) -> bool {
        if self
            .active
            .as_ref()
            .is_some_and(|link| !link.is_open() || self.policy.expired(link.stats(), now))
        {
            self.active = None;
            true
        } else {
            false
        }
    }

    fn failed(&mut self, now: Instant) {
        self.retry = Some((now, self.next_delay));
        self.next_delay = self.next_delay.saturating_mul(2).min(self.policy.retry_max);
    }

    /// The caller sets drained only after coordinating application delivery with its peer.
    /// A failed replacement retains the previous association only while it is still valid.
    pub fn maintain<F>(
        &mut self,
        drained: bool,
        connect: F,
    ) -> Result<Status, ReconnectError<L::Error>>
    where
        F: FnOnce(Duration) -> Result<L, L::Error>,
    {
        let now = Instant::now();
        self.retire_expired(now);
        if let Some(link) = self.active.as_ref() {
            if !self.policy.due(link.stats(), now) {
                return Ok(Status::Healthy);
            }
            if !drained {
                return Ok(Status::DrainRequired);
            }
        }
        if let Some((start, delay)) = self.retry {
            let remaining = delay.saturating_sub(now.saturating_duration_since(start));
            if !remaining.is_zero() {
                return Ok(Status::Backoff(remaining));
            }
        }
        let started = Instant::now();
        let candidate = connect(self.policy.connect_timeout);
        let finished = Instant::now();
        self.retire_expired(finished);
        let result = match candidate {
            Err(error) => Err(ReconnectError::Connect(error)),
            Ok(_) if finished.saturating_duration_since(started) >= self.policy.connect_timeout => {
                Err(ReconnectError::Deadline)
            }
            Ok(link) if link.binding() != self.binding => Err(ReconnectError::Binding),
            Ok(link) => {
                let stats = link.stats();
                if !link.is_open()
                    || stats.established < started
                    || stats.sent != 0
                    || stats.received != 0
                    || self.policy.expired(stats, finished)
                {
                    Err(ReconnectError::NotFresh)
                } else {
                    Ok(link)
                }
            }
        };
        match result {
            Ok(link) => {
                let replaced = self.active.replace(link).is_some();
                self.retry = None;
                self.next_delay = self.policy.retry_initial;
                Ok(if replaced {
                    Status::Replaced
                } else {
                    Status::Connected
                })
            }
            Err(error) => {
                self.failed(finished);
                Err(error)
            }
        }
    }

    fn io_timeout(&mut self, timeout: Duration) -> Result<Duration, IoError<L::Error>> {
        let now = Instant::now();
        if self.retire_expired(now) {
            return Err(IoError::Expired);
        }
        let link = self.active.as_ref().ok_or(IoError::Disconnected)?;
        if timeout.is_zero() {
            return Err(IoError::InvalidTimeout);
        }
        Ok(timeout.min(
            self.policy
                .expire_after
                .saturating_sub(now.saturating_duration_since(link.stats().established)),
        ))
    }

    pub fn send(&mut self, data: &[u8], timeout: Duration) -> Result<(), IoError<L::Error>> {
        let timeout = self.io_timeout(timeout)?;
        let link = self.active.as_mut().ok_or(IoError::Disconnected)?;
        if let Err(error) = link.send(data, timeout) {
            self.active = None;
            return Err(IoError::Transport(error));
        }
        let stats = link.stats();
        let now = Instant::now();
        if now.saturating_duration_since(stats.established) >= self.policy.expire_after {
            self.active = None;
            return Err(IoError::Expired);
        }
        self.retire_expired(now);
        Ok(())
    }

    pub fn receive(
        &mut self,
        output: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, IoError<L::Error>> {
        output.fill(0);
        let timeout = self.io_timeout(timeout)?;
        let link = self.active.as_mut().ok_or(IoError::Disconnected)?;
        let n = match link.receive(output, timeout) {
            Ok(n) => n,
            Err(error) => {
                let retryable = link.is_open() && link.receive_error_is_retryable(&error);
                output.fill(0);
                if retryable {
                    if self.retire_expired(Instant::now()) {
                        return Err(IoError::Expired);
                    }
                } else {
                    self.active = None;
                }
                return Err(IoError::Transport(error));
            }
        };
        let stats = link.stats();
        let now = Instant::now();
        if now.saturating_duration_since(stats.established) >= self.policy.expire_after {
            self.active = None;
            output.fill(0);
            return Err(IoError::Expired);
        }
        self.retire_expired(now);
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::Cell, rc::Rc};

    const WAIT: Duration = Duration::from_secs(2);

    struct Fake {
        binding: (u8, u8),
        stats: Stats,
        alive: Rc<Cell<bool>>,
        fail: bool,
    }

    impl Fake {
        fn new(binding: (u8, u8)) -> Self {
            Self {
                binding,
                stats: Stats::new(),
                alive: Rc::new(Cell::new(true)),
                fail: false,
            }
        }
    }

    impl Drop for Fake {
        fn drop(&mut self) {
            self.alive.set(false);
        }
    }

    impl Association for Fake {
        type Binding = (u8, u8);
        type Error = u8;

        fn binding(&self) -> Self::Binding {
            self.binding
        }
        fn stats(&self) -> Stats {
            self.stats
        }
        fn is_open(&self) -> bool {
            self.alive.get()
        }
        fn send(&mut self, _: &[u8], _: Duration) -> Result<(), u8> {
            if self.fail {
                return Err(1);
            }
            self.stats.record_sent();
            Ok(())
        }
        fn receive(&mut self, output: &mut [u8], _: Duration) -> Result<usize, u8> {
            if self.fail {
                return Err(1);
            }
            self.stats.record_received();
            output[0] = 7;
            Ok(1)
        }
    }

    fn policy() -> Policy {
        Policy {
            renew_records: 1,
            expire_records: 3,
            ..Policy::default()
        }
    }

    #[test]
    fn replacement_is_make_before_break_after_drain() {
        let old = Fake::new((1, 2));
        let alive = old.alive.clone();
        let mut managed = Managed::new(old, policy()).unwrap();
        assert_eq!(
            managed.maintain(true, |_| panic!("healthy")),
            Ok(Status::Healthy)
        );
        managed.send(b"one", WAIT).unwrap();
        assert_eq!(
            managed.maintain(false, |_| panic!("not drained")),
            Ok(Status::DrainRequired)
        );
        assert!(alive.get());
        assert_eq!(
            managed.maintain(true, |_| {
                assert!(alive.get());
                Ok(Fake::new((1, 2)))
            }),
            Ok(Status::Replaced)
        );
        assert!(!alive.get());
        assert_eq!(managed.stats().unwrap().sent, 0);
        managed.send(b"two", WAIT).unwrap();
    }

    #[test]
    fn wrong_binding_keeps_old_and_backoff_is_bounded() {
        let mut managed = Managed::new(Fake::new((1, 2)), policy()).unwrap();
        managed.send(b"one", WAIT).unwrap();
        assert_eq!(
            managed.maintain(true, |_| Ok(Fake::new((3, 2)))),
            Err(ReconnectError::Binding)
        );
        assert!(managed.is_open());
        assert!(matches!(
            managed.maintain(true, |_| panic!("backoff")),
            Ok(Status::Backoff(_))
        ));
        for expected in [2, 4, 8, 16, 30, 30] {
            let (start, delay) = managed.retry.unwrap();
            managed.retry = Some((start.checked_sub(delay).unwrap(), delay));
            assert_eq!(
                managed.maintain(true, |_| Err(1)),
                Err(ReconnectError::Connect(1))
            );
            assert_eq!(managed.retry.unwrap().1, Duration::from_secs(expected));
        }
    }

    #[test]
    fn rejects_previously_used_replacement_and_expires_old() {
        let mut managed = Managed::new(Fake::new((1, 2)), policy()).unwrap();
        managed.send(b"one", WAIT).unwrap();
        assert_eq!(
            managed.maintain(true, |_| {
                let mut used = Fake::new((1, 2));
                used.stats.record_sent();
                Ok(used)
            }),
            Err(ReconnectError::NotFresh)
        );
        managed.send(b"two", WAIT).unwrap();
        managed.send(b"three", WAIT).unwrap();
        assert!(!managed.is_open());
        assert_eq!(managed.send(b"four", WAIT), Err(IoError::Disconnected));
        let (start, delay) = managed.retry.unwrap();
        managed.retry = Some((start.checked_sub(delay).unwrap(), delay));
        assert_eq!(
            managed.maintain(false, |_| Ok(Fake::new((1, 2)))),
            Ok(Status::Connected)
        );
        assert_eq!(managed.stats().unwrap().sent, 0);
    }

    #[test]
    fn age_expiry_drops_old_even_without_drain() {
        let old = Fake::new((1, 2));
        let alive = old.alive.clone();
        let mut managed = Managed::new(old, policy()).unwrap();
        let stats = &mut managed.active.as_mut().unwrap().stats;
        stats.established = stats
            .established
            .checked_sub(policy().expire_after)
            .unwrap();
        assert!(!managed.is_open());
        assert_eq!(
            managed.maintain(false, |_| {
                assert!(!alive.get());
                Err(1)
            }),
            Err(ReconnectError::Connect(1))
        );
        assert!(!managed.is_open());
    }

    #[test]
    fn failed_io_does_not_retry_payload() {
        let mut old = Fake::new((1, 2));
        old.fail = true;
        let alive = old.alive.clone();
        let mut managed = Managed::new(old, policy()).unwrap();
        assert_eq!(managed.send(b"ambiguous", WAIT), Err(IoError::Transport(1)));
        assert!(!alive.get());
        assert_eq!(
            managed.maintain(false, |_| Ok(Fake::new((1, 2)))),
            Ok(Status::Connected)
        );
        assert_eq!(managed.stats().unwrap().sent, 0);
    }

    #[test]
    fn rejects_invalid_policy_and_aged_initial() {
        assert!(matches!(
            Managed::new(
                Fake::new((1, 2)),
                Policy {
                    renew_records: 0,
                    ..policy()
                }
            ),
            Err(ConfigError::InvalidPolicy)
        ));
        let mut old = Fake::new((1, 2));
        old.stats.sent = policy().expire_records;
        assert!(matches!(
            Managed::new(old, policy()),
            Err(ConfigError::InvalidInitial)
        ));
    }
    #[test]
    fn receive_preflight_failures_clear_previous_output() {
        let mut managed = Managed::new(Fake::new((1, 2)), policy()).unwrap();
        let mut output = [0xff; 4];
        assert_eq!(
            managed.receive(&mut output, Duration::ZERO),
            Err(IoError::InvalidTimeout)
        );
        assert_eq!(output, [0; 4]);
        assert!(managed.is_open());
        assert_eq!(managed.receive(&mut output, WAIT), Ok(1));
        assert_eq!(output, [7, 0, 0, 0]);
        managed.disconnect();
        assert_eq!(
            managed.receive(&mut output, WAIT),
            Err(IoError::Disconnected)
        );
        assert_eq!(output, [0; 4]);
    }

    #[test]
    fn receive_budget_also_retires_both_directions() {
        let mut managed = Managed::new(Fake::new((1, 2)), policy()).unwrap();
        let mut out = [0; 1];
        for _ in 0..3 {
            assert_eq!(managed.receive(&mut out, WAIT), Ok(1));
        }
        assert!(!managed.is_open());
        assert_eq!(managed.send(b"late", WAIT), Err(IoError::Disconnected));
    }

    #[test]
    fn late_connector_cannot_replace_valid_session() {
        let mut managed = Managed::new(
            Fake::new((1, 2)),
            Policy {
                connect_timeout: Duration::from_millis(1),
                ..policy()
            },
        )
        .unwrap();
        managed.send(b"one", WAIT).unwrap();
        assert_eq!(
            managed.maintain(true, |_| {
                std::thread::sleep(Duration::from_millis(10));
                Ok(Fake::new((1, 2)))
            }),
            Err(ReconnectError::Deadline)
        );
        assert!(managed.is_open());
    }
}
