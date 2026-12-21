use std::{
    net::IpAddr,
    sync::Mutex,
    time::{Duration, Instant},
};

const SOURCES: usize = 64;

#[derive(Clone, Copy, Debug)]
pub struct Config {
    pub concurrent: usize,
    pub attempts_per_window: u32,
    pub attempts_per_source: u32,
    pub window: Duration,
    pub max_handshake: Duration,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            concurrent: 8,
            attempts_per_window: 32,
            attempts_per_source: 8,
            window: Duration::from_secs(10),
            max_handshake: Duration::from_secs(10),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Config,
    Concurrent,
    GlobalRate,
    SourceRate,
    SourcesFull,
    Unavailable,
}

#[derive(Clone, Copy)]
struct Source {
    address: IpAddr,
    count: u32,
}

struct State {
    start: Instant,
    active: usize,
    attempts: u32,
    sources: [Option<Source>; SOURCES],
}

/// Share one instance across all inbound associations served by the same node.
pub struct Admission {
    config: Config,
    state: Mutex<State>,
}

impl Default for Admission {
    fn default() -> Self {
        Self::new(Config::default()).expect("valid default admission limits")
    }
}

impl Admission {
    pub fn new(config: Config) -> Result<Self, Error> {
        if config.concurrent == 0
            || config.attempts_per_window == 0
            || config.attempts_per_source == 0
            || config.window.is_zero()
            || config.max_handshake.is_zero()
        {
            return Err(Error::Config);
        }
        Ok(Self {
            config,
            state: Mutex::new(State {
                start: Instant::now(),
                active: 0,
                attempts: 0,
                sources: [None; SOURCES],
            }),
        })
    }

    pub fn acquire(&self, source: IpAddr, timeout: Duration) -> Result<Permit<'_>, Error> {
        self.acquire_at(source, timeout, Instant::now())
    }

    fn acquire_at(
        &self,
        source: IpAddr,
        timeout: Duration,
        now: Instant,
    ) -> Result<Permit<'_>, Error> {
        if timeout.is_zero() {
            return Err(Error::Config);
        }
        let source = match source {
            IpAddr::V6(address) => address.to_ipv4_mapped().map_or(source, IpAddr::V4),
            _ => source,
        };
        let mut state = self.state.lock().map_err(|_| Error::Unavailable)?;
        if now.saturating_duration_since(state.start) >= self.config.window {
            state.start = now;
            state.attempts = 0;
            state.sources = [None; SOURCES];
        }
        if state.active >= self.config.concurrent {
            return Err(Error::Concurrent);
        }
        if state.attempts >= self.config.attempts_per_window {
            return Err(Error::GlobalRate);
        }
        let index = state
            .sources
            .iter()
            .position(|entry| entry.is_some_and(|s| s.address == source))
            .or_else(|| state.sources.iter().position(Option::is_none))
            .ok_or(Error::SourcesFull)?;
        let entry = state.sources[index].get_or_insert(Source {
            address: source,
            count: 0,
        });
        if entry.count >= self.config.attempts_per_source {
            return Err(Error::SourceRate);
        }
        entry.count += 1;
        state.attempts += 1;
        state.active += 1;
        Ok(Permit {
            admission: self,
            timeout: timeout.min(self.config.max_handshake),
        })
    }
}

/// Counts one in-flight handshake until dropped, including error paths.
/// Dropping a permit does not refund its rate-budget charge.
#[must_use]
pub struct Permit<'a> {
    admission: &'a Admission,
    timeout: Duration,
}

impl Permit<'_> {
    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        if let Ok(mut state) = self.admission.state.lock() {
            state.active -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, Ipv6Addr};

    const WAIT: Duration = Duration::from_secs(30);

    fn ip(n: u8) -> IpAddr {
        IpAddr::V4(Ipv4Addr::new(192, 0, 2, n))
    }

    fn gate() -> Admission {
        Admission::new(Config {
            concurrent: 1,
            attempts_per_window: 3,
            attempts_per_source: 2,
            ..Config::default()
        })
        .unwrap()
    }

    #[test]
    fn concurrency_is_released_but_attempts_are_not_refunded() {
        let gate = gate();
        let permit = gate.acquire(ip(1), WAIT).unwrap();
        assert_eq!(permit.timeout(), Duration::from_secs(10));
        assert!(matches!(gate.acquire(ip(2), WAIT), Err(Error::Concurrent)));
        drop(permit);
        drop(gate.acquire(ip(1), WAIT).unwrap());
        assert!(matches!(gate.acquire(ip(1), WAIT), Err(Error::SourceRate)));
        drop(gate.acquire(ip(2), WAIT).unwrap());
        assert!(matches!(gate.acquire(ip(3), WAIT), Err(Error::GlobalRate)));
    }

    #[test]
    fn mapped_ipv4_cannot_bypass_source_budget() {
        let gate = gate();
        drop(gate.acquire(ip(1), WAIT).unwrap());
        drop(gate.acquire(ip(1), WAIT).unwrap());
        let mapped = IpAddr::V6(Ipv4Addr::new(192, 0, 2, 1).to_ipv6_mapped());
        assert!(matches!(gate.acquire(mapped, WAIT), Err(Error::SourceRate)));
    }

    #[test]
    fn new_window_does_not_clear_active_permits() {
        let gate = gate();
        let start = Instant::now();
        let permit = gate.acquire_at(ip(1), WAIT, start).unwrap();
        let next = start + Duration::from_secs(11);
        assert!(matches!(
            gate.acquire_at(ip(2), WAIT, next),
            Err(Error::Concurrent)
        ));
        drop(permit);
        assert!(gate.acquire_at(ip(1), WAIT, next).is_ok());
    }

    #[test]
    fn table_capacity_fails_closed_until_window_expires() {
        let gate = Admission::new(Config {
            attempts_per_window: 100,
            ..Config::default()
        })
        .unwrap();
        let start = Instant::now();
        for n in 0..SOURCES {
            drop(gate.acquire_at(ip(n as u8), WAIT, start).unwrap());
        }
        let extra = IpAddr::V6(Ipv6Addr::LOCALHOST);
        assert!(matches!(
            gate.acquire_at(extra, WAIT, start),
            Err(Error::SourcesFull)
        ));
        assert!(gate
            .acquire_at(extra, WAIT, start + Duration::from_secs(11))
            .is_ok());
    }

    #[test]
    fn invalid_configuration_is_rejected() {
        assert!(matches!(
            Admission::new(Config {
                concurrent: 0,
                ..Config::default()
            }),
            Err(Error::Config)
        ));
        assert!(matches!(
            gate().acquire(ip(1), Duration::ZERO),
            Err(Error::Config)
        ));
    }
}
