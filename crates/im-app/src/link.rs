use im_core::identity::PeerId;
use im_link::{
    tcp::{LinkError, TcpLink},
    udp::{UdpError, UdpLink},
};
use std::time::Duration;

/// What an authenticated link to one peer offers the node.
pub(crate) enum Link {
    /// Ordered and reliable: carries channels and datagrams.
    Tcp(TcpLink),
    /// One record per datagram, no ordering and no retransmission: carries
    /// datagrams only.
    Udp(UdpLink),
}

#[derive(Debug)]
pub enum LinkFailure {
    Tcp(LinkError),
    Udp(UdpError),
}

impl LinkFailure {
    /// A single bad datagram does not end a datagram link.
    pub(crate) fn is_transient(&self) -> bool {
        matches!(
            self,
            Self::Udp(UdpError::Datagram(_) | UdpError::InvalidLength | UdpError::Timeout)
        )
    }
}

impl Link {
    pub(crate) fn peer(&self) -> PeerId {
        match self {
            Self::Tcp(link) => link.peer(),
            Self::Udp(link) => link.peer(),
        }
    }

    pub(crate) fn reliable(&self) -> bool {
        matches!(self, Self::Tcp(_))
    }

    /// Largest frame the link carries in one record.
    pub(crate) fn max_frame(&self) -> usize {
        match self {
            Self::Tcp(_) => im_session::MAX_PLAINTEXT,
            Self::Udp(link) => link.mtu().saturating_sub(im_session::datagram::OVERHEAD),
        }
    }

    pub(crate) fn wait_readable(&self, timeout: Duration) -> Result<bool, LinkFailure> {
        match self {
            Self::Tcp(link) => link.wait_readable(timeout).map_err(LinkFailure::Tcp),
            Self::Udp(link) => link.wait_readable(timeout).map_err(LinkFailure::Udp),
        }
    }

    pub(crate) fn send(&mut self, frame: &[u8], timeout: Duration) -> Result<(), LinkFailure> {
        match self {
            Self::Tcp(link) => link.send(frame, timeout).map_err(LinkFailure::Tcp),
            Self::Udp(link) => link.send(frame, timeout).map_err(LinkFailure::Udp),
        }
    }

    pub(crate) fn receive(
        &mut self,
        out: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, LinkFailure> {
        match self {
            Self::Tcp(link) => link.receive(out, timeout).map_err(LinkFailure::Tcp),
            Self::Udp(link) => link.receive(out, timeout).map_err(LinkFailure::Udp),
        }
    }

    pub(crate) fn close(&mut self) {
        if let Self::Tcp(link) = self {
            link.close();
        }
    }
}
