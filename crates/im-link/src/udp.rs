use crate::admission::{Admission, Error as AdmissionError};
use im_core::identity::{IdentityKey, PeerId};
use im_session::open::FIRST_PSK_LEN;
use im_session::{
    datagram::{DatagramError, Flight, Session, MAX_RECORD},
    fragment::{
        reliable::{
            Config as ReliableConfig, Error as ReliableError, Event, ReliableSession, SendStatus,
        },
        FragmentError, MessageSession, Progress,
    },
    open::{
        cookie::{parse_retry, CookieGate, PREFIX_LEN},
        datagram as open_datagram, PROOF_RECORD_LEN, SECOND_LEN as OPEN_SECOND_LEN,
        THIRD_LEN as OPEN_THIRD_LEN,
    },
    EntropyError, Psk, SessionError, FIRST_LEN,
};
use std::{
    io,
    net::UdpSocket,
    time::{Duration, Instant},
};

/// Smallest datagram size that carries every handshake flight.
const MIN_MTU: usize = 160;

pub mod listener;
pub mod stream;
pub mod transport;

#[derive(Debug)]
pub enum UdpError {
    Io(io::Error),
    Admission(AdmissionError),
    Handshake(SessionError),
    Datagram(DatagramError),
    Fragment(FragmentError),
    Reliable(ReliableError),
    InvalidMtu,
    InvalidLength,
    Timeout,
    /// The peer ended the link, or it timed out.
    Closed,
    HandshakeBudget,
    Rejected,
}

impl From<io::Error> for UdpError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<SessionError> for UdpError {
    fn from(error: SessionError) -> Self {
        Self::Handshake(error)
    }
}

impl From<DatagramError> for UdpError {
    fn from(error: DatagramError) -> Self {
        Self::Datagram(error)
    }
}

impl From<FragmentError> for UdpError {
    fn from(error: FragmentError) -> Self {
        Self::Fragment(error)
    }
}

impl From<ReliableError> for UdpError {
    fn from(error: ReliableError) -> Self {
        Self::Reliable(error)
    }
}

fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
    getrandom::fill(out).map_err(|_| EntropyError)
}

fn deadline(timeout: Duration) -> Result<Instant, UdpError> {
    if timeout.is_zero() {
        return Err(UdpError::Timeout);
    }
    Instant::now().checked_add(timeout).ok_or(UdpError::Timeout)
}

fn remaining(until: Instant) -> Result<Duration, UdpError> {
    let time = until.saturating_duration_since(Instant::now());
    if time.is_zero() {
        Err(UdpError::Timeout)
    } else {
        Ok(time)
    }
}

