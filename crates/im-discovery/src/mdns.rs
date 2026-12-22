use crate::Discovery;
use im_core::identity::{PeerId, PEER_ID_LEN};
use im_core::trust::TrustStore;
use mdns_sd::{
    IfKind, IfPredicate, Receiver, ScopedIp, ServiceDaemon, ServiceEvent, ServiceInfo,
    TryRecvError, TxtProperty,
};
use std::{
    format,
    net::{IpAddr, Ipv4Addr, SocketAddrV4},
    string::String,
    vec,
};

pub const SERVICE_TYPE: &str = "_indiemesh._tcp.local.";
const HINT_LIFETIME_MS: u64 = 60_000;
const MAX_ADDRESSES: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Endpoint {
    pub interface_index: u32,
    pub local_address: Ipv4Addr,
    pub remote: SocketAddrV4,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    index: u32,
    local: Ipv4Addr,
    prefix: u8,
}

fn unicast(address: Ipv4Addr) -> bool {
    let first = address.octets()[0];
    first != 0 && first < 224 && !address.is_broadcast()
}

impl Scope {
    /// Configure only a locally authorized interface and its actual IPv4 prefix.
    pub fn new(index: u32, local: Ipv4Addr, prefix: u8) -> Option<Self> {
        if index == 0 || !unicast(local) || !(1..=32).contains(&prefix) {
            return None;
        }
        let scope = Self {
            index,
            local,
            prefix,
        };
        scope.permits(local).then_some(scope)
    }

    fn permits(&self, remote: Ipv4Addr) -> bool {
        if !unicast(remote) || self.local.is_loopback() != remote.is_loopback() {
            return false;
        }
        let mask = u32::MAX << (32 - self.prefix);
        let remote = u32::from(remote);
        let network = u32::from(self.local) & mask;
        if remote & mask != network {
            return false;
        }
        self.prefix >= 31 || (remote != network && remote != (network | !mask))
    }

    fn matches(&self, interface: &if_addrs::Interface) -> bool {
        matches!(&interface.addr, if_addrs::IfAddr::V4(address)
            if interface.index == Some(self.index)
                && address.ip == self.local
                && address.prefixlen == self.prefix)
    }

    fn selection(self) -> IfKind {
        IfKind::Predicate(IfPredicate::new(move |interface| self.matches(interface)))
    }

    fn verify_local(&self) -> Result<(), MdnsError> {
        let interfaces = if_addrs::get_if_addrs().map_err(MdnsError::Interface)?;
        if interfaces.iter().any(|interface| self.matches(interface)) {
            Ok(())
        } else {
            Err(MdnsError::ScopeUnavailable)
        }
    }

    fn endpoint(&self, address: &ScopedIp, port: u16) -> Option<Endpoint> {
        if port == 0 {
            return None;
        }
        let ScopedIp::V4(address) = address else {
            return None;
        };
        if !address
            .interface_ids()
            .iter()
            .any(|id| id.index == self.index)
            || !self.permits(*address.addr())
        {
            return None;
        }
        Some(Endpoint {
            interface_index: self.index,
            local_address: self.local,
            remote: SocketAddrV4::new(*address.addr(), port),
        })
    }
}

#[derive(Debug)]
pub enum MdnsError {
    Daemon(mdns_sd::Error),
    Closed,
    IdentityMismatch,
    InvalidPort,
    Interface(std::io::Error),
    ScopeUnavailable,
}

impl From<mdns_sd::Error> for MdnsError {
    fn from(error: mdns_sd::Error) -> Self {
        Self::Daemon(error)
    }
}

pub struct Mdns {
    daemon: ServiceDaemon,
    events: Receiver<ServiceEvent>,
    scope: Scope,
    local: PeerId,
}

impl Mdns {
    /// Browsing only. No public identity advertisement is registered by default.
    pub fn start(scope: Scope, local: PeerId) -> Result<Self, MdnsError> {
        scope.verify_local()?;
        let daemon = ServiceDaemon::new()?;
        let configured = (|| {
            daemon.disable_interface(IfKind::All)?;
            daemon.enable_interface(scope.selection())?;
            daemon.accept_unsolicited(false)?;
            daemon.browse(SERVICE_TYPE)
        })();
        match configured {
            Ok(events) => Ok(Self {
                daemon,
                events,
                scope,
                local,
            }),
            Err(error) => {
                let _ = daemon.shutdown();
                Err(error.into())
            }
        }
    }

