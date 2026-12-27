//! An authenticated, ordered and reliable record link over UDP (IM-Links: reliable stream).

use super::{
    accept_open_session, accept_open_session_psk, deadline, initiate_open_session,
    initiate_open_session_psk, recv, remaining, repeat_proof,
    transport::{Config, Transport, DATA_HEADER},
    UdpError, Unconfirmed,
};
use crate::admission::Admission;
use im_core::identity::{IdentityKey, PeerId};
use im_session::{
    datagram::{DatagramError, Session, MAX_RECORD, OVERHEAD},
    open::{cookie::CookieGate, datagram as open_datagram},
    Psk,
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
pub const MIN_MTU: usize = 576;
/// Smallest datagram size of a constrained path, such as a radio hop
/// (IM-Radio: radio): records are then split into many small fragments.
pub const MIN_CONSTRAINED_MTU: usize = 96;
/// First octet of a fragment: more fragments of the same record follow.
const MORE: u8 = 1;
const LAST: u8 = 0;
/// Records waiting for the application, so a slow reader closes the window.
const COMPLETE_CAP: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Received {
    Accepted,
    Replay,
    Invalid,
}

/// The socket-free core of a reliable record link: a datagram session, the
/// reliable transport and record fragmentation. The caller moves the sealed
/// datagrams and supplies the clock, so the same core runs over a UDP socket
/// and over routed datagrams.
pub struct RecordStream {
    session: Session,
    transport: Transport,
    mtu: usize,
    partial: Vec<u8>,
    complete: VecDeque<Vec<u8>>,
}

fn config(mtu: usize, min: usize) -> Result<Config, UdpError> {
    if !(min..=MAX_RECORD).contains(&mtu) {
        return Err(UdpError::InvalidMtu);
    }
    Ok(Config::new(mtu - OVERHEAD - DATA_HEADER))
}

impl RecordStream {
    /// `mtu` is the size of one sealed datagram.
    pub fn new(session: Session, mtu: usize, now: u64) -> Result<Self, UdpError> {
        Self::with_min_mtu(session, mtu, MIN_MTU, now)
    }

    /// Like `new`, for a path whose datagrams are smaller than `MIN_MTU`
    /// (down to `MIN_CONSTRAINED_MTU`).
    pub fn constrained(session: Session, mtu: usize, now: u64) -> Result<Self, UdpError> {
        Self::with_min_mtu(session, mtu, MIN_CONSTRAINED_MTU, now)
    }

    fn with_min_mtu(session: Session, mtu: usize, min: usize, now: u64) -> Result<Self, UdpError> {
        let transport = Transport::new(config(mtu, min)?, now).map_err(|_| UdpError::InvalidMtu)?;
        Ok(Self {
            session,
            transport,
            mtu,
            partial: Vec::new(),
            complete: VecDeque::new(),
        })
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn mtu(&self) -> usize {
        self.mtu
    }

    /// Largest record `queue` takes. Larger than one datagram: a record is
    /// split into fragments and delivered whole.
    pub fn max_record(&self) -> usize {
        if self.mtu >= MIN_MTU {
            return im_session::MAX_PLAINTEXT;
        }
        // On a constrained path a record may use a quarter of the send
        // queue, so one record never fills the whole queue.
        (self.fragment_len() * (self.transport.capacity() / 4)).min(im_session::MAX_PLAINTEXT)
    }

    fn fragment_len(&self) -> usize {
        self.mtu - OVERHEAD - DATA_HEADER - 1
    }

    /// True when a record of `length` octets can be queued now.
    pub fn has_room(&self, length: usize) -> bool {
        let fragments = length.div_ceil(self.fragment_len()).max(1);
        self.transport.backlog() + fragments <= self.transport.capacity()
    }

    /// Consecutive retransmission timeouts without progress.
    pub fn stalled(&self) -> u32 {
        self.transport.stalled()
    }

    pub fn is_dead(&self) -> bool {
        self.transport.is_dead()
    }

    pub fn finished(&self) -> bool {
        self.transport.finished()
    }

    pub fn peer_closed(&self) -> bool {
        self.transport.peer_closed()
    }

    /// Milliseconds until the transport needs attention.
    pub fn next_timeout(&self, now: u64) -> u64 {
        self.transport.next_timeout(now)
    }

    /// Queues one record, whole or not at all. Fails with `Timeout` when
    /// there is no room yet and with `Closed` when the link ended.
    pub fn queue(&mut self, record: &[u8]) -> Result<(), UdpError> {
        if record.len() > self.max_record() {
            return Err(UdpError::InvalidLength);
        }
        if self.transport.is_dead() || self.transport.finished() {
            return Err(UdpError::Closed);
        }
        if !self.has_room(record.len()) {
            return Err(UdpError::Timeout);
        }
        let mut chunks = record.chunks(self.fragment_len()).peekable();
        let mut packet = Vec::with_capacity(self.fragment_len() + 1);
        loop {
            let chunk = chunks.next().unwrap_or(&[]);
            packet.clear();
            packet.push(if chunks.peek().is_some() { MORE } else { LAST });
            packet.extend_from_slice(chunk);
            self.transport.send(&packet).map_err(|_| UdpError::Closed)?;
            if chunks.peek().is_none() {
                return Ok(());
            }
        }
    }

    /// Hands every datagram that is due to `emit`, sealed and ready to send.
    pub fn transmit<F>(&mut self, now: u64, mut emit: F) -> Result<(), UdpError>
    where
        F: FnMut(&[u8]) -> Result<(), UdpError>,
    {
        let mut plain = [0; MAX_RECORD];
        let mut packet = [0; MAX_RECORD];
        while let Some(n) = self.transport.poll_transmit(now, &mut plain) {
            let sealed = self.session.seal(&plain[..n], self.mtu, &mut packet)?;
            emit(&packet[..sealed])?;
        }
        if self.transport.is_dead() {
            return Err(UdpError::Closed);
        }
        Ok(())
    }

    /// Processes one received datagram. False when it did not authenticate.
    pub fn receive_packet(&mut self, packet: &[u8], now: u64) -> bool {
        self.receive_status(packet, now) != Received::Invalid
    }

    /// Like `receive_packet`, but tells a replay from a stranger's datagram.
    pub fn receive_status(&mut self, packet: &[u8], now: u64) -> Received {
        let mut plain = [0; MAX_RECORD];
        match self.session.open(packet, &mut plain) {
            Ok(n) => {
                let _ = self.transport.receive(&plain[..n], now);
                Received::Accepted
            }
            Err(DatagramError::Replay(_)) => Received::Replay,
            Err(_) => Received::Invalid,
        }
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

    /// True once a whole record can be taken, or the peer ended the link.
    pub fn readable(&mut self) -> Result<bool, UdpError> {
        self.assemble()?;
        Ok(!self.complete.is_empty() || self.transport.peer_closed())
    }

    /// The next whole record, `Closed` after the peer ended and all was read.
    pub fn pop_record(&mut self) -> Result<Option<Vec<u8>>, UdpError> {
        self.assemble()?;
        match self.complete.pop_front() {
            Some(record) => Ok(Some(record)),
            None if self.transport.peer_closed() => Err(UdpError::Closed),
            None => Ok(None),
        }
    }

    /// Stops sending new data; queued data is still delivered.
    pub fn close(&mut self) {
        self.transport.close();
    }
}

pub struct UdpStreamLink {
    socket: UdpSocket,
    stream: RecordStream,
    clock: Instant,
    unconfirmed: Unconfirmed,
    /// The secret this link runs under and the one for the next session.
    secrets: Option<(Psk, Psk)>,
}

impl UdpStreamLink {
    /// Open profile (IM-Links: open handshake): learns the responder identity, or checks it
    /// against `expected`. `socket` must be connected to the remote address.
    pub fn initiate_open(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        config(mtu, MIN_MTU)?;
        let session = initiate_open_session(
            &socket,
            local,
            expected,
            mtu,
            timeout,
            open_datagram::Mode::Datagram,
        )?;
        Self::new(socket, session, mtu, None)
    }

    /// Like `initiate_open`, under a secret shared with the responder.
    pub fn initiate_open_psk(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        psk: Psk,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        config(mtu, MIN_MTU)?;
        let (session, next) = initiate_open_session_psk(
            &socket,
            local,
            expected,
            Some(psk),
            mtu,
            timeout,
            open_datagram::Mode::Datagram,
        )?;
        let mut link = Self::new(socket, session, mtu, None)?;
        link.secrets = next.map(|next| (psk, next));
        Ok(link)
    }

    /// Like `accept_open`, and also serves initiators that name one of
    /// `secrets`; `policy` learns whether the session runs under a secret.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_open_psk<F>(
        admission: &Admission,
        gate: &CookieGate,
        socket: UdpSocket,
        local: &IdentityKey,
        secrets: &[Psk],
        policy: F,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError>
    where
        F: FnOnce(PeerId, Option<Psk>) -> bool,
    {
        config(mtu, MIN_MTU)?;
        let (session, proof, used) = accept_open_session_psk(
            admission,
            gate,
            &socket,
            local,
            secrets,
            policy,
            mtu,
            timeout,
            open_datagram::Mode::Datagram,
        )?;
        let mut link = Self::new(socket, session, mtu, Some((proof, 0)))?;
        link.secrets = used;
        Ok(link)
    }

    /// The secret this link runs under, when there is one.
    pub fn used_psk(&self) -> Option<Psk> {
        self.secrets.map(|(used, _)| used)
    }

    /// The secret for the next session, when this one runs under a secret.
    pub fn next_psk(&self) -> Option<Psk> {
        self.secrets.map(|(_, next)| next)
    }

    /// Open profile (IM-Links: open handshake) with stateless Retry address validation.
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
        config(mtu, MIN_MTU)?;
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
        Self::new(socket, session, mtu, Some((proof, 0)))
    }

    fn new(
        socket: UdpSocket,
        session: Session,
        mtu: usize,
        unconfirmed: Unconfirmed,
    ) -> Result<Self, UdpError> {
        Ok(Self {
            socket,
            stream: RecordStream::new(session, mtu, 0)?,
            clock: Instant::now(),
            unconfirmed,
            secrets: None,
        })
    }

    fn now(&self) -> u64 {
        self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    pub fn peer(&self) -> PeerId {
        self.stream.peer()
    }

    pub fn mtu(&self) -> usize {
        self.stream.mtu()
    }

    /// Largest record `send` takes.
    pub fn max_record(&self) -> usize {
        self.stream.max_record()
    }

    /// Sends what the transport has ready. A full socket buffer counts as a
    /// lost datagram, which the transport repairs.
    fn flush(&mut self) -> Result<(), UdpError> {
        let socket = &self.socket;
        let now = self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64;
        self.stream
            .transmit(now, |packet| match socket.send(packet) {
                Ok(_) => Ok(()),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    Ok(())
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => Ok(()),
                Err(error) => Err(error.into()),
            })
    }

    fn accept_datagram(&mut self, packet: &[u8]) {
        let now = self.now();
        if self.stream.receive_packet(packet, now) {
            self.unconfirmed = None;
        } else {
            repeat_proof(&mut self.unconfirmed, &self.socket, packet.len());
        }
    }

    /// Waits for at most `wait` for the peer, sends and receives what is due.
    fn pump(&mut self, wait: Duration) -> Result<(), UdpError> {
        self.flush()?;
        let due = Duration::from_millis(self.stream.next_timeout(self.now()));
        let step = wait.min(due).max(Duration::from_millis(1));
        let mtu = self.stream.mtu();
        let mut packet = [0; MAX_RECORD + 1];
        match recv(&self.socket, &mut packet[..mtu + 1], super::deadline(step)?) {
            Ok(n) if n <= mtu => self.accept_datagram(&packet[..n]),
            Ok(_) | Err(UdpError::Timeout) => {}
            // The peer's port is closed, or an ICMP error was reported.
            Err(UdpError::Io(error)) if error.kind() == io::ErrorKind::ConnectionRefused => {
                return Err(UdpError::Closed)
            }
            Err(error) => return Err(error),
        }
        self.socket.set_nonblocking(true)?;
        for _ in 0..DRAIN_LIMIT {
            match self.socket.recv(&mut packet[..mtu + 1]) {
                Ok(n) if n <= mtu => self.accept_datagram(&packet[..n]),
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
        loop {
            match self.stream.queue(record) {
                Ok(()) => break,
                Err(UdpError::Timeout) => self.pump(remaining(until)?)?,
                Err(error) => return Err(error),
            }
        }
        self.flush()
    }

    /// True once a whole record can be taken without waiting, or the link ended.
    pub fn wait_readable(&mut self, timeout: Duration) -> Result<bool, UdpError> {
        let until = deadline(timeout)?;
        loop {
            if self.stream.readable()? {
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
            if let Some(record) = self.stream.pop_record()? {
                let target = out.get_mut(..record.len()).ok_or(UdpError::InvalidLength)?;
                target.copy_from_slice(&record);
                self.flush()?;
                return Ok(record.len());
            }
            self.pump(remaining(until)?)?;
        }
    }

    /// Delivers what is queued and tells the peer, for at most `timeout`.
    pub fn close(&mut self, timeout: Duration) {
        self.stream.close();
        let Ok(until) = deadline(timeout) else {
            return;
        };
        while !self.stream.finished() {
            let Ok(left) = remaining(until) else { break };
            if self.pump(left).is_err() {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests;
