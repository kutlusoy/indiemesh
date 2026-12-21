use crate::host::Error;
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN};
use im_link::{
    admission::Admission,
    lifecycle::{IoError, Managed, Policy},
    tcp::{LinkError, TcpLink},
};
use std::{net::TcpStream, sync::OnceLock, time::Duration};

pub const MAX_TCP_MESSAGE: usize = im_session::MAX_PLAINTEXT;
pub const MAX_TCP_PATHS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathId(pub(crate) u64);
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

    pub(crate) fn binding(&self) -> (PeerId, PeerId) {
        self.link.binding()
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

pub(crate) struct Paths {
    entries: [Option<(PathId, Session)>; MAX_TCP_PATHS],
    cursor: usize,
}

impl Default for Paths {
    fn default() -> Self {
        Self::new()
    }
}

impl Paths {
    pub(crate) const fn new() -> Self {
        Self {
            entries: [const { None }; MAX_TCP_PATHS],
            cursor: 0,
        }
    }

    pub(crate) fn prune(&mut self) {
        for entry in &mut self.entries {
            if entry
                .as_ref()
                .is_some_and(|(_, session)| !session.is_open())
            {
                *entry = None;
            }
        }
    }

    pub(crate) fn binding(&self) -> Option<(PeerId, PeerId)> {
        self.entries
            .iter()
            .flatten()
            .next()
            .map(|(_, session)| session.binding())
    }

    pub(crate) fn ids(&self) -> [Option<PathId>; MAX_TCP_PATHS] {
        core::array::from_fn(|index| self.entries[index].as_ref().map(|(id, _)| *id))
    }

    pub(crate) fn count(&self) -> usize {
        self.entries.iter().flatten().count()
    }

    pub(crate) fn attach(&mut self, id: PathId, session: Session) -> bool {
        if !session.is_open()
            || self
                .binding()
                .is_some_and(|binding| binding != session.binding())
        {
            return false;
        }
        let Some(slot) = self.entries.iter_mut().find(|entry| entry.is_none()) else {
            return false;
        };
        *slot = Some((id, session));
        true
    }

    pub(crate) fn remove(&mut self, id: PathId) -> bool {
        let Some(slot) = self
            .entries
            .iter_mut()
            .find(|entry| entry.as_ref().is_some_and(|(key, _)| *key == id))
        else {
            return false;
        };
        *slot = None;
        true
    }

    pub(crate) fn first(&self) -> Option<PathId> {
        self.entries.iter().flatten().next().map(|(id, _)| *id)
    }

    pub(crate) fn next(&mut self) -> Option<PathId> {
        for _ in 0..MAX_TCP_PATHS {
            let index = self.cursor;
            self.cursor = (index + 1) % MAX_TCP_PATHS;
            if let Some((id, _)) = &self.entries[index] {
                return Some(*id);
            }
        }
        None
    }

    pub(crate) fn get_mut(&mut self, id: PathId) -> Option<&mut Session> {
        self.entries
            .iter_mut()
            .flatten()
            .find(|(key, _)| *key == id)
            .map(|(_, session)| session)
    }
}
