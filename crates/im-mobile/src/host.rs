use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN};
use im_link::{
    admission::Admission,
    udp::{UdpError, UdpReliableLink},
};
use im_session::fragment::{
    reliable::{Config, Event, SendStatus},
    Progress,
};
use std::{
    net::{Ipv4Addr, SocketAddrV4, UdpSocket},
    sync::OnceLock,
    time::{Duration, Instant},
};
use zeroize::Zeroizing;

pub const MAX_MESSAGE: usize = 4096;
static ADMISSION: OnceLock<Admission> = OnceLock::new();
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_millis(15);
const OPERATION_TIMEOUT: Duration = Duration::from_secs(8);
const ACK_LINGER: Duration = Duration::from_millis(1500);

const CONFIG: Config = Config {
    mtu: 1200,
    window: 4,
    min_interval_ms: 5,
    retry_ms: 200,
    send_timeout_ms: 5000,
    receive_timeout_ms: 5000,
    max_attempts: 5,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub address: [u8; 4],
    pub port: u16,
}

impl Endpoint {
    fn socket(self) -> Result<SocketAddrV4, Error> {
        let address = Ipv4Addr::from(self.address);
        if self.port == 0
            || address.is_unspecified()
            || address.is_multicast()
            || address.is_broadcast()
        {
            return Err(Error::InvalidInput);
        }
        Ok(SocketAddrV4::new(address, self.port))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    InvalidInput,
    Identity,
    Network,
    Handshake,
    Delivery,
    Timeout,
}

fn prepare(
    seed: &[u8; 32],
    peer: &[u8; PEER_ID_LEN],
    local: Endpoint,
    remote: Endpoint,
) -> Result<(IdentityKey, PeerId, UdpSocket), Error> {
    let identity = IdentityKey::from_seed(seed).map_err(|_| Error::Identity)?;
    let expected = PeerId::decode(peer).map_err(|_| Error::Identity)?;
    if identity.peer_id().map_err(|_| Error::Identity)? == expected || local == remote {
        return Err(Error::InvalidInput);
    }
    let socket = UdpSocket::bind(local.socket()?).map_err(|_| Error::Network)?;
    socket
        .connect(remote.socket()?)
        .map_err(|_| Error::Network)?;
    Ok((identity, expected, socket))
}

pub fn send(
    seed: &[u8; 32],
    peer: &[u8; PEER_ID_LEN],
    local: Endpoint,
    remote: Endpoint,
    message: &[u8],
) -> Result<(), Error> {
    if message.is_empty() || message.len() > MAX_MESSAGE {
        return Err(Error::InvalidInput);
    }
    let (identity, expected, socket) = prepare(seed, peer, local, remote)?;
    let mut tx = Zeroizing::new([0; MAX_MESSAGE]);
    let mut rx = Zeroizing::new([0; MAX_MESSAGE]);
    let mut link = UdpReliableLink::initiate(
        socket,
        &identity,
        expected,
        CONFIG,
        HANDSHAKE_TIMEOUT,
        &mut tx[..],
        &mut rx[..],
    )
    .map_err(|_| Error::Handshake)?;
    drop(identity);
    let id = link.start(message).map_err(|_| Error::Delivery)?;
    let until = Instant::now() + OPERATION_TIMEOUT;
    while Instant::now() < until {
        link.poll(IO_TIMEOUT).map_err(|_| Error::Delivery)?;
        match link.status() {
            SendStatus::Delivered(done) if done == id => return Ok(()),
            SendStatus::Failed(_) => return Err(Error::Delivery),
            _ => {}
        }
        match link.receive(IO_TIMEOUT) {
            Ok(Event::Ack) | Err(UdpError::Timeout) => {}
            _ => return Err(Error::Delivery),
        }
    }
    Err(Error::Timeout)
}

pub fn receive(
    seed: &[u8; 32],
    peer: &[u8; PEER_ID_LEN],
    local: Endpoint,
    remote: Endpoint,
    output: &mut [u8],
) -> Result<usize, Error> {
    if output.len() < MAX_MESSAGE {
        return Err(Error::InvalidInput);
    }
    output[..MAX_MESSAGE].fill(0);
    let mut completed = Zeroizing::new([0; MAX_MESSAGE]);
    let (identity, expected, socket) = prepare(seed, peer, local, remote)?;
    let mut tx = Zeroizing::new([0; MAX_MESSAGE]);
    let mut rx = Zeroizing::new([0; MAX_MESSAGE]);
    let mut link = UdpReliableLink::accept(
        ADMISSION.get_or_init(Admission::default),
        socket,
        &identity,
        expected,
        CONFIG,
        HANDSHAKE_TIMEOUT,
        &mut tx[..],
        &mut rx[..],
    )
    .map_err(|_| Error::Handshake)?;
    drop(identity);
    let until = Instant::now() + OPERATION_TIMEOUT;
    let mut finished = None;
    while Instant::now() < until {
        link.poll(IO_TIMEOUT).map_err(|_| Error::Delivery)?;
        if let Some((length, linger)) = finished {
            if Instant::now() >= linger {
                output[..length].copy_from_slice(&completed[..length]);
                return Ok(length);
            }
        }
        match link.receive(IO_TIMEOUT) {
            Ok(Event::Data(Progress::Complete { message, .. })) if finished.is_none() => {
                completed[..message.len()].copy_from_slice(message);
                finished = Some((message.len(), Instant::now() + ACK_LINGER));
            }
            Ok(Event::Data(Progress::Pending { .. } | Progress::Duplicate))
                if finished.is_none() => {}
            Ok(Event::Retired) | Err(UdpError::Timeout) => {}
            _ => return Err(Error::Delivery),
        }
    }
    Err(Error::Timeout)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    fn endpoints() -> (Endpoint, Endpoint) {
        let a = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let b = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        (
            Endpoint {
                address: [127, 0, 0, 1],
                port: a.local_addr().unwrap().port(),
            },
            Endpoint {
                address: [127, 0, 0, 1],
                port: b.local_addr().unwrap().port(),
            },
        )
    }

    #[test]
    fn pinned_message_exchange() {
        let (a, b) = endpoints();
        let a_seed = [1; 32];
        let b_seed = [2; 32];
        let a_id = crate::peer_id(&a_seed).unwrap();
        let b_id = crate::peer_id(&b_seed).unwrap();
        let message = [42; 3000];
        thread::scope(|scope| {
            let server = scope.spawn(|| {
                let mut out = [0; MAX_MESSAGE];
                let n = receive(&b_seed, &a_id, b, a, &mut out).unwrap();
                assert_eq!(&out[..n], &message);
            });
            // The one-shot handshake requires the receiver socket to be ready first.
            thread::sleep(Duration::from_millis(100));
            assert_eq!(send(&a_seed, &b_id, a, b, &message), Ok(()));
            server.join().unwrap();
        });
    }

    #[test]
    fn invalid_inputs_fail_before_network() {
        let (a, b) = endpoints();
        let seed = [1; 32];
        let id = crate::peer_id(&seed).unwrap();
        assert_eq!(send(&seed, &id, a, b, b"hello"), Err(Error::InvalidInput));
        let other = crate::peer_id(&[2; 32]).unwrap();
        assert_eq!(send(&seed, &other, a, b, b""), Err(Error::InvalidInput));
        assert_eq!(
            send(
                &seed,
                &other,
                Endpoint {
                    address: [0; 4],
                    port: 123
                },
                b,
                b"x"
            ),
            Err(Error::InvalidInput)
        );
        assert_eq!(
            send(&seed, &[0; PEER_ID_LEN], a, b, b"x"),
            Err(Error::Identity)
        );
        assert_eq!(
            receive(&seed, &other, a, b, &mut [0; 10]),
            Err(Error::InvalidInput)
        );
    }
}