    /// Explicit public disclosure of the stable identity on this interface.
    /// Use a fresh random alias, not a hostname or other personal identifier.
    pub fn publish_public(&self, alias: [u8; 16], port: u16) -> Result<String, MdnsError> {
        self.scope.verify_local()?;
        let service = service_info(self.scope, self.local, alias, port)?;
        let fullname = String::from(service.get_fullname());
        self.daemon.register(service)?;
        Ok(fullname)
    }

    pub fn unpublish(&self, fullname: &str) -> Result<(), MdnsError> {
        self.daemon.unregister(fullname)?;
        Ok(())
    }

    /// Process at most one queued event. Hints never authorize a connection.
    pub fn poll<const N: usize>(
        &self,
        cache: &mut Discovery<'_, Endpoint, N>,
        now_ms: u64,
    ) -> Result<usize, MdnsError> {
        self.poll_into(cache, now_ms)
    }

    /// Like `poll`, but admits only identities the trust store currently authorizes.
    pub fn poll_trusted<const N: usize, const M: usize>(
        &self,
        cache: &mut Discovery<'_, Endpoint, N>,
        store: &TrustStore<M>,
        now_ms: u64,
    ) -> Result<usize, MdnsError> {
        self.poll_into(&mut Trusted { cache, store }, now_ms)
    }

    /// Open admission (IM-0035): any well-formed identity on the local link is
    /// a hint. The cache bounds, the adapter's scope and `keep` (identities
    /// that a full cache must not displace, for example trusted ones) are the
    /// quotas. A hint authorizes nothing.
    pub fn poll_open<const N: usize>(
        &self,
        cache: &mut Discovery<'_, Endpoint, N>,
        keep: &dyn Fn(&PeerId) -> bool,
        now_ms: u64,
    ) -> Result<usize, MdnsError> {
        self.poll_into(&mut Open { cache, keep }, now_ms)
    }

    fn poll_into<O: Observe>(&self, cache: &mut O, now_ms: u64) -> Result<usize, MdnsError> {
        if cache.local() != self.local {
            return Err(MdnsError::IdentityMismatch);
        }
        match self.events.try_recv() {
            Ok(ServiceEvent::ServiceResolved(service)) => {
                if !service
                    .get_primary_type()
                    .eq_ignore_ascii_case(SERVICE_TYPE)
                {
                    return Ok(0);
                }
                Ok(admit(
                    cache,
                    self.scope,
                    service.get_property_val("v").flatten(),
                    service.get_property_val("id").flatten(),
                    service.get_port(),
                    service.get_addresses().iter(),
                    now_ms,
                ))
            }
            Ok(_) | Err(TryRecvError::Empty) => Ok(0),
            Err(TryRecvError::Disconnected) => Err(MdnsError::Closed),
        }
    }
}

impl Drop for Mdns {
    fn drop(&mut self) {
        let _ = self.daemon.stop_browse(SERVICE_TYPE);
        let _ = self.daemon.shutdown();
    }
}

fn service_info(
    scope: Scope,
    local: PeerId,
    alias: [u8; 16],
    port: u16,
) -> Result<ServiceInfo, MdnsError> {
    if port == 0 {
        return Err(MdnsError::InvalidPort);
    }
    let mut name = String::from("im-");
    for byte in alias {
        name.push_str(&format!("{byte:02x}"));
    }
    let hostname = format!("{name}.local.");
    let properties = vec![
        TxtProperty::from(("v", b"1")),
        TxtProperty::from(("id", local.as_bytes())),
    ];
    let mut service = ServiceInfo::new(
        SERVICE_TYPE,
        &name,
        &hostname,
        IpAddr::V4(scope.local),
        port,
        properties,
    )?;
    service.set_interfaces(vec![scope.selection()]);
    service.set_host_ttl(60)?;
    service.set_other_ttl(60)?;
    Ok(service)
}

