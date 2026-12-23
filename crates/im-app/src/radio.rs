//! A link over a radio (IM-Radio: radio port). One radio carries one link to
//! one neighbour that is known already: the session is opened with the compact
//! handshake (`im_session::compact`) and then carries one record per frame,
//! without ordering or retransmission, like a datagram link.

use im_core::identity::{IdentityKey, PeerId};
use im_link::udp::UdpError;
use im_radio::{Error as PortError, RadioPort};
use im_session::{
    compact::{self, Initiator, FIRST_LEN, SECOND_LEN},
    datagram::{Session, OVERHEAD},
    EntropySource,
};
use std::time::{Duration, Instant};

const RESEND: Duration = Duration::from_millis(400);
/// A frame that can carry the first handshake message.
pub const MIN_MTU: usize = FIRST_LEN;

fn failure(error: PortError) -> UdpError {
    match error {
        PortError::TooLarge => UdpError::InvalidLength,
        PortError::Io(kind) => UdpError::Io(kind.into()),
        _ => UdpError::Closed,
    }
}

pub struct RadioLink {
    port: Box<dyn RadioPort + Send>,
    session: Session,
    mtu: usize,
    cost: u16,
    /// Until the other side sent a record, a repeated first message is
    /// answered again: the reply may have been lost.
    repeat: Option<([u8; FIRST_LEN], [u8; SECOND_LEN])>,
    stash: Option<Vec<u8>>,
}

impl RadioLink {
    fn new(
        port: Box<dyn RadioPort + Send>,
        session: Session,
        repeat: Option<([u8; FIRST_LEN], [u8; SECOND_LEN])>,
    ) -> Result<Self, UdpError> {
        let info = port.info();
        let mtu = usize::from(info.mtu);
        if mtu < MIN_MTU {
            return Err(UdpError::InvalidMtu);
        }
        Ok(Self {
            cost: info.cost,
            mtu,
            port,
            session,
            repeat,
            stash: None,
        })
    }

    /// Opens a session with a neighbour whose identity is cached.
    pub fn connect(
        mut port: Box<dyn RadioPort + Send>,
        local: &IdentityKey,
        peer: PeerId,
        entropy: EntropySource,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        if usize::from(port.info().mtu) < MIN_MTU {
            return Err(UdpError::InvalidMtu);
        }
        let (mut init, mut first) = Initiator::start(local, peer, entropy)?;
        let until = Instant::now() + timeout;
        while Instant::now() < until {
            port.send(&first).map_err(failure)?;
            let wait = RESEND.min(until.saturating_duration_since(Instant::now()));
            let end = Instant::now() + wait;
            while Instant::now() < end {
                let left = end.saturating_duration_since(Instant::now());
                let Some(frame) = port.receive(left).map_err(failure)? else {
                    continue;
                };
                if frame.data.len() != SECOND_LEN {
                    continue;
                }
                // A forged reply spends the handshake state; start again.
                let Ok((fresh, message)) = Initiator::start(local, peer, entropy) else {
                    continue;
                };
                let state = std::mem::replace(&mut init, fresh);
                first = message;
                if let Ok(session) = state.finish(&frame.data) {
                    return Self::new(port, session, None);
                }
            }
        }
        Err(UdpError::Timeout)
    }

    /// Waits for a neighbour that `known` recognises.
    pub fn accept(
        mut port: Box<dyn RadioPort + Send>,
        local: &IdentityKey,
        entropy: EntropySource,
        known: impl Fn(&[u8; 32]) -> Option<PeerId>,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let until = Instant::now() + timeout;
        while Instant::now() < until {
            let left = until.saturating_duration_since(Instant::now());
            let Some(frame) = port.receive(left).map_err(failure)? else {
                continue;
            };
            let Ok(first) = <[u8; FIRST_LEN]>::try_from(frame.data.as_slice()) else {
                continue;
            };
            if let Ok((session, reply)) = compact::accept(local, entropy, &first, &known) {
                port.send(&reply).map_err(failure)?;
                return Self::new(port, session, Some((first, reply)));
            }
        }
        Err(UdpError::Timeout)
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn cost(&self) -> u16 {
        self.cost
    }

    pub fn max_frame(&self) -> usize {
        self.mtu.saturating_sub(OVERHEAD)
    }

    fn pull(&mut self, timeout: Duration) -> Result<Option<Vec<u8>>, UdpError> {
        if let Some(frame) = self.stash.take() {
            return Ok(Some(frame));
        }
        Ok(self
            .port
            .receive(timeout)
            .map_err(failure)?
            .map(|received| received.data))
    }

    pub fn wait_readable(&mut self, timeout: Duration) -> Result<bool, UdpError> {
        if self.stash.is_none() {
            self.stash = self.pull(timeout)?;
        }
        Ok(self.stash.is_some())
    }

    pub fn send(&mut self, plaintext: &[u8]) -> Result<(), UdpError> {
        let mut record = [0u8; im_session::datagram::MAX_RECORD];
        let n = self.session.seal(plaintext, self.mtu, &mut record)?;
        self.port.send(&record[..n]).map_err(failure)
    }

    pub fn receive(&mut self, out: &mut [u8], timeout: Duration) -> Result<usize, UdpError> {
        let Some(frame) = self.pull(timeout)? else {
            return Err(UdpError::Timeout);
        };
        if let Some((first, reply)) = &self.repeat {
            if frame.as_slice() == first {
                let reply = *reply;
                self.port.send(&reply).map_err(failure)?;
                return Err(UdpError::Timeout);
            }
        }
        let n = self.session.open(&frame, out)?;
        self.repeat = None;
        Ok(n)
    }
}
