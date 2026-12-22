//! An authenticated, ordered and reliable record link over UDP (IM-0040).

use super::{
    accept_open_session, deadline, initiate_open_session, recv, remaining, repeat_proof,
    transport::{Config, Transport, DATA_HEADER},
    UdpError, Unconfirmed,
};
use crate::admission::Admission;
use im_core::identity::{IdentityKey, PeerId};
use im_session::{
    datagram::{Session, MAX_RECORD, OVERHEAD},
    open::{cookie::CookieGate, datagram as open_datagram},
};
use std::{
    collections::VecDeque,
    io, mem,
    net::UdpSocket,
    time::{Duration, Instant},
    vec::Vec,
};

const DRAIN_LIMIT: usize = 256;
/// Smallest datagram size for which a record fits into few fragments.
const MIN_MTU: usize = 576;
/// First octet of a fragment: more fragments of the same record follow.
const MORE: u8 = 1;
const LAST: u8 = 0;
/// Records waiting for the application, so a slow reader closes the window.
const COMPLETE_CAP: usize = 16;

pub struct UdpStreamLink {
    socket: UdpSocket,
    session: Session,
    transport: Transport,
    mtu: usize,
    clock: Instant,
    unconfirmed: Unconfirmed,
    partial: Vec<u8>,
    complete: VecDeque<Vec<u8>>,
}

fn config(mtu: usize) -> Result<Config, UdpError> {
    if !(MIN_MTU..=MAX_RECORD).contains(&mtu) {
        return Err(UdpError::InvalidMtu);
    }
    Ok(Config::new(mtu - OVERHEAD - DATA_HEADER))
}

impl UdpStreamLink {
    /// Open profile (IM-0036): learns the responder identity, or checks it
    /// against `expected`. `socket` must be connected to the remote address.
    pub fn initiate_open(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let config = config(mtu)?;
        let session = initiate_open_session(
            &socket,
            local,
            expected,
            mtu,
            timeout,
            open_datagram::Mode::Datagram,
        )?;
        Self::new(socket, session, config, mtu, None)
    }

    /// Open profile (IM-0036) with stateless Retry address validation.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_open<F>(
        admission: &Admission,
        gate: &CookieGate,
        socket: UdpSocket,
        local: &IdentityKey,
        policy: F,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError>
    where
        F: FnOnce(PeerId) -> bool,
    {
        let config = config(mtu)?;
        let (session, proof) = accept_open_session(
            admission,
            gate,
            &socket,
            local,
            policy,
            mtu,
            timeout,
            open_datagram::Mode::Datagram,
        )?;
        Self::new(socket, session, config, mtu, Some((proof, 0)))
    }

    fn new(
        socket: UdpSocket,
        session: Session,
        config: Config,
        mtu: usize,
        unconfirmed: Unconfirmed,
    ) -> Result<Self, UdpError> {
        let transport = Transport::new(config, 0).map_err(|_| UdpError::InvalidMtu)?;
        Ok(Self {
            socket,
            session,
            transport,
            mtu,
            clock: Instant::now(),
            unconfirmed,
            partial: Vec::new(),
            complete: VecDeque::new(),
        })
    }

    fn now(&self) -> u64 {
        self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn mtu(&self) -> usize {
        self.mtu
    }

    /// Largest record `send` takes. Larger than one datagram: a record is
    /// split into fragments and delivered whole.
    pub fn max_record(&self) -> usize {
        im_session::MAX_PLAINTEXT
    }

    fn fragment_len(&self) -> usize {
        self.mtu - OVERHEAD - DATA_HEADER - 1
    }

    /// Sends what the transport has ready. A full socket buffer counts as a
    /// lost datagram, which the transport repairs.
    fn flush(&mut self) -> Result<(), UdpError> {
        let mut plain = [0; MAX_RECORD];
        let mut packet = [0; MAX_RECORD];
        while let Some(n) = self.transport.poll_transmit(self.now(), &mut plain) {
            let sealed = self.session.seal(&plain[..n], self.mtu, &mut packet)?;
            match self.socket.send(&packet[..sealed]) {
                Ok(_) => {}
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error.into()),
            }
        }
        if self.transport.is_dead() {
            return Err(UdpError::Closed);
        }
        Ok(())
    }

    fn accept_datagram(&mut self, packet: &[u8]) {
        let mut plain = [0; MAX_RECORD];
        match self.session.open(packet, &mut plain) {
            Ok(n) => {
                self.unconfirmed = None;
                let now = self.now();
                let _ = self.transport.receive(&plain[..n], now);
            }
            Err(_) => repeat_proof(&mut self.unconfirmed, &self.socket, packet.len()),
        }
    }

