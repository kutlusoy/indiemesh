//! Bounded local transport observations, not end-to-end RTT or delivery metrics.

use std::time::{Duration, Instant};

const SAMPLE_TTL: Duration = Duration::from_secs(30);
const MIN_SAMPLE_BYTES: usize = 256;
const MIN_SAMPLES: u8 = 2;
const EXPLORE_INTERVAL: u8 = 4;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Quality {
    pub handshake_us: u64,
    pub sent_records: u64,
    pub received_records: u64,
    pub sent_bytes: u64,
    pub received_bytes: u64,
    pub send_errors: u64,
    pub receive_errors: u64,
    pub idle_timeouts: u64,
    pub recent_write_us_per_kib: Option<u64>,
}

#[derive(Default)]
pub(crate) struct Observations {
    counters: Quality,
    estimate: Option<u64>,
    samples: u8,
    sampled_at: Option<Instant>,
}

impl Observations {
    pub(crate) fn new(handshake: Duration) -> Self {
        Self {
            counters: Quality {
                handshake_us: u64::try_from(handshake.as_micros()).unwrap_or(u64::MAX),
                ..Quality::default()
            },
            ..Self::default()
        }
    }

    pub(crate) fn sent(&mut self, bytes: usize, elapsed: Duration, now: Instant) {
        self.counters.sent_records = self.counters.sent_records.saturating_add(1);
        self.counters.sent_bytes = self.counters.sent_bytes.saturating_add(bytes as u64);
        if bytes < MIN_SAMPLE_BYTES {
            return;
        }
        let cost = elapsed.as_micros().max(1).saturating_mul(1024) / bytes as u128;
        let cost = u64::try_from(cost.max(1)).unwrap_or(u64::MAX);
        if !self.fresh(now) {
            self.estimate = None;
            self.samples = 0;
        }
        self.estimate = Some(match self.estimate {
            Some(old) => ((u128::from(old) * 3 + u128::from(cost)) / 4) as u64,
            None => cost,
        });
        self.samples = self.samples.saturating_add(1);
        self.sampled_at = Some(now);
    }

    pub(crate) fn received(&mut self, bytes: usize) {
        self.counters.received_records = self.counters.received_records.saturating_add(1);
        self.counters.received_bytes = self.counters.received_bytes.saturating_add(bytes as u64);
    }

    pub(crate) fn send_error(&mut self) {
        self.counters.send_errors = self.counters.send_errors.saturating_add(1);
        self.estimate = None;
        self.samples = 0;
    }

    pub(crate) fn receive_error(&mut self, idle: bool) {
        if idle {
            self.counters.idle_timeouts = self.counters.idle_timeouts.saturating_add(1);
        } else {
            self.counters.receive_errors = self.counters.receive_errors.saturating_add(1);
        }
    }

    fn fresh(&self, now: Instant) -> bool {
        self.sampled_at
            .and_then(|at| now.checked_duration_since(at))
            .is_some_and(|age| age < SAMPLE_TTL)
    }

    pub(crate) fn snapshot(&self, now: Instant) -> Quality {
        let mut counters = self.counters;
        if self.samples >= MIN_SAMPLES && self.fresh(now) {
            counters.recent_write_us_per_kib = self.estimate;
        }
        counters
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Candidate {
    pub(crate) cost: Option<u64>,
}

pub(crate) struct Selector<const N: usize> {
    cursor: usize,
    turn: u8,
}

impl<const N: usize> Selector<N> {
    pub(crate) const fn new() -> Self {
        Self { cursor: 0, turn: 0 }
    }

    pub(crate) fn choose(
        &mut self,
        candidates: [Option<Candidate>; N],
        preferred: bool,
    ) -> Option<usize> {
        if preferred {
            self.turn = (self.turn + 1) % EXPLORE_INTERVAL;
            if self.turn != 0 {
                let best = candidates
                    .iter()
                    .enumerate()
                    .filter_map(|(index, candidate)| Some((index, candidate.as_ref()?.cost?)))
                    .min_by_key(|(_, cost)| *cost);
                if let Some((index, _)) = best {
                    return Some(index);
                }
            }
        }
        for _ in 0..N {
            let index = self.cursor;
            self.cursor = (index + 1) % N;
            if candidates[index].is_some() {
                return Some(index);
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_samples_expire_and_idle_reads_are_not_failures() {
        let now = Instant::now();
        let mut observations = Observations::default();
        observations.sent(32, Duration::from_micros(1), now);
        observations.sent(1024, Duration::from_micros(100), now);
        assert_eq!(observations.snapshot(now).recent_write_us_per_kib, None);
        observations.sent(1024, Duration::from_micros(200), now);
        observations.received(42);
        observations.receive_error(true);
        assert_eq!(
            observations.snapshot(now).recent_write_us_per_kib,
            Some(125)
        );
        let snapshot = observations.snapshot(now);
        assert_eq!(snapshot.sent_bytes, 2080);
        assert_eq!(snapshot.received_bytes, 42);
        assert_eq!(snapshot.idle_timeouts, 1);
        assert_eq!(snapshot.receive_errors, 0);
        assert_eq!(
            observations
                .snapshot(now + SAMPLE_TTL)
                .recent_write_us_per_kib,
            None
        );
        observations.sent(1024, Duration::from_micros(50), now + SAMPLE_TTL);
        assert_eq!(
            observations
                .snapshot(now + SAMPLE_TTL)
                .recent_write_us_per_kib,
            None
        );
        observations.send_error();
        assert_eq!(observations.snapshot(now + SAMPLE_TTL).send_errors, 1);
    }

    #[test]
    fn preferred_selection_explores_every_fourth_request() {
        let mut selector = Selector::<4>::new();
        let candidates = [
            Some(Candidate { cost: Some(50) }),
            None,
            Some(Candidate { cost: Some(10) }),
            Some(Candidate { cost: None }),
        ];
        for expected in [2, 2, 2, 0, 2, 2, 2, 2, 2, 2, 2, 3] {
            assert_eq!(selector.choose(candidates, true), Some(expected));
        }
        assert_eq!(selector.choose([None; 4], true), None);
        let mut selector = Selector::<4>::new();
        let unknown = [Some(Candidate { cost: None }); 4];
        for index in 0..4 {
            assert_eq!(selector.choose(unknown, true), Some(index));
        }
    }
}
