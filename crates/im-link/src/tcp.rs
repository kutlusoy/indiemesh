use crate::admission::{Admission, Error as AdmissionError};
use im_core::identity::{IdentityKey, PeerId};
use im_session::{open, EntropyError, Psk, Session, SessionError, MAX_PLAINTEXT, TAG_LEN};
use std::{
    io::{self, Read, Write},
    net::{Shutdown, TcpStream},
    time::{Duration, Instant},
};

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
    next_psk: Option<Psk>,
    used_psk: Option<Psk>,
}

impl TcpLink {
    /// Open profile (IM-Links: open handshake): the responder identity is learned, or checked
    /// against `expected` when given. The caller applies its own policy to
    /// `peer()` before using the link.
    pub fn initiate_open(
        stream: TcpStream,
        local: &IdentityKey,
        expected: Option<PeerId>,
        timeout: Duration,
    ) -> Result<Self, LinkError> {
        Self::initiate(stream, local, expected, None, timeout)
    }

    /// Like `initiate_open`, under a secret shared with the responder.
    pub fn initiate_open_psk(
        stream: TcpStream,
        local: &IdentityKey,
        expected: Option<PeerId>,
        psk: Psk,
        timeout: Duration,
    ) -> Result<Self, LinkError> {
        Self::initiate(stream, local, expected, Some(psk), timeout)
    }

    fn initiate(
        mut stream: TcpStream,
        local: &IdentityKey,
        expected: Option<PeerId>,
        psk: Option<Psk>,
        timeout: Duration,
    ) -> Result<Self, LinkError> {
        let until = deadline(timeout)?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let (initiator, first) = match psk {
            None => {
                let (initiator, first) = open::Initiator::start(local, expected, entropy)?;
                let mut message = [open::PLAIN_SUITE; 1 + open::FIRST_LEN];
                message[1..].copy_from_slice(&first);
                (initiator, message.to_vec())
            }
            Some(psk) => {
                let (initiator, first) = open::Initiator::start_psk(local, expected, psk, entropy)?;
                let mut message = [open::PSK_SUITE; 1 + open::FIRST_PSK_LEN];
                message[1..].copy_from_slice(&first);
                (initiator, message.to_vec())
            }
        };
        write_all(&mut stream, &first, until)?;
        let mut second = [0; open::SECOND_LEN];
        read_exact(&mut stream, &mut second, until)?;
        let (waiting, third, proof) = initiator.receive(local, &second)?;
        let next = waiting.next_psk();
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
            next_psk: next,
            used_psk: psk,
        })
    }

    /// Open profile (IM-Links: open handshake): any initiator may connect. `policy` decides on
    /// the authenticated initiator identity before this node signs its own
    /// proof; a refusal closes the connection without a reply.
    pub fn accept_open<F>(
        admission: &Admission,
        stream: TcpStream,
        local: &IdentityKey,
        policy: F,
        timeout: Duration,
    ) -> Result<Self, LinkError>
    where
        F: FnOnce(PeerId) -> bool,
    {
        Self::accept(
            admission,
            stream,
            local,
            &[],
            |peer, _| policy(peer),
            timeout,
        )
    }

    /// Like `accept_open`, and also serves initiators that name one of the
    /// `secrets`. `policy` is told whether a secret was used.
    pub fn accept_open_psk<F>(
        admission: &Admission,
        stream: TcpStream,
        local: &IdentityKey,
        secrets: &[Psk],
        policy: F,
        timeout: Duration,
    ) -> Result<Self, LinkError>
    where
        F: FnOnce(PeerId, Option<Psk>) -> bool,
    {
        Self::accept(admission, stream, local, secrets, policy, timeout)
    }

    fn accept<F>(
        admission: &Admission,
        mut stream: TcpStream,
        local: &IdentityKey,
        secrets: &[Psk],
        policy: F,
        timeout: Duration,
    ) -> Result<Self, LinkError>
    where
        F: FnOnce(PeerId, Option<Psk>) -> bool,
    {
        let permit = admission
            .acquire(stream.peer_addr()?.ip(), timeout)
            .map_err(LinkError::Admission)?;
        let until = deadline(permit.timeout())?;
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        let mut suite = [0; 1];
        read_exact(&mut stream, &mut suite, until)?;
        let (responder, second) = match suite[0] {
            open::PLAIN_SUITE => {
                let mut first = [0; open::FIRST_LEN];
                read_exact(&mut stream, &mut first, until)?;
                open::Responder::accept(local, entropy, &first)?
            }
            open::PSK_SUITE if !secrets.is_empty() => {
                let mut first = [0; open::FIRST_PSK_LEN];
                read_exact(&mut stream, &mut first, until)?;
                open::Responder::accept_psk(local, entropy, &first, secrets)?
            }
            _ => return Err(LinkError::Rejected),
        };
        write_all(&mut stream, &second, until)?;
        let mut flight = [0; open::THIRD_LEN + open::PROOF_RECORD_LEN];
        read_exact(&mut stream, &mut flight, until)?;
        let pending = responder.receive(
            local,
            &flight[..open::THIRD_LEN],
            &flight[open::THIRD_LEN..],
        )?;
        if !policy(pending.peer(), pending.used_psk()) {
            let _ = stream.shutdown(Shutdown::Both);
            return Err(LinkError::Rejected);
        }
        let next = pending.next_psk();
        let used = pending.used_psk();
        let (session, proof) = pending.admit(local)?;
        write_all(&mut stream, &proof, until)?;
        remaining(until)?;
        Ok(Self {
            stream,
            peer: session.peer(),
            session: Some(session),
            next_psk: next,
            used_psk: used,
        })
    }

    /// The secret this link runs under, when there is one.
    pub fn used_psk(&self) -> Option<Psk> {
        self.used_psk
    }

    /// The secret for the next session with this peer, when a secret was used.
    pub fn next_psk(&self) -> Option<Psk> {
        self.next_psk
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
            Ok(_) => {}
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

impl Drop for TcpLink {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests;
