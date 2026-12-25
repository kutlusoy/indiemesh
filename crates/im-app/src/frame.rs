//! Channel frames inside an end-to-end session (IM-Applications: interface).
//! The layout is provisional until the first interoperability test.

use crate::{Mode, Reason, ServiceId, SERVICE_LEN};

pub const HEADER_LEN: usize = 5;
pub const MAX_BODY: usize = im_session::MAX_PLAINTEXT - HEADER_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameError {
    Truncated,
    UnknownKind,
    InvalidLength,
    InvalidMode,
    InvalidReason,
    InvalidChannel,
    BufferTooSmall,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Frame<'a> {
    Open {
        channel: u32,
        service: ServiceId,
        mode: Mode,
        window: u32,
    },
    Accept {
        channel: u32,
        window: u32,
    },
    Reject {
        channel: u32,
        reason: Reason,
    },
    Data {
        channel: u32,
        data: &'a [u8],
    },
    Credit {
        channel: u32,
        amount: u32,
    },
    Fin {
        channel: u32,
    },
    Reset {
        channel: u32,
    },
    Datagram {
        service: ServiceId,
        data: &'a [u8],
    },
    /// A routing frame of `im-route` (IM-Routing: routing), relayed hop by hop.
    Route {
        data: &'a [u8],
    },
    /// Addresses of other nodes between direct neighbours (IM-Routing: address book).
    Peers {
        data: &'a [u8],
    },
    /// A question or answer of the update transport between direct neighbours
    /// (IM-Radio: updates over the air, `im-update::fetch`).
    Update {
        data: &'a [u8],
    },
}

const OPEN: u8 = 1;
const ACCEPT: u8 = 2;
const REJECT: u8 = 3;
const DATA: u8 = 4;
const CREDIT: u8 = 5;
const FIN: u8 = 6;
const RESET: u8 = 7;
const DATAGRAM: u8 = 8;
const ROUTE: u8 = 9;
const PEERS: u8 = 10;
const UPDATE: u8 = 11;

fn put(out: &mut [u8], kind: u8, channel: u32, body: &[&[u8]]) -> Result<usize, FrameError> {
    let length = HEADER_LEN + body.iter().map(|part| part.len()).sum::<usize>();
    if length > HEADER_LEN + MAX_BODY || out.len() < length {
        return Err(FrameError::BufferTooSmall);
    }
    out[0] = kind;
    out[1..HEADER_LEN].copy_from_slice(&channel.to_be_bytes());
    let mut at = HEADER_LEN;
    for part in body {
        out[at..at + part.len()].copy_from_slice(part);
        at += part.len();
    }
    Ok(length)
}

impl Frame<'_> {
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, FrameError> {
        match *self {
            Self::Open {
                channel,
                service,
                mode,
                window,
            } => put(
                out,
                OPEN,
                channel,
                &[service.as_bytes(), &[mode.code()], &window.to_be_bytes()],
            ),
            Self::Accept { channel, window } => put(out, ACCEPT, channel, &[&window.to_be_bytes()]),
            Self::Reject { channel, reason } => put(out, REJECT, channel, &[&[reason.code()]]),
            Self::Data { channel, data } => put(out, DATA, channel, &[data]),
            Self::Credit { channel, amount } => put(out, CREDIT, channel, &[&amount.to_be_bytes()]),
            Self::Fin { channel } => put(out, FIN, channel, &[]),
            Self::Reset { channel } => put(out, RESET, channel, &[]),
            Self::Datagram { service, data } => put(out, DATAGRAM, 0, &[service.as_bytes(), data]),
            Self::Route { data } => put(out, ROUTE, 0, &[data]),
            Self::Peers { data } => put(out, PEERS, 0, &[data]),
            Self::Update { data } => put(out, UPDATE, 0, &[data]),
        }
    }
}

fn word(bytes: &[u8]) -> Result<u32, FrameError> {
    let bytes: [u8; 4] = bytes.try_into().map_err(|_| FrameError::InvalidLength)?;
    Ok(u32::from_be_bytes(bytes))
}

pub fn decode(bytes: &[u8]) -> Result<Frame<'_>, FrameError> {
    if bytes.len() < HEADER_LEN {
        return Err(FrameError::Truncated);
    }
    let channel = word(&bytes[1..HEADER_LEN])?;
    let body = &bytes[HEADER_LEN..];
    if bytes[0] == DATAGRAM {
        if channel != 0 || body.len() < SERVICE_LEN {
            return Err(FrameError::InvalidLength);
        }
        let (service, data) = body.split_at(SERVICE_LEN);
        return Ok(Frame::Datagram {
            service: ServiceId::from_bytes(service.try_into().map_err(|_| FrameError::Truncated)?),
            data,
        });
    }
    if bytes[0] == ROUTE || bytes[0] == PEERS || bytes[0] == UPDATE {
        if channel != 0 || body.is_empty() {
            return Err(FrameError::InvalidLength);
        }
        return Ok(match bytes[0] {
            ROUTE => Frame::Route { data: body },
            PEERS => Frame::Peers { data: body },
            _ => Frame::Update { data: body },
        });
    }
    if channel == 0 {
        return Err(FrameError::InvalidChannel);
    }
    match bytes[0] {
        OPEN => {
            if body.len() != SERVICE_LEN + 1 + 4 {
                return Err(FrameError::InvalidLength);
            }
            Ok(Frame::Open {
                channel,
                service: ServiceId::from_bytes(
                    body[..SERVICE_LEN]
                        .try_into()
                        .map_err(|_| FrameError::Truncated)?,
                ),
                mode: Mode::from_code(body[SERVICE_LEN]).ok_or(FrameError::InvalidMode)?,
                window: word(&body[SERVICE_LEN + 1..])?,
            })
        }
        ACCEPT => Ok(Frame::Accept {
            channel,
            window: word(body)?,
        }),
        REJECT => {
            if body.len() != 1 {
                return Err(FrameError::InvalidLength);
            }
            Ok(Frame::Reject {
                channel,
                reason: Reason::from_code(body[0]).ok_or(FrameError::InvalidReason)?,
            })
        }
        DATA => Ok(Frame::Data {
            channel,
            data: body,
        }),
        CREDIT => {
            let amount = word(body)?;
            if amount == 0 {
                return Err(FrameError::InvalidLength);
            }
            Ok(Frame::Credit { channel, amount })
        }
        FIN | RESET => {
            if !body.is_empty() {
                return Err(FrameError::InvalidLength);
            }
            Ok(if bytes[0] == FIN {
                Frame::Fin { channel }
            } else {
                Frame::Reset { channel }
            })
        }
        _ => Err(FrameError::UnknownKind),
    }
}

#[cfg(test)]
mod tests;
