use crate::admission::{Admission, Error as AdmissionError};
use im_core::identity::{IdentityKey, PeerId};
use im_session::{
    datagram::{DatagramError, Flight, Initiator, Responder, Session, MAX_RECORD},
    fragment::{
        reliable::{
            Config as ReliableConfig, Error as ReliableError, Event, ReliableSession, SendStatus,
        },
        FragmentError, MessageSession, Progress,
    },
    EntropyError, SessionError, CONFIRM_LEN, FIRST_LEN, SECOND_LEN, THIRD_LEN,
};
use std::{
    io,
    net::UdpSocket,
    time::{Duration, Instant},
};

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
    HandshakeBudget,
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
const MAX_INITIAL_ATTEMPTS: usize = 4;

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
    if !(SECOND_LEN..=MAX_RECORD).contains(&mtu) {
        return Err(UdpError::InvalidMtu);
    }
    socket.peer_addr()?;
    socket.set_nonblocking(false)?;
    Ok(())
}

#[derive(Clone, Copy)]
enum Mode {
    Raw,
    Fragmented,
    Reliable,
}

fn initiate_session(
    socket: &UdpSocket,
    local: &IdentityKey,
    expected: PeerId,
    mtu: usize,
    timeout: Duration,
    mode: Mode,
) -> Result<Session, UdpError> {
    let until = deadline(timeout)?;
    prepare(socket, mtu)?;
    let (initiator, first) = match mode {
        Mode::Raw => Initiator::start(local, expected, entropy),
        Mode::Fragmented => Initiator::start_fragmented(local, expected, entropy),
        Mode::Reliable => Initiator::start_reliable(local, expected, entropy),
    }?;
    send(socket, &first, until)?;
    let mut second = [0; SECOND_LEN + 1];
    let (waiting, third) = receive_flight(
        socket,
        &mut second,
        SECOND_LEN,
        until,
        initiator,
        Initiator::receive_flight,
    )?;
    send(socket, &third, until)?;
    let mut confirmation = [0; CONFIRM_LEN + 1];
    let session = receive_flight(
        socket,
        &mut confirmation,
        CONFIRM_LEN,
        until,
        waiting,
        im_session::datagram::AwaitConfirmation::finish_flight,
    )?;
    remaining(until)?;
    Ok(session)
}

fn accept_session(
    admission: &Admission,
    socket: &UdpSocket,
    local: &IdentityKey,
    expected: PeerId,
    mtu: usize,
    timeout: Duration,
    mode: Mode,
) -> Result<Session, UdpError> {
    prepare(socket, mtu)?;
    let permit = admission
        .acquire(socket.peer_addr()?.ip(), timeout)
        .map_err(UdpError::Admission)?;
    let until = deadline(permit.timeout())?;
    let mut first = [0; FIRST_LEN + 1];
    let mut accepted = None;
    for _ in 0..MAX_INITIAL_ATTEMPTS {
        receive_handshake(socket, &mut first, FIRST_LEN, until)?;
        let result = match mode {
            Mode::Raw => Responder::accept(local, expected, entropy, &first[..FIRST_LEN]),
            Mode::Fragmented => {
                Responder::accept_fragmented(local, expected, entropy, &first[..FIRST_LEN])
            }
            Mode::Reliable => {
                Responder::accept_reliable(local, expected, entropy, &first[..FIRST_LEN])
            }
        };
        match result {
            Ok(value) => {
                accepted = Some(value);
                break;
            }
            Err(SessionError::InvalidPeerPacket) => continue,
            Err(error) => return Err(error.into()),
        }
    }
    let (responder, second) = accepted.ok_or(UdpError::HandshakeBudget)?;
    send(socket, &second, until)?;
    let mut third = [0; THIRD_LEN + 1];
    let (session, confirmation) = receive_flight(
        socket,
        &mut third,
        THIRD_LEN,
        until,
        responder,
        Responder::finish_flight,
    )?;
    send(socket, &confirmation, until)?;
    remaining(until)?;
    Ok(session)
}

