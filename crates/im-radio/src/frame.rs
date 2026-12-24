//! Serial messages between host and dongle.

use crate::{Info, MAX_FRAME};
use alloc::{vec, vec::Vec};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Region {
    Eu868 = 1,
    Us915 = 2,
    As923 = 3,
    /// ESP-NOW and other licence free carriers with no duty cycle.
    Open = 4,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Message {
    /// Host to dongle: who are you.
    Ask,
    /// Dongle to host.
    Info(Info),
    SetRegion(Region),
    /// Host to dongle: transmit one frame.
    Send(Vec<u8>),
    /// Dongle to host: why the last frame was not sent (1 no region, 2 budget).
    Refused(u8),
    /// Dongle to host: a frame was heard.
    Recv {
        rssi: i8,
        snr: i8,
        data: Vec<u8>,
    },
}

const ASK: u8 = 1;
const INFO: u8 = 2;
const REGION: u8 = 3;
const SEND: u8 = 4;
const REFUSED: u8 = 5;
const RECV: u8 = 6;

pub fn crc16(data: &[u8]) -> u16 {
    let mut crc = 0xFFFFu16;
    for byte in data {
        crc ^= u16::from(*byte) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    crc
}

/// Consistent overhead byte stuffing: no zero octet in the output.
pub fn cobs_encode(input: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8];
    let mut code_at = 0;
    let mut code = 1u8;
    for &b in input {
        if b == 0 {
            out[code_at] = code;
            code_at = out.len();
            out.push(0);
            code = 1;
        } else {
            out.push(b);
            code += 1;
            if code == 0xFF {
                out[code_at] = code;
                code_at = out.len();
                out.push(0);
                code = 1;
            }
        }
    }
    out[code_at] = code;
    out
}

pub fn cobs_decode(input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        let code = usize::from(input[i]);
        if code == 0 || i + code > input.len() {
            return None;
        }
        out.extend_from_slice(&input[i + 1..i + code]);
        i += code;
        if code != 0xFF && i < input.len() {
            out.push(0);
        }
    }
    Some(out)
}

impl Message {
    /// The bytes on the wire, ended by the zero delimiter.
    pub fn encode(&self) -> Vec<u8> {
        let mut raw = Vec::new();
        match self {
            Self::Ask => raw.push(ASK),
            Self::Info(i) => {
                raw.extend([INFO, i.class]);
                raw.extend(i.mtu.to_be_bytes());
                raw.extend(i.budget.to_be_bytes());
                raw.extend(i.cost.to_be_bytes());
            }
            Self::SetRegion(r) => raw.extend([REGION, *r as u8]),
            Self::Send(d) => {
                raw.push(SEND);
                raw.extend(d);
            }
            Self::Refused(why) => raw.extend([REFUSED, *why]),
            Self::Recv { rssi, snr, data } => {
                raw.extend([RECV, *rssi as u8, *snr as u8]);
                raw.extend(data);
            }
        }
        let crc = crc16(&raw);
        raw.extend(crc.to_be_bytes());
        let mut out = cobs_encode(&raw);
        out.push(0);
        out
    }

    /// `bytes` is one frame without its delimiter. Strict: anything wrong is `None`.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let raw = cobs_decode(bytes)?;
        let (body, crc) = raw.split_at(raw.len().checked_sub(2)?);
        if crc16(body) != u16::from_be_bytes([crc[0], crc[1]]) {
            return None;
        }
        let (kind, rest) = body.split_first()?;
        match (*kind, rest) {
            (ASK, []) => Some(Self::Ask),
            (INFO, [class, m0, m1, b0, b1, b2, b3, c0, c1]) => Some(Self::Info(Info {
                class: *class,
                mtu: u16::from_be_bytes([*m0, *m1]),
                budget: u32::from_be_bytes([*b0, *b1, *b2, *b3]),
                cost: u16::from_be_bytes([*c0, *c1]),
            })),
            (REGION, [r]) => Some(Self::SetRegion(match r {
                1 => Region::Eu868,
                2 => Region::Us915,
                3 => Region::As923,
                4 => Region::Open,
                _ => return None,
            })),
            (SEND, d) if !d.is_empty() && d.len() <= MAX_FRAME => Some(Self::Send(d.to_vec())),
            (REFUSED, [why]) => Some(Self::Refused(*why)),
            (RECV, [rssi, snr, d @ ..]) if !d.is_empty() && d.len() <= MAX_FRAME => {
                Some(Self::Recv {
                    rssi: *rssi as i8,
                    snr: *snr as i8,
                    data: d.to_vec(),
                })
            }
            _ => None,
        }
    }
}
