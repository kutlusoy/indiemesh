use super::{
    create_handshake, exact, verify_peer, EntropySource, Profile, SessionError, CONFIRM_LEN,
    FIRST_LEN, SECOND_LEN, TAG_LEN, THIRD_LEN,
};
use im_core::{
    identity::{IdentityKey, PeerId, SIGNATURE_LEN},
    replay::{ReplayError, ReplayWindow},
};
use snow::{HandshakeState, StatelessTransportState};
use zeroize::Zeroize;

pub const SEQUENCE_LEN: usize = 8;
pub const OVERHEAD: usize = SEQUENCE_LEN + TAG_LEN;
pub const MAX_RECORD: usize = im_core::MAX_PAYLOAD_LEN;
pub const MAX_PLAINTEXT: usize = MAX_RECORD - OVERHEAD;
pub const MAX_SEQUENCE: u64 = 1 << 20;

pub fn payload_limit(mtu: usize) -> Option<usize> {
    mtu.min(MAX_RECORD).checked_sub(OVERHEAD)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DatagramError {
    InvalidLength,
    BufferTooSmall,
    InvalidSequence,
    SequenceExhausted,
    Authentication,
    Replay(ReplayError),
    Noise,
    Closed,
    WrongProfile,
}

pub struct Initiator {
    noise: HandshakeState,
    expected: PeerId,
    proof: [u8; SIGNATURE_LEN],
    profile: Profile,
}

impl Initiator {
    pub fn start(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        Self::start_profile(local, expected, entropy, Profile::Datagram)
    }

    pub fn start_fragmented(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        Self::start_profile(local, expected, entropy, Profile::Fragmented)
    }

    pub fn start_reliable(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        Self::start_profile(local, expected, entropy, Profile::Reliable)
    }

    fn start_profile(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
        profile: Profile,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        let (mut noise, proof) = create_handshake(local, expected, entropy, true, profile)?;
        let mut message = [0; FIRST_LEN];
        exact(noise.write_message(&[], &mut message)?, FIRST_LEN)?;
        Ok((
            Self {
                noise,
                expected,
                proof,
                profile,
            },
            message,
        ))
    }

    pub fn receive(
        mut self,
        message: &[u8],
    ) -> Result<(AwaitConfirmation, [u8; THIRD_LEN]), SessionError> {
        exact(message.len(), SECOND_LEN)?;
        let mut proof = [0; SIGNATURE_LEN];
        exact(self.noise.read_message(message, &mut proof)?, SIGNATURE_LEN)?;
        verify_peer(&self.noise, self.expected, &proof, self.profile)?;
        let mut response = [0; THIRD_LEN];
        exact(
            self.noise.write_message(&self.proof, &mut response)?,
            THIRD_LEN,
        )?;
        let noise = self.noise.into_stateless_transport_mode()?;
        Ok((
            AwaitConfirmation {
                noise,
                peer: self.expected,
                profile: self.profile,
            },
            response,
        ))
    }
}

pub struct Responder {
    noise: HandshakeState,
    expected: PeerId,
    profile: Profile,
}

impl Responder {
    pub fn accept(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
        message: &[u8],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        Self::accept_profile(local, expected, entropy, message, Profile::Datagram)
    }

    pub fn accept_fragmented(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
        message: &[u8],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        Self::accept_profile(local, expected, entropy, message, Profile::Fragmented)
    }

    pub fn accept_reliable(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
        message: &[u8],
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        Self::accept_profile(local, expected, entropy, message, Profile::Reliable)
    }

    fn accept_profile(
        local: &IdentityKey,
        expected: PeerId,
        entropy: EntropySource,
        message: &[u8],
        profile: Profile,
    ) -> Result<(Self, [u8; SECOND_LEN]), SessionError> {
        exact(message.len(), FIRST_LEN)?;
        let (mut noise, proof) = create_handshake(local, expected, entropy, false, profile)?;
        exact(noise.read_message(message, &mut [])?, 0)?;
        let mut response = [0; SECOND_LEN];
        exact(noise.write_message(&proof, &mut response)?, SECOND_LEN)?;
        Ok((
            Self {
                noise,
                expected,
                profile,
            },
            response,
        ))
    }

    pub fn finish(mut self, message: &[u8]) -> Result<(Session, [u8; CONFIRM_LEN]), SessionError> {
        exact(message.len(), THIRD_LEN)?;
        let mut proof = [0; SIGNATURE_LEN];
        exact(self.noise.read_message(message, &mut proof)?, SIGNATURE_LEN)?;
        verify_peer(&self.noise, self.expected, &proof, self.profile)?;
        let noise = self.noise.into_stateless_transport_mode()?;
        let mut confirmation = [0; CONFIRM_LEN];
        exact(noise.write_message(0, &[], &mut confirmation)?, CONFIRM_LEN)?;
        Ok((
            Session::new(noise, self.expected, self.profile),
            confirmation,
        ))
    }
}

pub struct AwaitConfirmation {
    noise: StatelessTransportState,
    peer: PeerId,
    profile: Profile,
}

impl AwaitConfirmation {
    pub fn finish(self, message: &[u8]) -> Result<Session, SessionError> {
        exact(message.len(), CONFIRM_LEN)?;
        exact(self.noise.read_message(0, message, &mut [])?, 0)?;
        Ok(Session::new(self.noise, self.peer, self.profile))
    }
}

/// One authenticated datagram association with independent directional keys.
pub struct Session {
    noise: Option<StatelessTransportState>,
    peer: PeerId,
    next_sequence: u64,
    replay: ReplayWindow,
    profile: Profile,
}

impl Session {
    fn new(noise: StatelessTransportState, peer: PeerId, profile: Profile) -> Self {
        Self {
            noise: Some(noise),
            peer,
            next_sequence: 1,
            replay: ReplayWindow::new(),
            profile,
        }
    }

    pub fn peer(&self) -> PeerId {
        self.peer
    }

    pub(crate) fn is_fragmented(&self) -> bool {
        self.profile == Profile::Fragmented
    }

    pub(crate) fn is_reliable(&self) -> bool {
        self.profile == Profile::Reliable
    }

    pub fn seal(
        &mut self,
        plaintext: &[u8],
        mtu: usize,
        output: &mut [u8],
    ) -> Result<usize, DatagramError> {
        if self.profile != Profile::Datagram {
            return Err(DatagramError::WrongProfile);
        }
        self.seal_record(plaintext, mtu, output)
    }

    pub(crate) fn seal_record(
        &mut self,
        plaintext: &[u8],
        mtu: usize,
        output: &mut [u8],
    ) -> Result<usize, DatagramError> {
        if self.noise.is_none() {
            return Err(DatagramError::Closed);
        }
        let limit = payload_limit(mtu).ok_or(DatagramError::InvalidLength)?;
        if plaintext.len() > limit {
            return Err(DatagramError::InvalidLength);
        }
        let length = plaintext.len() + OVERHEAD;
        if output.len() < length {
            return Err(DatagramError::BufferTooSmall);
        }
        if self.next_sequence > MAX_SEQUENCE {
            return Err(DatagramError::SequenceExhausted);
        }
        let sequence = self.next_sequence;
        self.next_sequence += 1;
        let noise = self.noise.take().ok_or(DatagramError::Closed)?;
        let (header, ciphertext) = output[..length].split_at_mut(SEQUENCE_LEN);
        header.copy_from_slice(&sequence.to_be_bytes());
        match noise.write_message_with_additional_data(sequence, header, plaintext, ciphertext) {
            Ok(n) if n == plaintext.len() + TAG_LEN => {
                self.noise = Some(noise);
                Ok(length)
            }
            _ => {
                output[..length].zeroize();
                Err(DatagramError::Noise)
            }
        }
    }

    pub fn open(&mut self, record: &[u8], output: &mut [u8]) -> Result<usize, DatagramError> {
        if self.profile != Profile::Datagram {
            return Err(DatagramError::WrongProfile);
        }
        self.open_record(record, output)
    }

    pub(crate) fn open_record(
        &mut self,
        record: &[u8],
        output: &mut [u8],
    ) -> Result<usize, DatagramError> {
        let noise = self.noise.as_ref().ok_or(DatagramError::Closed)?;
        if !(OVERHEAD..=MAX_RECORD).contains(&record.len()) {
            return Err(DatagramError::InvalidLength);
        }
        let length = record.len() - OVERHEAD;
        if output.len() < length {
            return Err(DatagramError::BufferTooSmall);
        }
        let (header, ciphertext) = record.split_at(SEQUENCE_LEN);
        let mut bytes = [0; SEQUENCE_LEN];
        bytes.copy_from_slice(header);
        let sequence = u64::from_be_bytes(bytes);
        if sequence == 0 || sequence > MAX_SEQUENCE {
            return Err(DatagramError::InvalidSequence);
        }
        match noise.read_message_with_additional_data(
            sequence,
            header,
            ciphertext,
            &mut output[..length],
        ) {
            Ok(n) if n == length => {}
            _ => {
                output[..length].zeroize();
                return Err(DatagramError::Authentication);
            }
        }
        if let Err(error) = self.replay.record_authenticated(sequence) {
            output[..length].zeroize();
            return Err(DatagramError::Replay(error));
        }
        Ok(length)
    }
}

#[cfg(test)]
mod tests;
