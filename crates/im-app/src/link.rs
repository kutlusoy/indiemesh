use crate::{radio::RadioLink, routed::RoutedLink, served::ServedLink};
use im_core::identity::PeerId;
use im_link::{
    tcp::{LinkError, TcpLink},
    udp::{stream::UdpStreamLink, UdpError, UdpLink},
};
use std::time::Duration;

/// What an authenticated link to one peer offers the node.
pub(crate) enum Link {
    /// Ordered and reliable: carries channels and datagrams.
    Tcp(Box<TcpLink>),
    /// One record per datagram, no ordering and no retransmission: carries
    /// datagrams only.
    Udp(Box<UdpLink>),
    /// One record per radio frame, like a datagram link: carries datagrams only.
    Radio(Box<RadioLink>),
    /// Ordered and reliable over UDP (IM-Links: reliable stream): carries channels and datagrams.
    UdpStream(Box<UdpStreamLink>),
    /// Ordered and reliable end to end over routed datagrams (IM-Routing: routing).
    /// Driven by the node, which moves its datagrams through the router.
    Routed(Box<RoutedLink>),
    /// A session of the node's UDP server on a shared socket (IM-Links: reliable stream).
    Served(Box<ServedLink>),
}

#[derive(Debug)]
pub enum LinkFailure {
    Tcp(LinkError),
    Udp(UdpError),
}

impl Link {
    /// False for a radio session whose peer has not yet sent a valid record.
    pub(crate) fn confirmed(&self) -> bool {
        match self {
            Self::Radio(link) => link.confirmed(),
            _ => true,
        }
    }

    pub(crate) fn peer(&self) -> PeerId {
        match self {
            Self::Tcp(link) => link.peer(),
            Self::Udp(link) => link.peer(),
            Self::Radio(link) => link.peer(),
            Self::UdpStream(link) => link.peer(),
            Self::Routed(link) => link.peer(),
            Self::Served(link) => link.peer(),
        }
    }

    pub(crate) fn reliable(&self) -> bool {
        !matches!(self, Self::Udp(_) | Self::Radio(_))
    }

    /// A single bad datagram does not end a datagram link.
    pub(crate) fn tolerates(&self, failure: &LinkFailure) -> bool {
        matches!(self, Self::Udp(_) | Self::Radio(_))
            && matches!(
                failure,
                LinkFailure::Udp(
                    UdpError::Datagram(_) | UdpError::InvalidLength | UdpError::Timeout
                )
            )
    }

    /// Routing metric of the link (IM-Routing: routing): lower is better.
    pub(crate) fn cost(&self) -> u16 {
        match self {
            Self::Tcp(_) | Self::UdpStream(_) | Self::Routed(_) | Self::Served(_) => 100,
            Self::Udp(_) => 150,
            Self::Radio(link) => link.cost(),
        }
    }

    /// Largest frame the link carries in one record.
    pub(crate) fn max_frame(&self) -> usize {
        match self {
            Self::Tcp(_) => im_session::MAX_PLAINTEXT,
            Self::Udp(link) => link.mtu().saturating_sub(im_session::datagram::OVERHEAD),
            Self::Radio(link) => link.max_frame(),
            Self::UdpStream(link) => link.max_record(),
            Self::Routed(link) => link.max_record(),
            Self::Served(_) => im_session::MAX_PLAINTEXT,
        }
    }

    pub(crate) fn wait_readable(&mut self, timeout: Duration) -> Result<bool, LinkFailure> {
        match self {
            Self::Tcp(link) => link.wait_readable(timeout).map_err(LinkFailure::Tcp),
            Self::Udp(link) => link.wait_readable(timeout).map_err(LinkFailure::Udp),
            Self::Radio(link) => link.wait_readable(timeout).map_err(LinkFailure::Udp),
            Self::UdpStream(link) => link.wait_readable(timeout).map_err(LinkFailure::Udp),
            Self::Routed(link) => link.wait_readable().map_err(LinkFailure::Udp),
            Self::Served(link) => link.wait_readable().map_err(LinkFailure::Udp),
        }
    }

    pub(crate) fn send(&mut self, frame: &[u8], timeout: Duration) -> Result<(), LinkFailure> {
        match self {
            Self::Tcp(link) => link.send(frame, timeout).map_err(LinkFailure::Tcp),
            Self::Udp(link) => link.send(frame, timeout).map_err(LinkFailure::Udp),
            Self::Radio(link) => link.send(frame).map_err(LinkFailure::Udp),
            Self::UdpStream(link) => link.send(frame, timeout).map_err(LinkFailure::Udp),
            Self::Routed(link) => link.send(frame).map_err(LinkFailure::Udp),
            Self::Served(link) => link.send(frame).map_err(LinkFailure::Udp),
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
            Self::Radio(link) => link.receive(out, timeout).map_err(LinkFailure::Udp),
            Self::UdpStream(link) => link.receive(out, timeout).map_err(LinkFailure::Udp),
            Self::Routed(link) => link.receive(out).map_err(LinkFailure::Udp),
            Self::Served(link) => link.receive(out).map_err(LinkFailure::Udp),
        }
    }

    pub(crate) fn close(&mut self) {
        match self {
            Self::Tcp(link) => link.close(),
            Self::Udp(_) | Self::Radio(_) => {}
            Self::UdpStream(link) => link.close(Duration::from_millis(500)),
            Self::Routed(link) => link.close(),
            Self::Served(link) => link.close(),
        }
    }
}
