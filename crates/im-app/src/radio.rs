//! A link over a radio (IM-Radio: radio port). One radio carries one link to
//! one neighbour that is known already: the session is opened with the compact
//! handshake (`im_session::compact`) and then carries one record per frame,
//! without ordering or retransmission, like a datagram link.

use im_core::identity::{IdentityKey, PeerId};
use im_link::udp::UdpError;
use im_radio::{Error as PortError, RadioPort};
use im_session::{
    compact::{self, Initiator, FIRST_LEN, FIRST_PSK_LEN, SECOND_LEN},
    datagram::{Session, OVERHEAD},
    EntropySource, Psk,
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
    class: u8,
    /// Until the other side sent a record, a repeated first message is
    /// answered again: the reply may have been lost.
    repeat: Option<(Vec<u8>, [u8; SECOND_LEN])>,
    next_psk: Option<Psk>,
    stash: Option<Vec<u8>>,
}

impl RadioLink {
    fn new(
        port: Box<dyn RadioPort + Send>,
        session: Session,
        repeat: Option<(Vec<u8>, [u8; SECOND_LEN])>,
        next_psk: Option<Psk>,
    ) -> Result<Self, UdpError> {
        let info = port.info();
        let mtu = usize::from(info.mtu);
        if mtu < MIN_MTU {
            return Err(UdpError::InvalidMtu);
        }
        Ok(Self {
            cost: info.cost,
            class: info.class,
            mtu,
            port,
            session,
            repeat,
            next_psk,
            stash: None,
        })
    }

    /// Opens a session with a neighbour whose identity is cached.
    pub fn connect(
        port: Box<dyn RadioPort + Send>,
        local: &IdentityKey,
        peer: PeerId,
        entropy: EntropySource,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        Self::connect_with(port, local, peer, None, entropy, timeout)
    }

    /// Like `connect`, under a secret shared with the neighbour when given.
    pub fn connect_with(
        port: Box<dyn RadioPort + Send>,
        local: &IdentityKey,
        peer: PeerId,
        psk: Option<Psk>,
        entropy: EntropySource,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let mut port = im_radio::split::wrap(port);
        let start = |local: &IdentityKey| -> Result<(Initiator, Vec<u8>), UdpError> {
            Ok(match psk {
                None => {
                    let (init, first) = Initiator::start(local, peer, entropy)?;
                    (init, first.to_vec())
                }
                Some(psk) => {
                    let (init, first) = Initiator::start_psk(local, peer, psk, entropy)?;
                    (init, first.to_vec())
                }
            })
        };
        let (mut init, mut first) = start(local)?;
        if usize::from(port.info().mtu) < first.len() {
            return Err(UdpError::InvalidMtu);
        }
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
                let Ok((fresh, message)) = start(local) else {
                    continue;
                };
                let state = std::mem::replace(&mut init, fresh);
                first = message;
                if let Ok((session, next)) = state.finish_next(&frame.data) {
                    return Self::new(port, session, None, next);
                }
            }
        }
        Err(UdpError::Timeout)
    }

    /// Waits for a neighbour that `known` recognises.
    pub fn accept(
        port: Box<dyn RadioPort + Send>,
        local: &IdentityKey,
        entropy: EntropySource,
        known: impl Fn(&[u8; 32]) -> Option<PeerId>,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        Self::accept_with(port, local, entropy, known, |_| None, |_| false, timeout)
    }

    /// Like `accept`; `psk_of` gives the secret to use for a neighbour, and a
    /// neighbour for which `requires` is true is served only under it.
    pub fn accept_with(
        port: Box<dyn RadioPort + Send>,
        local: &IdentityKey,
        entropy: EntropySource,
        known: impl Fn(&[u8; 32]) -> Option<PeerId>,
        psk_of: impl Fn(PeerId) -> Option<Psk>,
        requires: impl Fn(PeerId) -> bool,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let mut port = im_radio::split::wrap(port);
        let until = Instant::now() + timeout;
        while Instant::now() < until {
            let left = until.saturating_duration_since(Instant::now());
            let Some(frame) = port.receive(left).map_err(failure)? else {
                continue;
            };
            let opened = match frame.data.len() {
                FIRST_LEN => {
                    let plain = |key: &[u8; 32]| known(key).filter(|p| !requires(*p));
                    compact::accept(local, entropy, &frame.data, plain)
                        .map(|(session, reply)| (session, reply, None))
                }
                FIRST_PSK_LEN => compact::accept_psk(local, entropy, &frame.data, &known, &psk_of)
                    .map(|(session, reply, next)| (session, reply, Some(next))),
                _ => continue,
            };
            if let Ok((session, reply, next)) = opened {
                port.send(&reply).map_err(failure)?;
                return Self::new(port, session, Some((frame.data, reply)), next);
            }
        }
        Err(UdpError::Timeout)
    }

    /// The secret for the next session with this neighbour, when one was used.
    pub fn next_psk(&self) -> Option<Psk> {
        self.next_psk
    }

    /// Whether the other side has proved the session: it sent a valid record. An initiator
    /// is confirmed from the start (it opened the reply), a responder with the first record.
    pub fn confirmed(&self) -> bool {
        self.repeat.is_none()
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn cost(&self) -> u16 {
        self.cost
    }

    /// The class of the radio below (`im_radio::LORA`, `ESP_NOW`, `BLE`).
    pub fn class(&self) -> u8 {
        self.class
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
            if frame.as_slice() == first.as_slice() {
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
