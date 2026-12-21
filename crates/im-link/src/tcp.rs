use crate::admission::{Admission, Error as AdmissionError};
use crate::lifecycle::{Association, Stats};
use im_core::identity::{IdentityKey, PeerId};
#[cfg(feature = "tcp")]
use im_discovery::{mdns::Endpoint, Discovery};
use im_session::{
    open, EntropyError, Initiator, Responder, Session, SessionError, CONFIRM_LEN, FIRST_LEN,
    MAX_PLAINTEXT, SECOND_LEN, TAG_LEN, THIRD_LEN,
};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    time::{Duration, Instant},
};

#[cfg(feature = "tcp")]
use std::net::{IpAddr, SocketAddr};

#[cfg(feature = "tcp")]
pub mod discovered;

const MAX_RECORD: usize = MAX_PLAINTEXT + TAG_LEN;

#[derive(Debug)]
pub enum LinkError {
    Io(io::Error),
    Admission(AdmissionError),
    Session(SessionError),
    InvalidLength,
    Timeout,
    Closed,
    CandidateMismatch,
    PeerMismatch,
    Capacity,
    IdExhausted,
    NoLink,
    Rejected,
}

impl From<io::Error> for LinkError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<SessionError> for LinkError {
    fn from(error: SessionError) -> Self {
        Self::Session(error)
    }
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn deadline(timeout: Duration) -> Result<Instant, LinkError> {
    if timeout.is_zero() {
        return Err(LinkError::Timeout);
    }
    Instant::now()
        .checked_add(timeout)
        .ok_or(LinkError::Timeout)
}

fn remaining(until: Instant) -> Result<Duration, LinkError> {
    let time = until.saturating_duration_since(Instant::now());
    if time.is_zero() {
        Err(LinkError::Timeout)
    } else {
        Ok(time)
    }
}

fn read_exact(stream: &mut TcpStream, buffer: &mut [u8], until: Instant) -> Result<(), LinkError> {
    read_exact_counted(stream, buffer, until, &mut 0)
}

fn read_exact_counted(
    stream: &mut TcpStream,
    mut buffer: &mut [u8],
    until: Instant,
    consumed: &mut usize,
) -> Result<(), LinkError> {
    while !buffer.is_empty() {
        stream.set_read_timeout(Some(remaining(until)?))?;
        match stream.read(buffer) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into()),
            Ok(n) => {
                *consumed += n;
                buffer = &mut buffer[n..];
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(LinkError::Timeout);
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn write_all(stream: &mut TcpStream, mut buffer: &[u8], until: Instant) -> Result<(), LinkError> {
    while !buffer.is_empty() {
        stream.set_write_timeout(Some(remaining(until)?))?;
        match stream.write(buffer) {
            Ok(0) => return Err(io::Error::from(io::ErrorKind::WriteZero).into()),
            Ok(n) => buffer = &buffer[n..],
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(LinkError::Timeout);
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// One authenticated, independently keyed ordered TCP association.
pub struct TcpLink {
    stream: TcpStream,
    session: Option<Session>,
    peer: PeerId,
    local: PeerId,
    stats: Stats,
}

impl TcpLink {
    /// The caller connects the socket using an authorized, explicitly selected route.
    pub fn initiate(
        mut stream: TcpStream,
        local: &IdentityKey,
        expected: PeerId,
        timeout: Duration,
    ) -> Result<Self, LinkError> {
        let until = deadline(timeout)?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let (initiator, first) = Initiator::start(local, expected, entropy)?;
        write_all(&mut stream, &first, until)?;
        let mut second = [0; SECOND_LEN];
        read_exact(&mut stream, &mut second, until)?;
        let (waiting, third) = initiator.receive(&second)?;
        write_all(&mut stream, &third, until)?;
        let mut confirmation = [0; CONFIRM_LEN];
        read_exact(&mut stream, &mut confirmation, until)?;
        let session = waiting.finish(&confirmation)?;
        remaining(until)?;
        Ok(Self {
            stream,
            session: Some(session),
            peer: expected,
            local: local.peer_id().map_err(|_| LinkError::PeerMismatch)?,
            stats: Stats::new(),
        })
    }

    /// Check the exact connected address tuple against a current discovery hint, then authenticate.
    /// The platform must already have enforced interface and routing policy.
    #[cfg(feature = "tcp")]
    pub fn initiate_discovered<const N: usize>(
        stream: TcpStream,
        local: &IdentityKey,
        cache: &Discovery<'_, Endpoint, N>,
        expected: PeerId,
        endpoint: Endpoint,
        now_ms: u64,
        timeout: Duration,
    ) -> Result<Self, LinkError> {
        if local.peer_id().map_err(|_| LinkError::PeerMismatch)? != cache.local()
            || !cache
                .candidates(expected, now_ms)
                .any(|p| p.locator() == &endpoint)
            || stream.local_addr()?.ip() != IpAddr::V4(endpoint.local_address)
            || stream.peer_addr()? != SocketAddr::V4(endpoint.remote)
        {
            return Err(LinkError::CandidateMismatch);
        }
        Self::initiate(stream, local, expected, timeout)
    }

    /// The expected initiator identity is pinned by the caller before accepting application data.
    pub fn accept(
        admission: &Admission,
        mut stream: TcpStream,
        local: &IdentityKey,
        expected: PeerId,
        timeout: Duration,
    ) -> Result<Self, LinkError> {
        let permit = admission
            .acquire(stream.peer_addr()?.ip(), timeout)
            .map_err(LinkError::Admission)?;
        let until = deadline(permit.timeout())?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let mut first = [0; FIRST_LEN];
        read_exact(&mut stream, &mut first, until)?;
        let (responder, second) = Responder::accept(local, expected, entropy, &first)?;
        write_all(&mut stream, &second, until)?;
        let mut third = [0; THIRD_LEN];
        read_exact(&mut stream, &mut third, until)?;
        let (session, confirmation) = responder.finish(&third)?;
        write_all(&mut stream, &confirmation, until)?;
        remaining(until)?;
        Ok(Self {
            stream,
            session: Some(session),
            peer: expected,
            local: local.peer_id().map_err(|_| LinkError::PeerMismatch)?,
            stats: Stats::new(),
        })
    }

    /// Open profile (IM-0036): the responder identity is learned, or checked
    /// against `expected` when given. The caller applies its own policy to
    /// `peer()` before using the link.
    pub fn initiate_open(
        mut stream: TcpStream,
        local: &IdentityKey,
        expected: Option<PeerId>,
        timeout: Duration,
    ) -> Result<Self, LinkError> {
        let until = deadline(timeout)?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let (initiator, first) = open::Initiator::start(local, expected, entropy)?;
        write_all(&mut stream, &first, until)?;
        let mut second = [0; open::SECOND_LEN];
        read_exact(&mut stream, &mut second, until)?;
        let (waiting, third, proof) = initiator.receive(local, &second)?;
        let mut flight = [0; open::THIRD_LEN + open::PROOF_RECORD_LEN];
        flight[..open::THIRD_LEN].copy_from_slice(&third);
        flight[open::THIRD_LEN..].copy_from_slice(&proof);
        write_all(&mut stream, &flight, until)?;
        let mut record = [0; open::PROOF_RECORD_LEN];
        read_exact(&mut stream, &mut record, until)?;
        let session = waiting.finish(&record)?;
        remaining(until)?;
        Ok(Self {
            stream,
            peer: session.peer(),
            session: Some(session),
            local: local.peer_id().map_err(|_| LinkError::PeerMismatch)?,
            stats: Stats::new(),
        })
    }

    /// Open profile (IM-0036): any initiator may connect. `policy` decides on
    /// the authenticated initiator identity before this node signs its own
    /// proof; a refusal closes the connection without a reply.
    pub fn accept_open<F>(
        admission: &Admission,
        mut stream: TcpStream,
        local: &IdentityKey,
        policy: F,
        timeout: Duration,
    ) -> Result<Self, LinkError>
    where
        F: FnOnce(PeerId) -> bool,
    {
        let permit = admission
            .acquire(stream.peer_addr()?.ip(), timeout)
            .map_err(LinkError::Admission)?;
        let until = deadline(permit.timeout())?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let mut first = [0; open::FIRST_LEN];
        read_exact(&mut stream, &mut first, until)?;
        let (responder, second) = open::Responder::accept(local, entropy, &first)?;
        write_all(&mut stream, &second, until)?;
        let mut flight = [0; open::THIRD_LEN + open::PROOF_RECORD_LEN];
        read_exact(&mut stream, &mut flight, until)?;
        let pending = responder.receive(
            local,
            &flight[..open::THIRD_LEN],
            &flight[open::THIRD_LEN..],
        )?;
        if !policy(pending.peer()) {
            let _ = stream.shutdown(Shutdown::Both);
            return Err(LinkError::Rejected);
        }
        let (session, proof) = pending.admit(local)?;
        write_all(&mut stream, &proof, until)?;
        remaining(until)?;
        Ok(Self {
            stream,
            peer: session.peer(),
            session: Some(session),
            local: local.peer_id().map_err(|_| LinkError::PeerMismatch)?,
            stats: Stats::new(),
        })
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub fn is_open(&self) -> bool {
        self.session.is_some()
    }

    pub fn close(&mut self) {
        self.session = None;
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// Waits until data or the end of the stream is available, without
    /// consuming anything. A later `receive` then reads a whole record with a
    /// full timeout instead of risking a partial read.
    pub fn wait_readable(&self, timeout: Duration) -> Result<bool, LinkError> {
        if self.session.is_none() {
            return Err(LinkError::Closed);
        }
        self.stream
            .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        match self.stream.peek(&mut [0; 1]) {
            Ok(_) => Ok(true),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock
                        | io::ErrorKind::TimedOut
                        | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(false)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub fn send(&mut self, plaintext: &[u8], timeout: Duration) -> Result<(), LinkError> {
        let result = self.send_record(plaintext, timeout);
        if result.is_err() {
            self.close();
        } else {
            self.stats.record_sent();
        }
        result
    }

    fn send_record(&mut self, plaintext: &[u8], timeout: Duration) -> Result<(), LinkError> {
        let until = deadline(timeout)?;
        let mut ciphertext = [0; MAX_RECORD];
        let session = self.session.as_mut().ok_or(LinkError::Closed)?;
        let n = session.seal(plaintext, &mut ciphertext)?;
        write_all(&mut self.stream, &(n as u16).to_be_bytes(), until)?;
        write_all(&mut self.stream, &ciphertext[..n], until)?;
        Ok(())
    }

    pub fn receive(&mut self, output: &mut [u8], timeout: Duration) -> Result<usize, LinkError> {
        let mut consumed = 0;
        let result = self.receive_record(output, timeout, &mut consumed);
        match &result {
            Ok(_) => self.stats.record_received(),
            Err(LinkError::Timeout) if consumed == 0 => {}
            Err(_) => self.close(),
        }
        result
    }

    fn receive_record(
        &mut self,
        output: &mut [u8],
        timeout: Duration,
        consumed: &mut usize,
    ) -> Result<usize, LinkError> {
        let until = deadline(timeout)?;
        let session = self.session.as_mut().ok_or(LinkError::Closed)?;
        let mut header = [0; 2];
        read_exact_counted(&mut self.stream, &mut header, until, consumed)?;
        let n = usize::from(u16::from_be_bytes(header));
        if !(TAG_LEN..=MAX_RECORD).contains(&n) || output.len() < n - TAG_LEN {
            return Err(LinkError::InvalidLength);
        }
        let mut ciphertext = [0; MAX_RECORD];
        read_exact_counted(&mut self.stream, &mut ciphertext[..n], until, consumed)?;
        Ok(session.open(&ciphertext[..n], output)?)
    }
}

impl Association for TcpLink {
    type Binding = (PeerId, PeerId);
    type Error = LinkError;

    fn binding(&self) -> Self::Binding {
        (self.local, self.peer)
    }

    fn stats(&self) -> Stats {
        self.stats
    }

    fn is_open(&self) -> bool {
        TcpLink::is_open(self)
    }

    fn send(&mut self, data: &[u8], timeout: Duration) -> Result<(), Self::Error> {
        TcpLink::send(self, data, timeout)
    }

    fn receive(&mut self, output: &mut [u8], timeout: Duration) -> Result<usize, Self::Error> {
        TcpLink::receive(self, output, timeout)
    }

    fn receive_error_is_retryable(&self, error: &Self::Error) -> bool {
        matches!(error, LinkError::Timeout) && self.is_open()
    }
}

impl Drop for TcpLink {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct LinkId(u64);

/// Independent associations with the same authenticated identity.
/// No retransmission is performed after a potentially partial send.
pub struct PeerLinks<const N: usize> {
    peer: PeerId,
    entries: [Option<(LinkId, TcpLink)>; N],
    next_id: u64,
}

impl<const N: usize> PeerLinks<N> {
    pub fn new(peer: PeerId) -> Self {
        Self {
            peer,
            entries: [const { None }; N],
            next_id: 0,
        }
    }

    pub fn attach(&mut self, link: TcpLink) -> Result<LinkId, LinkError> {
        if link.peer() != self.peer {
            return Err(LinkError::PeerMismatch);
        }
        if !link.is_open() {
            return Err(LinkError::Closed);
        }
        let slot = self
            .entries
            .iter_mut()
            .find(|entry| entry.is_none())
            .ok_or(LinkError::Capacity)?;
        let next = self.next_id.checked_add(1).ok_or(LinkError::IdExhausted)?;
        let id = LinkId(self.next_id);
        *slot = Some((id, link));
        self.next_id = next;
        Ok(id)
    }

    pub fn count(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    pub fn retire(&mut self, id: LinkId) -> Result<(), LinkError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.as_ref().is_some_and(|(key, _)| *key == id))
            .ok_or(LinkError::NoLink)?;
        *entry = None;
        Ok(())
    }

    pub fn send(&mut self, plaintext: &[u8], timeout: Duration) -> Result<LinkId, LinkError> {
        let id = self
            .entries
            .iter()
            .flatten()
            .next()
            .map(|(id, _)| *id)
            .ok_or(LinkError::NoLink)?;
        self.send_on(id, plaintext, timeout)?;
        Ok(id)
    }

    pub fn send_on(
        &mut self,
        id: LinkId,
        plaintext: &[u8],
        timeout: Duration,
    ) -> Result<(), LinkError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.as_ref().is_some_and(|(key, _)| *key == id))
            .ok_or(LinkError::NoLink)?;
        let (_, link) = entry.as_mut().ok_or(LinkError::NoLink)?;
        match link.send(plaintext, timeout) {
            Ok(()) => Ok(()),
            Err(error) => {
                *entry = None;
                Err(error)
            }
        }
    }

    pub fn receive_on(
        &mut self,
        id: LinkId,
        output: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, LinkError> {
        let entry = self
            .entries
            .iter_mut()
            .find(|e| e.as_ref().is_some_and(|(key, _)| *key == id))
            .ok_or(LinkError::NoLink)?;
        let (_, link) = entry.as_mut().ok_or(LinkError::NoLink)?;
        match link.receive(output, timeout) {
            Ok(n) => Ok(n),
            Err(error) => {
                if !link.is_open() {
                    *entry = None;
                }
                Err(error)
            }
        }
    }
}

#[cfg(all(test, feature = "tcp"))]
mod tests;
