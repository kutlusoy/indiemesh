use super::{Profile, SessionError, TAG_LEN};
use im_core::{
    identity::PeerId,
    replay::{ReplayError, ReplayWindow},
};
use snow::StatelessTransportState;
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

/// A malformed unauthenticated flight can be discarded only when Snow restored its state.
pub enum Flight<T, S> {
    Accepted(T),
    Discard(S, SessionError),
    Fatal(SessionError),
}

pub(crate) fn discardable(error: &snow::Error) -> bool {
    matches!(
        error,
        snow::Error::Decrypt | snow::Error::Dh | snow::Error::Input
    )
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
    pub(crate) fn new(noise: StatelessTransportState, peer: PeerId, profile: Profile) -> Self {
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
