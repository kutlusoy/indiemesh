#![no_std]
#![forbid(unsafe_code)]

pub mod address;
pub mod identity;
pub mod path;
pub mod replay;
pub mod trust;

pub const HEADER_LEN: usize = 8;
pub const MAX_PAYLOAD_LEN: usize = 4096;
const MAGIC: [u8; 2] = *b"IM";
const VERSION: u8 = 0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    Truncated,
    InvalidMagic,
    UnsupportedVersion,
    InvalidReserved,
    PayloadTooLarge,
    LengthMismatch,
    BufferTooSmall,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Frame<'a> {
    pub kind: u8,
    pub payload: &'a [u8],
}

impl<'a> Frame<'a> {
    pub fn decode(input: &'a [u8]) -> Result<Self, FrameError> {
        if input.len() < HEADER_LEN {
            return Err(FrameError::Truncated);
        }
        if input[..2] != MAGIC {
            return Err(FrameError::InvalidMagic);
        }
        if input[2] != VERSION {
            return Err(FrameError::UnsupportedVersion);
        }
        if input[6] != 0 || input[7] != 0 {
            return Err(FrameError::InvalidReserved);
        }
        let length = usize::from(u16::from_be_bytes([input[4], input[5]]));
        if length > MAX_PAYLOAD_LEN {
            return Err(FrameError::PayloadTooLarge);
        }
        if input.len() != HEADER_LEN + length {
            return Err(FrameError::LengthMismatch);
        }
        Ok(Self {
            kind: input[3],
            payload: &input[HEADER_LEN..],
        })
    }

    pub fn encode(&self, output: &mut [u8]) -> Result<usize, FrameError> {
        let length = self.payload.len();
        if length > MAX_PAYLOAD_LEN {
            return Err(FrameError::PayloadTooLarge);
        }
        let total = HEADER_LEN + length;
        if output.len() < total {
            return Err(FrameError::BufferTooSmall);
        }
        output[..2].copy_from_slice(&MAGIC);
        output[2] = VERSION;
        output[3] = self.kind;
        output[4..6].copy_from_slice(&(length as u16).to_be_bytes());
        output[6..8].fill(0);
        output[HEADER_LEN..total].copy_from_slice(self.payload);
        Ok(total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn golden_vector() {
        let frame = Frame {
            kind: 7,
            payload: b"abc",
        };
        let mut buffer = [0xff; 16];
        let length = frame.encode(&mut buffer).unwrap();
        assert_eq!(&buffer[..length], b"IM\0\x07\0\x03\0\0abc");
        assert_eq!(Frame::decode(&buffer[..length]), Ok(frame));
        assert_eq!(buffer[length], 0xff);
    }

    #[test]
    fn empty_payload() {
        let frame = Frame {
            kind: 0,
            payload: b"",
        };
        let mut buffer = [0; HEADER_LEN];
        assert_eq!(frame.encode(&mut buffer), Ok(HEADER_LEN));
        assert_eq!(Frame::decode(&buffer), Ok(frame));
    }

    #[test]
    fn maximum_payload() {
        let payload = [0x42; MAX_PAYLOAD_LEN];
        let frame = Frame {
            kind: 255,
            payload: &payload,
        };
        let mut buffer = [0; HEADER_LEN + MAX_PAYLOAD_LEN];
        assert_eq!(frame.encode(&mut buffer), Ok(buffer.len()));
        assert_eq!(Frame::decode(&buffer), Ok(frame));
    }

    #[test]
    fn rejects_oversized_payload() {
        let payload = [0; MAX_PAYLOAD_LEN + 1];
        let mut buffer = [0; HEADER_LEN + MAX_PAYLOAD_LEN + 1];
        assert_eq!(
            Frame {
                kind: 0,
                payload: &payload
            }
            .encode(&mut buffer),
            Err(FrameError::PayloadTooLarge)
        );
        assert_eq!(
            Frame::decode(b"IM\0\0\x10\x01\0\0"),
            Err(FrameError::PayloadTooLarge)
        );
    }

    #[test]
    fn rejects_all_truncations_and_trailing_bytes() {
        let input = b"IM\0\x07\0\x03\0\0abc";
        for length in 0..input.len() {
            assert!(Frame::decode(&input[..length]).is_err());
        }
        assert_eq!(
            Frame::decode(b"IM\0\x07\0\x03\0\0abcd"),
            Err(FrameError::LengthMismatch)
        );
    }

    #[test]
    fn rejects_invalid_header() {
        assert_eq!(
            Frame::decode(b"XX\0\0\0\0\0\0"),
            Err(FrameError::InvalidMagic)
        );
        assert_eq!(
            Frame::decode(b"IM\x01\0\0\0\0\0"),
            Err(FrameError::UnsupportedVersion)
        );
        assert_eq!(
            Frame::decode(b"IM\0\0\0\0\0\x01"),
            Err(FrameError::InvalidReserved)
        );
    }

    #[test]
    fn failed_encode_does_not_modify_buffer() {
        let mut buffer = [0x55; HEADER_LEN];
        assert_eq!(
            Frame {
                kind: 1,
                payload: b"a"
            }
            .encode(&mut buffer),
            Err(FrameError::BufferTooSmall)
        );
        assert_eq!(buffer, [0x55; HEADER_LEN]);
    }
}