fn send(socket: &UdpSocket, packet: &[u8], until: Instant) -> Result<(), UdpError> {
    loop {
        socket.set_write_timeout(Some(remaining(until)?))?;
        match socket.send(packet) {
            Ok(n) if n == packet.len() => return Ok(()),
            Ok(_) => return Err(UdpError::InvalidLength),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(UdpError::Timeout)
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn recv(socket: &UdpSocket, output: &mut [u8], until: Instant) -> Result<usize, UdpError> {
    loop {
        socket.set_read_timeout(Some(remaining(until)?))?;
        match socket.recv(output) {
            Ok(n) => return Ok(n),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            // Windows fails a receive that truncates instead of cutting the
            // datagram; report it as a full buffer, as Unix does.
            #[cfg(windows)]
            Err(error) if error.raw_os_error() == Some(10040) => return Ok(output.len()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(UdpError::Timeout)
            }
            Err(error) => return Err(error.into()),
        }
    }
}

const MAX_REJECTED_FLIGHTS: usize = 32;
const INITIAL_RTO: Duration = Duration::from_millis(250);
const MAX_RTO: Duration = Duration::from_secs(2);
const MAX_TRANSMISSIONS: usize = 8;
const MAX_PROOF_REPEATS: usize = 4;

/// Retransmission schedule of one handshake flight: a small fixed number of
/// transmissions with capped exponential delay (IM-Links: open handshake).
struct Backoff {
    rto: Duration,
    sent: usize,
}

impl Backoff {
    fn new() -> Self {
        Self {
            rto: INITIAL_RTO,
            sent: 1,
        }
    }
}

/// Receives one datagram and repeats `flight` whenever the schedule expires.
fn recv_resending(
    socket: &UdpSocket,
    output: &mut [u8],
    until: Instant,
    backoff: &mut Backoff,
    flight: &[&[u8]],
) -> Result<usize, UdpError> {
    loop {
        socket.set_read_timeout(Some(remaining(until)?.min(backoff.rto)))?;
        match socket.recv(output) {
            Ok(n) => return Ok(n),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            #[cfg(windows)]
            Err(error) if error.raw_os_error() == Some(10040) => return Ok(output.len()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                remaining(until)?;
                if backoff.sent >= MAX_TRANSMISSIONS {
                    return Err(UdpError::Timeout);
                }
                for packet in flight {
                    send(socket, packet, until)?;
                }
                backoff.sent += 1;
                backoff.rto = (backoff.rto * 2).min(MAX_RTO);
            }
            Err(error) => return Err(error.into()),
        }
    }
}

fn receive_handshake(
    socket: &UdpSocket,
    output: &mut [u8],
    expected: usize,
    until: Instant,
) -> Result<(), UdpError> {
    if output.len() != expected + 1 {
        return Err(UdpError::InvalidLength);
    }
    loop {
        match recv(socket, output, until) {
            Ok(n) if n == expected => return Ok(()),
            Ok(_) => continue,
            // Winsock reports truncated datagrams as WSAEMSGSIZE.
            #[cfg(windows)]
            Err(UdpError::Io(error)) if error.raw_os_error() == Some(10040) => continue,
            Err(error) => return Err(error),
        }
    }
}

fn receive_flight<S, T>(
    socket: &UdpSocket,
    output: &mut [u8],
    expected: usize,
    until: Instant,
    mut state: S,
    attempt: impl Fn(S, &[u8]) -> Flight<T, S>,
) -> Result<T, UdpError> {
    for _ in 0..MAX_REJECTED_FLIGHTS {
        receive_handshake(socket, output, expected, until)?;
        match attempt(state, &output[..expected]) {
            Flight::Accepted(value) => return Ok(value),
            Flight::Discard(previous, _) => state = previous,
            Flight::Fatal(error) => return Err(error.into()),
        }
    }
    Err(UdpError::HandshakeBudget)
}

fn prepare(socket: &UdpSocket, mtu: usize) -> Result<(), UdpError> {
    if !(MIN_MTU..=MAX_RECORD).contains(&mtu) {
        return Err(UdpError::InvalidMtu);
    }
    socket.peer_addr()?;
    socket.set_nonblocking(false)?;
    Ok(())
}

type Unconfirmed = Option<([u8; PROOF_RECORD_LEN], usize)>;

/// Repeats the responder proof when a datagram of the size of a handshake
/// flight arrives before the peer has sent any record.
fn repeat_proof(unconfirmed: &mut Unconfirmed, socket: &UdpSocket, length: usize) {
    if let Some((proof, repeats)) = unconfirmed {
        if matches!(length, OPEN_THIRD_LEN | PROOF_RECORD_LEN) && *repeats < MAX_PROOF_REPEATS {
            *repeats += 1;
            let _ = socket.send(proof);
        }
    }
}

fn address_bytes(address: std::net::SocketAddr) -> ([u8; 18], usize) {
    let mut bytes = [0; 18];
    let ip = match address.ip() {
        std::net::IpAddr::V4(ip) => ip.octets().to_vec(),
        std::net::IpAddr::V6(ip) => ip.octets().to_vec(),
    };
    bytes[..ip.len()].copy_from_slice(&ip);
    bytes[ip.len()..ip.len() + 2].copy_from_slice(&address.port().to_be_bytes());
    (bytes, ip.len() + 2)
}

fn unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

/// Open profile (IM-Links: open handshake): learns the responder identity, or checks it against
/// `expected`. The caller applies its policy to the session peer before use.
pub(super) fn initiate_open_session(
    socket: &UdpSocket,
    local: &IdentityKey,
    expected: Option<PeerId>,
    mtu: usize,
    timeout: Duration,
    mode: open_datagram::Mode,
) -> Result<Session, UdpError> {
    initiate_open_session_psk(socket, local, expected, None, mtu, timeout, mode).map(|(s, _)| s)
}

/// Like `initiate_open_session`, under a secret shared with the responder
/// when `psk` is given; also returns the secret for the next session.
#[allow(clippy::too_many_arguments)]
pub(super) fn initiate_open_session_psk(
    socket: &UdpSocket,
    local: &IdentityKey,
    expected: Option<PeerId>,
    psk: Option<Psk>,
    mtu: usize,
    timeout: Duration,
    mode: open_datagram::Mode,
) -> Result<(Session, Option<Psk>), UdpError> {
    let until = deadline(timeout)?;
    prepare(socket, mtu)?;
    let (initiator, first) = match psk {
        Some(psk) => {
            let (state, first) =
                open_datagram::Initiator::start_psk(local, expected, mode, psk, entropy)?;
            (state, first.to_vec())
        }
        None => {
            let (state, first) = open_datagram::Initiator::start(local, expected, mode, entropy)?;
            (state, first.to_vec())
        }
    };
    send(socket, &first, until)?;
    let mut packet = [0; OPEN_SECOND_LEN + 1];
    let mut cookie = None;
    let mut backoff = Backoff::new();
    let mut initiator = Some(initiator);
    let mut flight = None;
    for _ in 0..MAX_REJECTED_FLIGHTS {
        let state = initiator.take().ok_or(UdpError::HandshakeBudget)?;
        let current = cookie
            .as_ref()
            .map_or(&first[..], |packet: &std::vec::Vec<u8>| &packet[..]);
        let n = recv_resending(socket, &mut packet, until, &mut backoff, &[current])?;
        if let Some(prefix) = parse_retry(&packet[..n]) {
            if cookie.is_none() {
                let retried = state.with_cookie(&prefix);
                send(socket, &retried, until)?;
                cookie = Some(retried);
                backoff = Backoff::new();
            }
            initiator = Some(state);
            continue;
        }
        if n != OPEN_SECOND_LEN {
            initiator = Some(state);
            continue;
        }
        match state.receive_flight(local, &packet[..n]) {
            Flight::Accepted(value) => {
                flight = Some(value);
                break;
            }
            Flight::Discard(previous, _) => initiator = Some(previous),
            Flight::Fatal(error) => return Err(error.into()),
        }
    }
    let (waiting, third, proof) = flight.ok_or(UdpError::HandshakeBudget)?;
    send(socket, &third, until)?;
    send(socket, &proof, until)?;
    let mut backoff = Backoff::new();
    let mut record = [0; PROOF_RECORD_LEN + 1];
    let mut waiting = Some(waiting);
    for _ in 0..MAX_REJECTED_FLIGHTS {
        let state = waiting.take().ok_or(UdpError::HandshakeBudget)?;
        let n = recv_resending(socket, &mut record, until, &mut backoff, &[&third, &proof])?;
        if n != PROOF_RECORD_LEN {
            waiting = Some(state);
            continue;
        }
        let next = state.next_psk();
        match state.finish_flight(&record[..n]) {
            Flight::Accepted(session) => {
                remaining(until)?;
                return Ok((session, next));
            }
            Flight::Discard(previous, _) => waiting = Some(previous),
            Flight::Fatal(error) => return Err(error.into()),
        }
    }
    Err(UdpError::HandshakeBudget)
}

/// Open profile (IM-Links: open handshake). The first message is answered with a stateless
/// Retry; no key is generated and no state is kept before the cookie of the
/// connected peer address verifies. `policy` decides on the authenticated
/// initiator before this node signs; a refusal ends without a reply.
#[allow(clippy::too_many_arguments)]
pub(super) fn accept_open_session<F>(
    admission: &Admission,
    gate: &CookieGate,
    socket: &UdpSocket,
    local: &IdentityKey,
    policy: F,
    mtu: usize,
    timeout: Duration,
    mode: open_datagram::Mode,
) -> Result<(Session, [u8; PROOF_RECORD_LEN]), UdpError>
where
    F: FnOnce(PeerId) -> bool,
{
    let (session, proof, _) = accept_open_session_psk(
        admission,
        gate,
        socket,
        local,
        &[],
        |peer, _| policy(peer),
        mtu,
        timeout,
        mode,
    )?;
    Ok((session, proof))
}

/// What a secret handshake leaves: the secret used and the one for next time.
pub(super) type Secrets = Option<(Psk, Psk)>;

/// Like `accept_open_session`, and also serves initiators that name one of
/// `secrets`; `policy` learns whether the session runs under a secret.
#[allow(clippy::too_many_arguments)]
pub(super) fn accept_open_session_psk<F>(
    admission: &Admission,
    gate: &CookieGate,
    socket: &UdpSocket,
    local: &IdentityKey,
    secrets: &[Psk],
    policy: F,
    mtu: usize,
    timeout: Duration,
    mode: open_datagram::Mode,
) -> Result<(Session, [u8; PROOF_RECORD_LEN], Secrets), UdpError>
where
    F: FnOnce(PeerId, Option<Psk>) -> bool,
{
    prepare(socket, mtu)?;
    let peer = socket.peer_addr()?;
    let (address, address_len) = address_bytes(peer);
    let address = &address[..address_len];
    let permit = admission
        .acquire(peer.ip(), timeout)
        .map_err(UdpError::Admission)?;
    let until = deadline(permit.timeout())?;
    let mut packet = [0; PREFIX_LEN + FIRST_PSK_LEN + 1];
    let mut accepted = None;
    for _ in 0..MAX_REJECTED_FLIGHTS {
        let n = recv(socket, &mut packet, until)?;
        if n == FIRST_LEN || n == FIRST_PSK_LEN {
            // The Retry is never longer than the datagram that triggered it.
            send(socket, &gate.retry(address, unix_ms()), until)?;
        } else if (n == PREFIX_LEN + FIRST_LEN || n == PREFIX_LEN + FIRST_PSK_LEN)
            && gate.verify(address, unix_ms(), &packet[..PREFIX_LEN])
        {
            let message = &packet[PREFIX_LEN..n];
            let result = if message.len() == FIRST_PSK_LEN {
                open_datagram::Responder::accept_psk(local, mode, entropy, message, secrets)
            } else {
                open_datagram::Responder::accept(local, mode, entropy, message)
            };
            match result {
                Ok(value) => {
                    accepted = Some(value);
                    break;
                }
                Err(SessionError::InvalidPeerPacket) => continue,
                Err(SessionError::Authentication) if message.len() == FIRST_PSK_LEN => continue,
                Err(error) => return Err(error.into()),
            }
        }
    }
    let (responder, second) = accepted.ok_or(UdpError::HandshakeBudget)?;
    send(socket, &second, until)?;
    let mut third = [0; PREFIX_LEN + FIRST_PSK_LEN + 1];
    let mut responder = Some(responder);
    let mut waiting = None;
    for _ in 0..MAX_REJECTED_FLIGHTS {
        let state = responder.take().ok_or(UdpError::HandshakeBudget)?;
        let n = recv(socket, &mut third, until)?;
        if (n == PREFIX_LEN + FIRST_LEN || n == PREFIX_LEN + FIRST_PSK_LEN)
            && gate.verify(address, unix_ms(), &third[..PREFIX_LEN])
        {
            // The initiator repeated its first message: the second was lost.
            send(socket, &second, until)?;
            responder = Some(state);
            continue;
        }
        if n != OPEN_THIRD_LEN {
            responder = Some(state);
            continue;
        }
        match state.receive_flight(&third[..n]) {
            Flight::Accepted(value) => {
                waiting = Some(value);
                break;
            }
            Flight::Discard(previous, _) => responder = Some(previous),
            Flight::Fatal(error) => return Err(error.into()),
        }
    }
    let waiting = waiting.ok_or(UdpError::HandshakeBudget)?;
    let mut record = [0; PROOF_RECORD_LEN + 1];
    let pending = receive_flight(
        socket,
        &mut record,
        PROOF_RECORD_LEN,
        until,
        waiting,
        open_datagram::AwaitInitiatorProof::receive_flight,
    )?;
    let used = pending.used_psk();
    if !policy(pending.peer(), used) {
        return Err(UdpError::Rejected);
    }
    let secrets = used.zip(pending.next_psk());
    let (session, proof) = pending.admit(local)?;
    send(socket, &proof, until)?;
    remaining(until)?;
    Ok((session, proof, secrets))
}

/// One independently keyed association on an exclusively owned connected socket.
/// Initial handshake messages must arrive intact and in order.
pub struct UdpLink {
    socket: UdpSocket,
    session: Session,
    mtu: usize,
    /// The responder proof of an open handshake, repeated while the
    /// initiator has not yet sent a record (it retransmits when the proof
    /// was lost).
    unconfirmed: Unconfirmed,
    secrets: Option<(Psk, Psk)>,
}

impl UdpLink {
    /// Open profile (IM-Links: open handshake): the responder identity is learned or, with
    /// `expected`, checked. Apply your own policy to `peer()` before use.
    pub fn initiate_open(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let session = initiate_open_session(
            &socket,
            local,
            expected,
            mtu,
            timeout,
            open_datagram::Mode::Datagram,
        )?;
        Ok(Self {
            socket,
            session,
            mtu,
            unconfirmed: None,
            secrets: None,
        })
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
        let (session, next) = initiate_open_session_psk(
            &socket,
            local,
            expected,
            Some(psk),
            mtu,
            timeout,
            open_datagram::Mode::Datagram,
        )?;
        Ok(Self {
            socket,
            session,
            mtu,
            unconfirmed: None,
            secrets: next.map(|next| (psk, next)),
        })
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
        Ok(Self {
            socket,
            session,
            mtu,
            unconfirmed: Some((proof, 0)),
            secrets: used,
        })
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
        Ok(Self {
            socket,
            session,
            mtu,
            unconfirmed: Some((proof, 0)),
            secrets: None,
        })
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    /// Largest datagram this link sends or accepts.
    pub fn mtu(&self) -> usize {
        self.mtu
    }

    /// Waits until a datagram is queued, without consuming it.
    pub fn wait_readable(&self, timeout: Duration) -> Result<bool, UdpError> {
        self.socket
            .set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        match self.socket.peek(&mut [0; 1]) {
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
            // A zero length datagram or one longer than the buffer is still queued.
            #[cfg(windows)]
            Err(error) if error.raw_os_error() == Some(10040) => Ok(true),
            Err(error) => Err(error.into()),
        }
    }

    pub fn send(&mut self, plaintext: &[u8], timeout: Duration) -> Result<(), UdpError> {
        let until = deadline(timeout)?;
        let mut packet = [0; MAX_RECORD];
        let n = self.session.seal(plaintext, self.mtu, &mut packet)?;
        send(&self.socket, &packet[..n], until)
    }

    pub fn receive(&mut self, output: &mut [u8], timeout: Duration) -> Result<usize, UdpError> {
        let until = deadline(timeout)?;
        let mut packet = [0; MAX_RECORD + 1];
        let n = recv(&self.socket, &mut packet[..self.mtu + 1], until)?;
        if n > self.mtu {
            return Err(UdpError::InvalidLength);
        }
        match self.session.open(&packet[..n], output) {
            Ok(n) => {
                self.unconfirmed = None;
                Ok(n)
            }
            Err(error) => {
                repeat_proof(&mut self.unconfirmed, &self.socket, n);
                Err(error.into())
            }
        }
    }
}

/// Bounded fragmented messages over a dedicated authenticated UDP association.
pub struct UdpMessageLink<'a> {
    socket: UdpSocket,
    session: MessageSession<'a>,
    mtu: usize,
    clock: Instant,
    unconfirmed: Unconfirmed,
    secrets: Option<(Psk, Psk)>,
}

impl<'a> UdpMessageLink<'a> {
    /// Open profile (IM-Links: open handshake): learns the responder identity, or checks it
    /// against `expected`.
    pub fn initiate_open(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        mtu: usize,
        timeout: Duration,
        buffer: &'a mut [u8],
        reassembly_timeout_ms: u64,
    ) -> Result<Self, UdpError> {
        MessageSession::validate(buffer.len(), reassembly_timeout_ms)?;
        let session = initiate_open_session(
            &socket,
            local,
            expected,
            mtu,
            timeout,
            open_datagram::Mode::Fragmented,
        )?;
        Ok(Self {
            socket,
            session: MessageSession::new(session, buffer, reassembly_timeout_ms)?,
            mtu,
            clock: Instant::now(),
            unconfirmed: None,
            secrets: None,
        })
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
        buffer: &'a mut [u8],
        reassembly_timeout_ms: u64,
    ) -> Result<Self, UdpError>
    where
        F: FnOnce(PeerId) -> bool,
    {
        MessageSession::validate(buffer.len(), reassembly_timeout_ms)?;
        let (session, proof) = accept_open_session(
            admission,
            gate,
            &socket,
            local,
            policy,
            mtu,
            timeout,
            open_datagram::Mode::Fragmented,
        )?;
        Ok(Self {
            socket,
            session: MessageSession::new(session, buffer, reassembly_timeout_ms)?,
            mtu,
            clock: Instant::now(),
            unconfirmed: Some((proof, 0)),
            secrets: None,
        })
    }

    /// Like `initiate_open`, under a secret shared with the responder.
    #[allow(clippy::too_many_arguments)]
    pub fn initiate_open_psk(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        psk: Psk,
        mtu: usize,
        timeout: Duration,
        buffer: &'a mut [u8],
        reassembly_timeout_ms: u64,
    ) -> Result<Self, UdpError> {
        MessageSession::validate(buffer.len(), reassembly_timeout_ms)?;
        let (session, next) = initiate_open_session_psk(
            &socket,
            local,
            expected,
            Some(psk),
            mtu,
            timeout,
            open_datagram::Mode::Fragmented,
        )?;
        Ok(Self {
            socket,
            session: MessageSession::new(session, buffer, reassembly_timeout_ms)?,
            mtu,
            clock: Instant::now(),
            unconfirmed: None,
            secrets: next.map(|next| (psk, next)),
        })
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
        buffer: &'a mut [u8],
        reassembly_timeout_ms: u64,
    ) -> Result<Self, UdpError>
    where
        F: FnOnce(PeerId, Option<Psk>) -> bool,
    {
        MessageSession::validate(buffer.len(), reassembly_timeout_ms)?;
        let (session, proof, used) = accept_open_session_psk(
            admission,
            gate,
            &socket,
            local,
            secrets,
            policy,
            mtu,
            timeout,
            open_datagram::Mode::Fragmented,
        )?;
        Ok(Self {
            socket,
            session: MessageSession::new(session, buffer, reassembly_timeout_ms)?,
            mtu,
            clock: Instant::now(),
            unconfirmed: Some((proof, 0)),
            secrets: used,
        })
    }

    /// The secret this link runs under, when there is one.
    pub fn used_psk(&self) -> Option<Psk> {
        self.secrets.map(|(used, _)| used)
    }

    /// The secret for the next session, when this one runs under a secret.
    pub fn next_psk(&self) -> Option<Psk> {
        self.secrets.map(|(_, next)| next)
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn send_message(&mut self, message: &[u8], timeout: Duration) -> Result<u64, UdpError> {
        let until = deadline(timeout)?;
        let mut scratch = [0; MAX_RECORD];
        let mut packet = [0; MAX_RECORD];
        let mut outbound = self.session.start(message, self.mtu)?;
        for index in 0..outbound.count() {
            remaining(until)?;
            let n = outbound.seal(index, &mut scratch, &mut packet)?;
            send(&self.socket, &packet[..n], until)?;
        }
        Ok(outbound.id())
    }

    pub fn receive(&mut self, timeout: Duration) -> Result<Progress<'_>, UdpError> {
        let until = deadline(timeout)?;
        self.expire()?;
        let mut packet = [0; MAX_RECORD + 1];
        let mut scratch = [0; MAX_RECORD];
        let n = recv(&self.socket, &mut packet[..self.mtu + 1], until);
        let now = self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64;
        match n {
            Ok(n) if n <= self.mtu => match self.session.receive(&packet[..n], &mut scratch, now) {
                Ok(progress) => {
                    self.unconfirmed = None;
                    Ok(progress)
                }
                Err(error) => {
                    repeat_proof(&mut self.unconfirmed, &self.socket, n);
                    Err(error.into())
                }
            },
            Ok(_) => {
                self.session.expire(now)?;
                Err(UdpError::InvalidLength)
            }
            Err(error) => {
                self.session.expire(now)?;
                Err(error)
            }
        }
    }

    pub fn expire(&mut self) -> Result<bool, UdpError> {
        let now = self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64;
        Ok(self.session.expire(now)?)
    }
}

/// Poll-driven reliable messages over one exclusively owned UDP socket.
pub struct UdpReliableLink<'a> {
    socket: UdpSocket,
    session: ReliableSession<'a>,
    mtu: usize,
    clock: Instant,
    unconfirmed: Unconfirmed,
    secrets: Option<(Psk, Psk)>,
}

impl<'a> UdpReliableLink<'a> {
    /// Open profile (IM-Links: open handshake): learns the responder identity, or checks it
    /// against `expected`.
    pub fn initiate_open(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        config: ReliableConfig,
        timeout: Duration,
        send_buffer: &'a mut [u8],
        receive_buffer: &'a mut [u8],
    ) -> Result<Self, UdpError> {
        ReliableSession::validate(config, send_buffer.len(), receive_buffer.len())?;
        let session = initiate_open_session(
            &socket,
            local,
            expected,
            config.mtu,
            timeout,
            open_datagram::Mode::Reliable,
        )?;
        Ok(Self {
            socket,
            session: ReliableSession::new(session, send_buffer, receive_buffer, config)?,
            mtu: config.mtu,
            clock: Instant::now(),
            unconfirmed: None,
            secrets: None,
        })
    }

    /// Open profile (IM-Links: open handshake) with stateless Retry address validation.
    #[allow(clippy::too_many_arguments)]
    pub fn accept_open<F>(
        admission: &Admission,
        gate: &CookieGate,
        socket: UdpSocket,
        local: &IdentityKey,
        policy: F,
        config: ReliableConfig,
        timeout: Duration,
        send_buffer: &'a mut [u8],
        receive_buffer: &'a mut [u8],
    ) -> Result<Self, UdpError>
    where
        F: FnOnce(PeerId) -> bool,
    {
        ReliableSession::validate(config, send_buffer.len(), receive_buffer.len())?;
        let (session, proof) = accept_open_session(
            admission,
            gate,
            &socket,
            local,
            policy,
            config.mtu,
            timeout,
            open_datagram::Mode::Reliable,
        )?;
        Ok(Self {
            socket,
            session: ReliableSession::new(session, send_buffer, receive_buffer, config)?,
            mtu: config.mtu,
            clock: Instant::now(),
            unconfirmed: Some((proof, 0)),
            secrets: None,
        })
    }

    /// Like `initiate_open`, under a secret shared with the responder.
    #[allow(clippy::too_many_arguments)]
    pub fn initiate_open_psk(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: Option<PeerId>,
        psk: Psk,
        config: ReliableConfig,
        timeout: Duration,
        send_buffer: &'a mut [u8],
        receive_buffer: &'a mut [u8],
    ) -> Result<Self, UdpError> {
        ReliableSession::validate(config, send_buffer.len(), receive_buffer.len())?;
        let (session, next) = initiate_open_session_psk(
            &socket,
            local,
            expected,
            Some(psk),
            config.mtu,
            timeout,
            open_datagram::Mode::Reliable,
        )?;
        Ok(Self {
            socket,
            session: ReliableSession::new(session, send_buffer, receive_buffer, config)?,
            mtu: config.mtu,
            clock: Instant::now(),
            unconfirmed: None,
            secrets: next.map(|next| (psk, next)),
        })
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
        config: ReliableConfig,
        timeout: Duration,
        send_buffer: &'a mut [u8],
        receive_buffer: &'a mut [u8],
    ) -> Result<Self, UdpError>
    where
        F: FnOnce(PeerId, Option<Psk>) -> bool,
    {
        ReliableSession::validate(config, send_buffer.len(), receive_buffer.len())?;
        let (session, proof, used) = accept_open_session_psk(
            admission,
            gate,
            &socket,
            local,
            secrets,
            policy,
            config.mtu,
            timeout,
            open_datagram::Mode::Reliable,
        )?;
        Ok(Self {
            socket,
            session: ReliableSession::new(session, send_buffer, receive_buffer, config)?,
            mtu: config.mtu,
            clock: Instant::now(),
            unconfirmed: Some((proof, 0)),
            secrets: used,
        })
    }

    /// The secret this link runs under, when there is one.
    pub fn used_psk(&self) -> Option<Psk> {
        self.secrets.map(|(used, _)| used)
    }

    /// The secret for the next session, when this one runs under a secret.
    pub fn next_psk(&self) -> Option<Psk> {
        self.secrets.map(|(_, next)| next)
    }

    fn now(&self) -> u64 {
        self.clock.elapsed().as_millis().min(u64::MAX as u128) as u64
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
    }

    pub fn status(&self) -> SendStatus {
        self.session.status()
    }

    pub fn start(&mut self, message: &[u8]) -> Result<u64, UdpError> {
        Ok(self.session.start(message, self.now())?)
    }

    pub fn poll(&mut self, timeout: Duration) -> Result<bool, UdpError> {
        let until = deadline(timeout)?;
        let mut scratch = [0; MAX_RECORD];
        let mut packet = [0; MAX_RECORD];
        let now = self.now();
        if let Some(n) = self.session.poll(now, &mut scratch, &mut packet)? {
            send(&self.socket, &packet[..n], until)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn receive(&mut self, timeout: Duration) -> Result<Event<'_>, UdpError> {
        let until = deadline(timeout)?;
        self.session.tick(self.now())?;
        let mut packet = [0; MAX_RECORD + 1];
        let mut scratch = [0; MAX_RECORD];
        let n = recv(&self.socket, &mut packet[..self.mtu + 1], until);
        let now = self.now();
        match n {
            Ok(n) if n <= self.mtu => match self.session.receive(&packet[..n], &mut scratch, now) {
                Ok(event) => {
                    self.unconfirmed = None;
                    Ok(event)
                }
                Err(error) => {
                    repeat_proof(&mut self.unconfirmed, &self.socket, n);
                    Err(error.into())
                }
            },
            Ok(_) => {
                self.session.tick(now)?;
                Err(UdpError::InvalidLength)
            }
            Err(error) => {
                self.session.tick(now)?;
                Err(error)
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod lossy_tests;
#[cfg(test)]
mod tests;