fn decode_identity_hex(input: &[u8], output: &mut [u8; PEER_ID_LEN]) -> bool {
    fn nibble(value: u8) -> Option<u8> {
        match value {
            b'0'..=b'9' => Some(value - b'0'),
            b'a'..=b'f' => Some(value - b'a' + 10),
            _ => None,
        }
    }

    if input.len() != PEER_ID_LEN * 2 {
        return false;
    }
    for (pair, byte) in input.as_chunks::<2>().0.iter().zip(output.iter_mut()) {
        let (Some(high), Some(low)) = (nibble(pair[0]), nibble(pair[1])) else {
            return false;
        };
        *byte = (high << 4) | low;
    }
    true
}

trait Observe {
    fn local(&self) -> PeerId;
    fn observe(&mut self, advertised: &[u8], endpoint: Endpoint, now_ms: u64) -> bool;
}

impl<const N: usize> Observe for Discovery<'_, Endpoint, N> {
    fn local(&self) -> PeerId {
        Discovery::local(self)
    }

    fn observe(&mut self, advertised: &[u8], endpoint: Endpoint, now_ms: u64) -> bool {
        Discovery::observe(self, advertised, endpoint, now_ms, HINT_LIFETIME_MS).is_ok()
    }
}

struct Trusted<'c, 'a, 's, const N: usize, const M: usize> {
    cache: &'c mut Discovery<'a, Endpoint, N>,
    store: &'s TrustStore<M>,
}

impl<const N: usize, const M: usize> Observe for Trusted<'_, '_, '_, N, M> {
    fn local(&self) -> PeerId {
        self.cache.local()
    }

    fn observe(&mut self, advertised: &[u8], endpoint: Endpoint, now_ms: u64) -> bool {
        self.cache
            .observe_trusted(self.store, advertised, endpoint, now_ms, HINT_LIFETIME_MS)
            .is_ok()
    }
}

struct Open<'c, 'a, 'k, const N: usize> {
    cache: &'c mut Discovery<'a, Endpoint, N>,
    keep: &'k dyn Fn(&PeerId) -> bool,
}

impl<const N: usize> Observe for Open<'_, '_, '_, N> {
    fn local(&self) -> PeerId {
        self.cache.local()
    }

    fn observe(&mut self, advertised: &[u8], endpoint: Endpoint, now_ms: u64) -> bool {
        self.cache
            .observe_open(advertised, endpoint, now_ms, HINT_LIFETIME_MS, self.keep)
            .is_ok()
    }
}

fn admit<'a, O: Observe>(
    cache: &mut O,
    scope: Scope,
    version: Option<&[u8]>,
    advertised: Option<&[u8]>,
    port: u16,
    addresses: impl Iterator<Item = &'a ScopedIp>,
    now_ms: u64,
) -> usize {
    if version != Some(b"1") {
        return 0;
    }
    let Some(advertised) = advertised else {
        return 0;
    };
    let mut decoded = [0; PEER_ID_LEN];
    let advertised = if advertised.len() == PEER_ID_LEN {
        advertised
    } else if decode_identity_hex(advertised, &mut decoded) {
        &decoded
    } else {
        return 0;
    };
    addresses
        .take(MAX_ADDRESSES)
        .filter_map(|addr| scope.endpoint(addr, port))
        .filter(|endpoint| cache.observe(advertised, *endpoint, now_ms))
        .count()
}

#[cfg(test)]
mod tests {
    use super::*;
    use im_core::identity::IdentityKey;
    use mdns_sd::{InterfaceId, ScopedIpV4};

