//! A connection based carrier as a radio port (IM-Radio: direct links without a router). The
//! platform (Android GATT, a desktop BLE stack) owns the connection: it pushes every frame it
//! receives into the channel and pulls every frame the node wants to send. The queues are bounded,
//! so a stalled connection drops frames instead of growing; a closed channel ends the link.

use crate::{Error, Info, RadioPort, Received};
use std::{
    collections::VecDeque,
    io,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

/// Frames queued each way.
pub const QUEUE: usize = 64;

#[derive(Default)]
struct Shared {
    incoming: VecDeque<Vec<u8>>,
    outgoing: VecDeque<Vec<u8>>,
    closed: bool,
}

type Pipe = Arc<(Mutex<Shared>, Condvar)>;

fn locked(pipe: &Pipe) -> std::sync::MutexGuard<'_, Shared> {
    pipe.0.lock().unwrap_or_else(|e| e.into_inner())
}

/// The side of the node: a `RadioPort`.
pub struct Channel {
    info: Info,
    pipe: Pipe,
}

/// The side of the platform.
#[derive(Clone)]
pub struct Ends {
    pipe: Pipe,
    mtu: usize,
}

/// A channel for a connection whose frames carry at most `info.mtu` octets (the ATT payload).
pub fn open(info: Info) -> (Channel, Ends) {
    let pipe: Pipe = Arc::default();
    (
        Channel {
            info,
            pipe: pipe.clone(),
        },
        Ends {
            pipe,
            mtu: usize::from(info.mtu),
        },
    )
}

impl Ends {
    /// A frame that arrived from the peer. `false` when it is too large, the queue is full or the
    /// channel is closed; the frame is dropped then.
    pub fn push(&self, frame: &[u8]) -> bool {
        if frame.is_empty() || frame.len() > self.mtu {
            return false;
        }
        let mut shared = locked(&self.pipe);
        if shared.closed || shared.incoming.len() >= QUEUE {
            return false;
        }
        shared.incoming.push_back(frame.to_vec());
        self.pipe.1.notify_all();
        true
    }

    /// The next frame to send to the peer, if one waits.
    pub fn pull(&self) -> Option<Vec<u8>> {
        locked(&self.pipe).outgoing.pop_front()
    }

    /// The connection ended: the link over this channel ends with it.
    pub fn close(&self) {
        locked(&self.pipe).closed = true;
        self.pipe.1.notify_all();
    }

    pub fn is_closed(&self) -> bool {
        locked(&self.pipe).closed
    }
}

impl RadioPort for Channel {
    fn info(&self) -> Info {
        self.info
    }

    fn send(&mut self, frame: &[u8]) -> Result<(), Error> {
        if frame.len() > usize::from(self.info.mtu) {
            return Err(Error::TooLarge);
        }
        let mut shared = locked(&self.pipe);
        if shared.closed {
            return Err(Error::Io(io::ErrorKind::BrokenPipe));
        }
        // A full queue is a frame lost on the air.
        if shared.outgoing.len() < QUEUE {
            shared.outgoing.push_back(frame.to_vec());
        }
        Ok(())
    }

    fn receive(&mut self, wait: Duration) -> Result<Option<Received>, Error> {
        let until = Instant::now() + wait;
        let mut shared = locked(&self.pipe);
        loop {
            if let Some(data) = shared.incoming.pop_front() {
                return Ok(Some(Received {
                    rssi: 0,
                    snr: 0,
                    data,
                }));
            }
            if shared.closed {
                return Err(Error::Io(io::ErrorKind::BrokenPipe));
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            shared = self
                .pipe
                .1
                .wait_timeout(shared, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BLE;

    const INFO: Info = Info {
        class: BLE,
        mtu: 20,
        budget: u32::MAX,
        cost: 300,
    };

    #[test]
    fn frames_travel_both_ways_within_the_bounds() {
        let (mut port, ends) = open(INFO);
        assert!(port.receive(Duration::from_millis(1)).unwrap().is_none());
        assert!(ends.push(b"hello"));
        assert!(!ends.push(&[1; 21]) && !ends.push(&[]));
        assert_eq!(
            port.receive(Duration::from_millis(1))
                .unwrap()
                .unwrap()
                .data,
            b"hello"
        );
        port.send(b"back").unwrap();
        assert_eq!(port.send(&[0; 21]), Err(Error::TooLarge));
        assert_eq!(ends.pull().unwrap(), b"back");
        assert!(ends.pull().is_none());
        for _ in 0..QUEUE + 10 {
            port.send(b"x").unwrap();
            ends.push(b"y");
        }
        assert_eq!(std::iter::from_fn(|| ends.pull()).count(), QUEUE);
        assert!(!ends.push(b"z"));
    }

    #[test]
    fn a_closed_channel_ends_the_link() {
        let (mut port, ends) = open(INFO);
        ends.close();
        assert!(ends.is_closed());
        assert!(port.receive(Duration::from_millis(1)).is_err());
        assert!(port.send(b"x").is_err());
        assert!(!ends.push(b"x"));
    }
}
