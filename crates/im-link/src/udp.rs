use im_core::identity::{IdentityKey, PeerId};
use im_session::{
    datagram::{DatagramError, Initiator, Responder, Session, MAX_RECORD},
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
    Handshake(SessionError),
    Datagram(DatagramError),
    InvalidMtu,
    InvalidLength,
    Timeout,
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

fn receive_handshake(
    socket: &UdpSocket,
    output: &mut [u8],
    expected: usize,
    until: Instant,
) -> Result<(), UdpError> {
    if output.len() != expected + 1 || recv(socket, output, until)? != expected {
        return Err(UdpError::InvalidLength);
    }
    Ok(())
}

fn prepare(socket: &UdpSocket, mtu: usize) -> Result<(), UdpError> {
    if !(SECOND_LEN..=MAX_RECORD).contains(&mtu) {
        return Err(UdpError::InvalidMtu);
    }
    socket.peer_addr()?;
    socket.set_nonblocking(false)?;
    Ok(())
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
        let until = deadline(timeout)?;
        prepare(&socket, mtu)?;
        let (initiator, first) = Initiator::start(local, expected, entropy)?;
        send(&socket, &first, until)?;
        let mut second = [0; SECOND_LEN + 1];
        receive_handshake(&socket, &mut second, SECOND_LEN, until)?;
        let (waiting, third) = initiator.receive(&second[..SECOND_LEN])?;
        send(&socket, &third, until)?;
        let mut confirmation = [0; CONFIRM_LEN + 1];
        receive_handshake(&socket, &mut confirmation, CONFIRM_LEN, until)?;
        let session = waiting.finish(&confirmation[..CONFIRM_LEN])?;
        remaining(until)?;
        Ok(Self {
            socket,
            session,
            mtu,
        })
    }

    pub fn accept(
        socket: UdpSocket,
        local: &IdentityKey,
        expected: PeerId,
        mtu: usize,
        timeout: Duration,
    ) -> Result<Self, UdpError> {
        let until = deadline(timeout)?;
        prepare(&socket, mtu)?;
        let mut first = [0; FIRST_LEN + 1];
        receive_handshake(&socket, &mut first, FIRST_LEN, until)?;
        let (responder, second) = Responder::accept(local, expected, entropy, &first[..FIRST_LEN])?;
        send(&socket, &second, until)?;
        let mut third = [0; THIRD_LEN + 1];
        receive_handshake(&socket, &mut third, THIRD_LEN, until)?;
        let (session, confirmation) = responder.finish(&third[..THIRD_LEN])?;
        send(&socket, &confirmation, until)?;
        remaining(until)?;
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

#[cfg(test)]
mod tests;