    fn peer(seed: u8) -> PeerId {
        IdentityKey::from_seed(&[seed; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    }

    fn addr(ip: [u8; 4], index: u32) -> ScopedIp {
        ScopedIp::V4(ScopedIpV4::new(
            Ipv4Addr::from(ip),
            InterfaceId {
                name: String::from("test"),
                index,
            },
        ))
    }

    #[test]
    fn only_on_scope_unicast_addresses_are_admitted() {
        let scope = Scope::new(4, Ipv4Addr::new(192, 168, 10, 5), 24).unwrap();
        let remote = peer(2);
        let allowed = [remote];
        let mut book = Discovery::<Endpoint, 8>::new(peer(1), &allowed, 4, 60000);
        let addresses = [
            addr([192, 168, 10, 6], 4),
            addr([192, 168, 10, 7], 4),
            addr([192, 168, 10, 8], 5),
            addr([192, 168, 11, 6], 4),
            addr([192, 168, 10, 0], 4),
            addr([192, 168, 10, 255], 4),
            addr([224, 0, 0, 251], 4),
            addr([127, 0, 0, 1], 4),
        ];
        assert_eq!(
            admit(
                &mut book,
                scope,
                Some(b"1"),
                Some(remote.as_bytes()),
                1234,
                addresses.iter(),
                0
            ),
            2
        );
        assert_eq!(book.candidates(remote, 0).count(), 2);
        assert_eq!(book.candidates(remote, 60000).count(), 0);
    }

    #[test]
    fn trust_store_gates_advertised_identities() {
        use im_core::trust::Caps;

        let scope = Scope::new(4, Ipv4Addr::new(192, 168, 10, 5), 24).unwrap();
        let (remote, other) = (peer(2), peer(3));
        let mut store = TrustStore::<4>::new(peer(1));
        store.trust_verified(remote, Caps::MESSAGE).unwrap();
        let mut book = Discovery::<Endpoint, 8>::new(peer(1), &[], 4, 60000);
        let addresses = [addr([192, 168, 10, 6], 4)];
        for (advertised, expected) in [(remote, 1), (other, 0)] {
            let mut gated = Trusted {
                cache: &mut book,
                store: &store,
            };
            assert_eq!(
                admit(
                    &mut gated,
                    scope,
                    Some(b"1"),
                    Some(advertised.as_bytes()),
                    1234,
                    addresses.iter(),
                    0
                ),
                expected
            );
        }
        assert_eq!(book.candidates(remote, 0).count(), 1);
        assert_eq!(book.candidates(other, 0).count(), 0);
        store.block(remote).unwrap();
        let mut gated = Trusted {
            cache: &mut book,
            store: &store,
        };
        assert_eq!(
            admit(
                &mut gated,
                scope,
                Some(b"1"),
                Some(remote.as_bytes()),
                1234,
                addresses.iter(),
                1
            ),
            0
        );
    }

    #[test]
    fn open_admission_takes_strangers_within_bounds_and_protects_kept_identities() {
        let scope = Scope::new(4, Ipv4Addr::new(192, 168, 10, 5), 24).unwrap();
        let kept = peer(2);
        let mut book = Discovery::<Endpoint, 3>::new(peer(1), &[], 2, 60000);
        let addresses = [addr([192, 168, 10, 6], 4), addr([192, 168, 10, 7], 4)];
        let keep = |p: &PeerId| *p == kept;
        let observe = |book: &mut Discovery<Endpoint, 3>, id: PeerId, now: u64| {
            let mut open = Open {
                cache: book,
                keep: &keep,
            };
            admit(
                &mut open,
                scope,
                Some(b"1"),
                Some(id.as_bytes()),
                1234,
                addresses.iter(),
                now,
            )
        };
        // A stranger nobody trusts is a hint.
        assert_eq!(observe(&mut book, kept, 0), 2);
        // Locators per identity are bounded, the cache is bounded.
        for (n, seed) in [10u8, 11, 12, 13, 14].into_iter().enumerate() {
            observe(&mut book, peer(seed), 1 + n as u64);
        }
        assert!(
            book.candidates(kept, 10).count() >= 1,
            "the kept identity stays"
        );
        let strangers = (10u8..15)
            .filter(|s| book.candidates(peer(*s), 10).count() > 0)
            .count();
        assert!(strangers <= 2, "{strangers}");
        // The local identity and malformed identities are no hints.
        assert_eq!(observe(&mut book, peer(1), 20), 0);
        let mut open = Open {
            cache: &mut book,
            keep: &keep,
        };
        assert_eq!(
            admit(
                &mut open,
                scope,
                Some(b"1"),
                Some(&[1, 2, 3]),
                1234,
                addresses.iter(),
                21
            ),
            0
        );
    }

    #[test]
    fn unsupported_version_unknown_identity_and_invalid_port_are_ignored() {
        let scope = Scope::new(4, Ipv4Addr::new(192, 168, 10, 5), 24).unwrap();
        let remote = peer(2);
        let allowed = [remote];
        let mut book = Discovery::<Endpoint, 8>::new(peer(1), &allowed, 4, 60000);
        let addresses = [addr([192, 168, 10, 6], 4)];
        assert_eq!(
            admit(
                &mut book,
                scope,
                Some(b"2"),
                Some(remote.as_bytes()),
                1234,
                addresses.iter(),
                0
            ),
            0
        );
        assert_eq!(
            admit(
                &mut book,
                scope,
                Some(b"1"),
                Some(peer(3).as_bytes()),
                1234,
                addresses.iter(),
                0
            ),
            0
        );
        assert_eq!(
            admit(
                &mut book,
                scope,
                Some(b"1"),
                Some(remote.as_bytes()),
                0,
                addresses.iter(),
                0
            ),
            0
        );
        assert_eq!(book.candidates(remote, 0).count(), 0);
    }

    #[test]
    fn advertisement_uses_only_explicit_alias_and_binary_identity() {
        let scope = Scope::new(4, Ipv4Addr::new(192, 168, 10, 5), 24).unwrap();
        let local = peer(1);
        let info = service_info(scope, local, [0x12; 16], 1234).unwrap();
        assert_eq!(
            info.get_property_val("id").flatten(),
            Some(local.as_bytes().as_slice())
        );
        assert_eq!(info.get_property_val_str("v"), Some("1"));
        assert_eq!(
            info.get_hostname(),
            "im-12121212121212121212121212121212.local."
        );
        assert_eq!(info.get_type(), SERVICE_TYPE);
    }

    #[test]
    fn canonical_hex_identity_matches_binary_identity() {
        let scope = Scope::new(4, Ipv4Addr::new(192, 168, 10, 5), 24).unwrap();
        let remote = peer(2);
        let allowed = [remote];
        let mut book = Discovery::<Endpoint, 8>::new(peer(1), &allowed, 4, 60000);
        let addresses = [addr([192, 168, 10, 6], 4)];
        let mut hex = String::new();
        for byte in remote.as_bytes() {
            hex.push_str(&format!("{byte:02x}"));
        }
        assert_eq!(
            admit(
                &mut book,
                scope,
                Some(b"1"),
                Some(hex.as_bytes()),
                1234,
                addresses.iter(),
                0
            ),
            1
        );
        let mut decoded = [0; PEER_ID_LEN];
        assert!(!decode_identity_hex(b"00", &mut decoded));
        assert!(!decode_identity_hex(&[b'G'; PEER_ID_LEN * 2], &mut decoded));
        assert_eq!(book.candidates(remote, 0).count(), 1);
    }

    #[test]
    fn invalid_scope_is_rejected() {
        assert!(Scope::new(0, Ipv4Addr::LOCALHOST, 8).is_none());
        assert!(Scope::new(1, Ipv4Addr::UNSPECIFIED, 24).is_none());
        assert!(Scope::new(1, Ipv4Addr::new(192, 168, 10, 255), 24).is_none());
        assert!(Scope::new(1, Ipv4Addr::LOCALHOST, 0).is_none());
    }
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore = "requires multicast support on the local loopback interface"]
    fn loopback_mdns_exchange() {
        use std::{
            env, fs,
            net::TcpListener,
            thread,
            time::{Duration, Instant},
        };
        let index = env::var("IM_TEST_IF_INDEX")
            .unwrap_or_else(|_| fs::read_to_string("/sys/class/net/lo/ifindex").unwrap())
            .trim()
            .parse::<u32>()
            .unwrap();
        let scope = Scope::new(index, Ipv4Addr::LOCALHOST, 8).unwrap();
        let (local, remote) = (peer(1), peer(2));
        let browser = Mdns::start(scope, local).unwrap();
        let advertiser = Mdns::start(scope, remote).unwrap();
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let mut alias = [0x51; 16];
        alias[..2].copy_from_slice(&port.to_be_bytes());
        let published = advertiser.publish_public(alias, port).unwrap();
        let allowed = [remote];
        let mut book = Discovery::<Endpoint, 4>::new(local, &allowed, 2, 60_000);
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            let now = start.elapsed().as_millis() as u64;
            browser.poll(&mut book, now).unwrap();
            if book
                .candidates(remote, now)
                .any(|c| c.locator().remote.port() == port)
            {
                advertiser.unpublish(&published).unwrap();
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        panic!("no loopback discovery event received");
    }
}
