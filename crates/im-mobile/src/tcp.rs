use crate::host::Error;
use crate::quality::{Candidate, Observations, Quality, Selector};
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN};
use im_link::{
    admission::Admission,
    lifecycle::{IoError, Managed, Policy},
    tcp::{LinkError, TcpLink},
};
use im_session::{
    fragment::{
        group::{self, ControlPath, Group},
        multipath,
    },
    EntropySource,
};
use std::{
    net::TcpStream,
    sync::OnceLock,
    time::{Duration, Instant},
};

pub const MAX_TCP_MESSAGE: usize = im_session::MAX_PLAINTEXT;
pub const MAX_TCP_PATHS: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathId(pub(crate) u64);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PathQuality {
    pub id: PathId,
    pub quality: Quality,
}

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(2);
static ADMISSION: OnceLock<Admission> = OnceLock::new();

pub(crate) struct Session {
    link: Managed<TcpLink>,
    group: Option<Group>,
    observations: Observations,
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
        let started = Instant::now();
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
        Ok(Self {
            link,
            group: None,
            observations: Observations::new(started.elapsed()),
        })
    }

    pub(crate) fn binding(&self) -> (PeerId, PeerId) {
        self.link.binding()
    }

    pub(crate) fn is_open(&self) -> bool {
        self.link.is_open()
    }

    pub(crate) fn send(&mut self, data: &[u8]) -> Result<(), Error> {
        if self.group.is_some() || data.is_empty() || data.len() > MAX_TCP_MESSAGE {
            return Err(Error::InvalidInput);
        }
        self.write_measured(data)
    }

    pub(crate) fn receive(&mut self, output: &mut [u8]) -> Result<usize, Error> {
        if self.group.is_some() || output.len() < MAX_TCP_MESSAGE {
            return Err(Error::InvalidInput);
        }
        let len = self.read_measured(output)?;
        self.observations.received(len);
        Ok(len)
    }

    pub(crate) fn group(&self) -> Option<Group> {
        self.group
    }

    pub(crate) fn negotiate_group(
        &mut self,
        responder: bool,
        existing: Option<Group>,
        entropy: EntropySource,
    ) -> Result<Group, Error> {
        if self.group.is_some()
            || !self
                .link
                .stats()
                .is_some_and(|stats| stats.sent == 0 && stats.received == 0)
        {
            return Err(Error::InvalidInput);
        }
        match group::negotiate(self, responder, existing, entropy) {
            Ok(group) => {
                self.group = Some(group);
                Ok(group)
            }
            Err(group::Error::Path(error)) => Err(error),
            Err(_) => Err(Error::Handshake),
        }
    }

    pub(crate) fn send_group(&mut self, group: Group, data: &[u8]) -> Result<(), Error> {
        if self.group != Some(group) || multipath::validate_record(data, group.outbound()).is_err()
        {
            return Err(Error::InvalidInput);
        }
        self.write_measured(data)
    }

    pub(crate) fn receive_group(
        &mut self,
        group: Group,
        output: &mut [u8],
    ) -> Result<usize, Error> {
        if self.group != Some(group) || output.len() < MAX_TCP_MESSAGE {
            return Err(Error::InvalidInput);
        }
        let len = self.read_measured(output)?;
        if multipath::validate_record(&output[..len], group.inbound()).is_err() {
            self.link.disconnect();
            self.observations.receive_error(false);
            return Err(Error::Delivery);
        }
        self.observations.received(len);
        Ok(len)
    }

    fn write_measured(&mut self, data: &[u8]) -> Result<(), Error> {
        let start = Instant::now();
        let result = self.link.send(data, IO_TIMEOUT).map_err(io_error);
        match result {
            Ok(()) => {
                let now = Instant::now();
                self.observations
                    .sent(data.len(), now.saturating_duration_since(start), now);
            }
            Err(_) => self.observations.send_error(),
        }
        result
    }

    fn read_measured(&mut self, output: &mut [u8]) -> Result<usize, Error> {
        let result = self.link.receive(output, IO_TIMEOUT).map_err(io_error);
        if let Err(error) = result {
            self.observations
                .receive_error(error == Error::Timeout && self.link.is_open());
        }
        result
    }

    fn quality(&self, now: Instant) -> Quality {
        self.observations.snapshot(now)
    }
}

impl ControlPath for Session {
    type Error = Error;

    fn binding(&self) -> (PeerId, PeerId) {
        self.link.binding()
    }

    fn send_control(&mut self, data: &[u8]) -> Result<(), Error> {
        self.link.send(data, IO_TIMEOUT).map_err(io_error)
    }

    fn receive_control(&mut self, output: &mut [u8]) -> Result<usize, Error> {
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
    raw_selector: Selector<MAX_TCP_PATHS>,
    group_selector: Selector<MAX_TCP_PATHS>,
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
            raw_selector: Selector::new(),
            group_selector: Selector::new(),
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

    pub(crate) fn group(&self) -> Option<Group> {
        self.entries
            .iter()
            .flatten()
            .find_map(|(_, session)| session.group())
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
        self.entries
            .iter()
            .flatten()
            .find(|(_, session)| session.group().is_none())
            .map(|(id, _)| *id)
    }

    pub(crate) fn next(&mut self) -> Option<PathId> {
        self.select(None, false)
    }

    pub(crate) fn select(&mut self, group: Option<Group>, preferred: bool) -> Option<PathId> {
        let now = Instant::now();
        let candidates = core::array::from_fn(|index| {
            let (_, session) = self.entries[index].as_ref()?;
            if !session.is_open() || session.group() != group {
                return None;
            }
            Some(Candidate {
                cost: session.quality(now).recent_write_us_per_kib,
            })
        });
        let selector = if group.is_some() {
            &mut self.group_selector
        } else {
            &mut self.raw_selector
        };
        let index = selector.choose(candidates, preferred)?;
        self.entries[index].as_ref().map(|(id, _)| *id)
    }

    pub(crate) fn quality(&self) -> [Option<PathQuality>; MAX_TCP_PATHS] {
        let now = Instant::now();
        core::array::from_fn(|index| {
            self.entries[index]
                .as_ref()
                .map(|(id, session)| PathQuality {
                    id: *id,
                    quality: session.quality(now),
                })
        })
    }

    pub(crate) fn get_mut(&mut self, id: PathId) -> Option<&mut Session> {
        self.entries
            .iter_mut()
            .flatten()
            .find(|(key, _)| *key == id)
            .map(|(_, session)| session)
    }
}
