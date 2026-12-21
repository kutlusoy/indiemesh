use crate::host::Error;
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN};
use im_link::{
    admission::Admission,
    lifecycle::{IoError, Managed, Policy},
    tcp::{LinkError, TcpLink},
};
use std::{net::TcpStream, sync::OnceLock, time::Duration};

pub const MAX_TCP_MESSAGE: usize = im_session::MAX_PLAINTEXT;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(2);
static ADMISSION: OnceLock<Admission> = OnceLock::new();

pub(crate) struct Session {
    link: Managed<TcpLink>,
}

impl Session {
    pub(crate) fn open(
        stream: TcpStream,
        seed: &[u8; 32],
        peer: &[u8; PEER_ID_LEN],
        responder: bool,
    ) -> Result<Self, Error> {
        let identity = IdentityKey::from_seed(seed).map_err(|_| Error::Identity)?;
        let expected = PeerId::decode(peer).map_err(|_| Error::Identity)?;
        if identity.peer_id().map_err(|_| Error::Identity)? == expected {
            return Err(Error::InvalidInput);
        }
        stream.local_addr().map_err(|_| Error::Network)?;
        stream.peer_addr().map_err(|_| Error::Network)?;
        let link = if responder {
            TcpLink::accept(
                ADMISSION.get_or_init(Admission::default),
                stream,
                &identity,
                expected,
                HANDSHAKE_TIMEOUT,
            )
        } else {
            TcpLink::initiate(stream, &identity, expected, HANDSHAKE_TIMEOUT)
        }
        .map_err(|error| {
            if matches!(error, LinkError::Timeout) {
                Error::Timeout
            } else {
                Error::Handshake
            }
        })?;
        let link = Managed::new(link, Policy::default()).map_err(|_| Error::Handshake)?;
        Ok(Self { link })
    }

    pub(crate) fn is_open(&self) -> bool {
        self.link.is_open()
    }

    pub(crate) fn send(&mut self, data: &[u8]) -> Result<(), Error> {
        if data.is_empty() || data.len() > MAX_TCP_MESSAGE {
            return Err(Error::InvalidInput);
        }
        self.link.send(data, IO_TIMEOUT).map_err(io_error)
    }

    pub(crate) fn receive(&mut self, output: &mut [u8]) -> Result<usize, Error> {
        if output.len() < MAX_TCP_MESSAGE {
            return Err(Error::InvalidInput);
        }
        self.link.receive(output, IO_TIMEOUT).map_err(io_error)
    }
}

fn io_error(error: IoError<LinkError>) -> Error {
    match error {
        IoError::Transport(LinkError::Timeout) | IoError::Expired => Error::Timeout,
        _ => Error::Delivery,
    }
}