/// One independently keyed association on an exclusively owned connected socket.
/// Initial handshake messages must arrive intact and in order.
pub struct UdpLink {
    socket: UdpSocket,
    session: Session,
    mtu: usize,
}

impl UdpLink {
    pub fn initiate(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: PeerId,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let session = initiate_session(&socket, local, expected, mtu, timeout, Mode::Raw)?;
        Ok(Self {
            socket,
            session,
            mtu,
        })
    }

    pub fn accept(
        admission: &Admission,
        socket: UdpSocket,
        local: &IdentityKey,
        expected: PeerId,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let session = accept_session(admission, &socket, local, expected, mtu, timeout, Mode::Raw)?;
        Ok(Self {
            socket,
            session,
            mtu,
        })
    }

    pub fn peer(&self) -> PeerId {
        self.session.peer()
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
        Ok(self.session.open(&packet[..n], output)?)
    }
}

/// Bounded fragmented messages over a dedicated authenticated UDP association.
pub struct UdpMessageLink<'a> {
    socket: UdpSocket,
    session: MessageSession<'a>,
    mtu: usize,
    clock: Instant,
}

impl<'a> UdpMessageLink<'a> {
    pub fn initiate(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: PeerId,
        mtu: usize,
        timeout: Duration,
        buffer: &'a mut [u8],
        reassembly_timeout_ms: u64,
    ) -> Result<Self, UdpError> {
        MessageSession::validate(buffer.len(), reassembly_timeout_ms)?;
        let session = initiate_session(&socket, local, expected, mtu, timeout, Mode::Fragmented)?;
        Ok(Self {
            socket,
            session: MessageSession::new(session, buffer, reassembly_timeout_ms)?,
            mtu,
            clock: Instant::now(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn accept(
        admission: &Admission,
        socket: UdpSocket,
        local: &IdentityKey,
        expected: PeerId,
        mtu: usize,
        timeout: Duration,
        buffer: &'a mut [u8],
        reassembly_timeout_ms: u64,
    ) -> Result<Self, UdpError> {
        MessageSession::validate(buffer.len(), reassembly_timeout_ms)?;
        let session = accept_session(
            admission,
            &socket,
            local,
            expected,
            mtu,
            timeout,
            Mode::Fragmented,
        )?;
        Ok(Self {
            socket,
            session: MessageSession::new(session, buffer, reassembly_timeout_ms)?,
            mtu,
            clock: Instant::now(),
        })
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
            Ok(n) if n <= self.mtu => Ok(self.session.receive(&packet[..n], &mut scratch, now)?),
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
}

impl<'a> UdpReliableLink<'a> {
    pub fn initiate(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: PeerId,
        config: ReliableConfig,
        timeout: Duration,
        send_buffer: &'a mut [u8],
        receive_buffer: &'a mut [u8],
    ) -> Result<Self, UdpError> {
        ReliableSession::validate(config, send_buffer.len(), receive_buffer.len())?;
        let session = initiate_session(
            &socket,
            local,
            expected,
            config.mtu,
            timeout,
            Mode::Reliable,
        )?;
        Ok(Self {
            socket,
            session: ReliableSession::new(session, send_buffer, receive_buffer, config)?,
            mtu: config.mtu,
            clock: Instant::now(),
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn accept(
        admission: &Admission,
        socket: UdpSocket,
        local: &IdentityKey,
        expected: PeerId,
        config: ReliableConfig,
        timeout: Duration,
        send_buffer: &'a mut [u8],
        receive_buffer: &'a mut [u8],
    ) -> Result<Self, UdpError> {
        ReliableSession::validate(config, send_buffer.len(), receive_buffer.len())?;
        let session = accept_session(
            admission,
            &socket,
            local,
            expected,
            config.mtu,
            timeout,
            Mode::Reliable,
        )?;
        Ok(Self {
            socket,
            session: ReliableSession::new(session, send_buffer, receive_buffer, config)?,
            mtu: config.mtu,
            clock: Instant::now(),
        })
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
            Ok(n) if n <= self.mtu => Ok(self.session.receive(&packet[..n], &mut scratch, now)?),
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
mod tests;