    /// Waits for at most `wait` for the peer, sends and receives what is due.
    fn pump(&mut self, wait: Duration) -> Result<(), UdpError> {
        self.flush()?;
        let due = Duration::from_millis(self.transport.next_timeout(self.now()));
        let step = wait.min(due).max(Duration::from_millis(1));
        let mut packet = [0; MAX_RECORD + 1];
        match recv(
            &self.socket,
            &mut packet[..self.mtu + 1],
            super::deadline(step)?,
        ) {
            Ok(n) if n <= self.mtu => self.accept_datagram(&packet[..n]),
            Ok(_) | Err(UdpError::Timeout) => {}
            // The peer's port is closed, or an ICMP error was reported.
            Err(UdpError::Io(error)) if error.kind() == io::ErrorKind::ConnectionRefused => {
                return Err(UdpError::Closed)
            }
            Err(error) => return Err(error),
        }
        self.socket.set_nonblocking(true)?;
        for _ in 0..DRAIN_LIMIT {
            match self.socket.recv(&mut packet[..self.mtu + 1]) {
                Ok(n) if n <= self.mtu => self.accept_datagram(&packet[..n]),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        self.socket.set_nonblocking(false)?;
        self.flush()
    }

    /// Queues one record and blocks only while the send queue is full. A
    /// record is queued whole or not at all.
    pub fn send(&mut self, record: &[u8], timeout: Duration) -> Result<(), UdpError> {
        if record.len() > self.max_record() {
            return Err(UdpError::InvalidLength);
        }
        let until = deadline(timeout)?;
        let size = self.fragment_len();
        let fragments = record.len().div_ceil(size).max(1);
        loop {
            if self.transport.is_dead() || self.transport.finished() {
                return Err(UdpError::Closed);
            }
            if self.transport.backlog() + fragments <= self.transport.capacity() {
                break;
            }
            self.pump(remaining(until)?)?;
        }
        let mut chunks = record.chunks(size).peekable();
        let mut packet = Vec::with_capacity(size + 1);
        loop {
            let chunk = chunks.next().unwrap_or(&[]);
            packet.clear();
            packet.push(if chunks.peek().is_some() { MORE } else { LAST });
            packet.extend_from_slice(chunk);
            self.transport.send(&packet).map_err(|_| UdpError::Closed)?;
            if chunks.peek().is_none() {
                break;
            }
        }
        self.flush()
    }

    /// Joins delivered fragments into whole records.
    fn assemble(&mut self) -> Result<(), UdpError> {
        while self.complete.len() < COMPLETE_CAP {
            let Some(fragment) = self.transport.pop() else {
                break;
            };
            let (flag, body) = fragment.split_first().ok_or(UdpError::Closed)?;
            self.partial.extend_from_slice(body);
            if self.partial.len() > self.max_record() {
                return Err(UdpError::Closed);
            }
            match *flag {
                MORE => {}
                LAST => self.complete.push_back(mem::take(&mut self.partial)),
                _ => return Err(UdpError::Closed),
            }
        }
        Ok(())
    }

    /// True once a whole record can be taken without waiting, or the link ended.
    pub fn wait_readable(&mut self, timeout: Duration) -> Result<bool, UdpError> {
        let until = deadline(timeout)?;
        loop {
            self.assemble()?;
            if !self.complete.is_empty() || self.transport.peer_closed() {
                return Ok(true);
            }
            match remaining(until) {
                Ok(left) => self.pump(left)?,
                Err(_) => return Ok(false),
            }
        }
    }

    pub fn receive(&mut self, out: &mut [u8], timeout: Duration) -> Result<usize, UdpError> {
        let until = deadline(timeout)?;
        loop {
            self.assemble()?;
            if let Some(record) = self.complete.pop_front() {
                let target = out.get_mut(..record.len()).ok_or(UdpError::InvalidLength)?;
                target.copy_from_slice(&record);
                self.flush()?;
                return Ok(record.len());
            }
            if self.transport.peer_closed() {
                return Err(UdpError::Closed);
            }
            self.pump(remaining(until)?)?;
        }
    }

    /// Delivers what is queued and tells the peer, for at most `timeout`.
    pub fn close(&mut self, timeout: Duration) {
        self.transport.close();
        let Ok(until) = deadline(timeout) else {
            return;
        };
        while !self.transport.finished() {
            let Ok(left) = remaining(until) else { break };
            if self.pump(left).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
