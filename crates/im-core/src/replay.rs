#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ReplayWindow {
    highest: Option<u64>,
    seen: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReplayError {
    Duplicate,
    TooOld,
}

impl ReplayWindow {
    pub const WIDTH: u64 = 64;

    pub const fn new() -> Self {
        Self {
            highest: None,
            seen: 0,
        }
    }

    /// Call only after authenticating the packet under the window's receive key.
    pub fn record_authenticated(&mut self, sequence: u64) -> Result<(), ReplayError> {
        match self.highest {
            None => {
                self.seen = 1;
                self.highest = Some(sequence);
            }
            Some(highest) if sequence > highest => {
                let advance = sequence - highest;
                self.seen = if advance >= Self::WIDTH {
                    1
                } else {
                    (self.seen << advance) | 1
                };
                self.highest = Some(sequence);
            }
            Some(highest) => {
                let offset = highest - sequence;
                if offset >= Self::WIDTH {
                    return Err(ReplayError::TooOld);
                }
                let bit = 1u64 << offset;
                if self.seen & bit != 0 {
                    return Err(ReplayError::Duplicate);
                }
                self.seen |= bit;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicates_and_accepts_reordering() {
        let mut window = ReplayWindow::new();
        assert_eq!(window.record_authenticated(100), Ok(()));
        assert_eq!(window.record_authenticated(98), Ok(()));
        assert_eq!(window.record_authenticated(101), Ok(()));
        assert_eq!(window.record_authenticated(98), Err(ReplayError::Duplicate));
        assert_eq!(
            window.record_authenticated(100),
            Err(ReplayError::Duplicate)
        );
        assert_eq!(window.record_authenticated(99), Ok(()));
    }

    #[test]
    fn window_boundaries() {
        let mut window = ReplayWindow::new();
        assert_eq!(window.record_authenticated(100), Ok(()));
        assert_eq!(window.record_authenticated(37), Ok(()));
        assert_eq!(window.record_authenticated(36), Err(ReplayError::TooOld));
        assert_eq!(window.record_authenticated(37), Err(ReplayError::Duplicate));
    }

    #[test]
    fn large_advance_discards_history() {
        let mut window = ReplayWindow::new();
        assert_eq!(window.record_authenticated(0), Ok(()));
        assert_eq!(window.record_authenticated(64), Ok(()));
        assert_eq!(window.record_authenticated(0), Err(ReplayError::TooOld));
        assert_eq!(window.record_authenticated(1), Ok(()));
    }

    #[test]
    fn sequence_does_not_wrap() {
        let mut window = ReplayWindow::new();
        assert_eq!(window.record_authenticated(u64::MAX - 1), Ok(()));
        assert_eq!(window.record_authenticated(u64::MAX), Ok(()));
        assert_eq!(window.record_authenticated(0), Err(ReplayError::TooOld));
        assert_eq!(
            window.record_authenticated(u64::MAX),
            Err(ReplayError::Duplicate)
        );
    }

    #[test]
    fn rejections_leave_state_unchanged() {
        let mut window = ReplayWindow::new();
        window.record_authenticated(100).unwrap();
        let before = window;
        assert_eq!(
            window.record_authenticated(100),
            Err(ReplayError::Duplicate)
        );
        assert_eq!(window.record_authenticated(1), Err(ReplayError::TooOld));
        assert_eq!(window, before);
    }

    #[test]
    fn agrees_with_reference_model() {
        let mut window = ReplayWindow::new();
        let mut received = [false; 512];
        let mut highest = 0u64;
        let mut state = 0x1234_5678u64;
        for i in 0..4096 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            let ceiling = core::cmp::min(512, i / 8 + 1);
            let sequence = (state >> 32) % ceiling;
            let expected = if highest.saturating_sub(sequence) >= ReplayWindow::WIDTH {
                Err(ReplayError::TooOld)
            } else if received[sequence as usize] {
                Err(ReplayError::Duplicate)
            } else {
                highest = core::cmp::max(highest, sequence);
                received[sequence as usize] = true;
                Ok(())
            };
            assert_eq!(window.record_authenticated(sequence), expected);
        }
    }
}
