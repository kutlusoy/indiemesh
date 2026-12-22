//! Finding people on the same local network with multicast DNS (IM-0006,
//! IM-0023). Browsing is always on and only reads. Announcing the own
//! identity is opt-in (`set_visible`): it shows the stable identity to
//! everybody on the network (IM-0006 section on public advertisement).

use im_core::identity::PeerId;
use im_discovery::{
    mdns::{Endpoint, Mdns, Scope},
    Discovery,
};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    time::Instant,
};

const CACHE: usize = 32;
const PER_PEER: usize = 2;
const LIFETIME_MS: u64 = 60_000;
const DRAIN: usize = 16;

/// An IPv4 interface that may carry discovery: not loopback, with a
/// plausible prefix.
pub fn eligible(address: Ipv4Addr, prefix: u8) -> bool {
    !address.is_loopback() && !address.is_unspecified() && (8..=30).contains(&prefix)
}

/// Prefix length of a netmask, `None` when the mask is not contiguous.
pub fn prefix_of(mask: Ipv4Addr) -> Option<u8> {
    let bits = u32::from(mask);
    let ones = bits.count_ones();
    (bits == u32::MAX.checked_shl(32 - ones).unwrap_or(0)).then_some(ones as u8)
}

fn scopes() -> Vec<Scope> {
    let Ok(interfaces) = if_addrs::get_if_addrs() else {
        return Vec::new();
    };
    interfaces
        .iter()
        .filter_map(|interface| {
            let if_addrs::IfAddr::V4(v4) = &interface.addr else {
                return None;
            };
            let prefix = prefix_of(v4.netmask)?;
            if !eligible(v4.ip, prefix) {
                return None;
            }
            Scope::new(interface.index?, v4.ip, prefix)
        })
        .collect()
}

pub struct Nearby {
    local: PeerId,
    mdns: Vec<Mdns>,
    cache: Discovery<'static, Endpoint, CACHE>,
    published: Vec<(usize, String)>,
    epoch: Instant,
}

impl Nearby {
    /// Starts browsing on every eligible interface. Interfaces that fail
    /// are skipped; with none the list simply stays empty.
    pub fn start(local: PeerId) -> Self {
        let mdns = scopes()
            .into_iter()
            .filter_map(|scope| Mdns::start(scope, local).ok())
            .collect();
        Self {
            local,
            mdns,
            cache: Discovery::new(local, &[], PER_PEER, LIFETIME_MS),
            published: Vec::new(),
            epoch: Instant::now(),
        }
    }

    pub fn interfaces(&self) -> usize {
        self.mdns.len()
    }

    fn now(&self) -> u64 {
        self.epoch.elapsed().as_millis() as u64
    }

    /// Announces the identity with a fresh random alias, or stops doing so.
    pub fn set_visible(&mut self, on: bool, tcp_port: u16) {
        for (index, name) in self.published.drain(..) {
            if let Some(m) = self.mdns.get(index) {
                let _ = m.unpublish(&name);
            }
        }
        if !on || tcp_port == 0 {
            return;
        }
        for (index, m) in self.mdns.iter().enumerate() {
            let mut alias = [0u8; 16];
            if getrandom::fill(&mut alias).is_err() {
                return;
            }
            if let Ok(name) = m.publish_public(alias, tcp_port) {
                self.published.push((index, name));
            }
        }
    }

    pub fn visible(&self) -> bool {
        !self.published.is_empty()
    }

    /// Takes the queued events of every interface into the cache.
    pub fn poll(&mut self) {
        let now = self.now();
        let _ = self.cache.expire(now);
        for m in &self.mdns {
            for _ in 0..DRAIN {
                // Hints never authorize anything; the handshake pins the
                // identity when somebody dials one.
                match m.poll_open(&mut self.cache, &|_| false, now) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
        }
    }

    /// People seen on the local network and where to reach them.
    pub fn candidates(&self) -> Vec<(PeerId, SocketAddrV4)> {
        let mut out: Vec<(PeerId, SocketAddrV4)> = Vec::new();
        for c in self.cache.active(self.now()) {
            if c.peer() != self.local && !out.iter().any(|(p, _)| *p == c.peer()) {
                out.push((c.peer(), c.locator().remote));
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_real_networks_are_used() {
        assert!(eligible(Ipv4Addr::new(192, 168, 1, 5), 24));
        assert!(eligible(Ipv4Addr::new(10, 0, 0, 2), 8));
        assert!(!eligible(Ipv4Addr::LOCALHOST, 8));
        assert!(!eligible(Ipv4Addr::UNSPECIFIED, 24));
        assert!(!eligible(Ipv4Addr::new(192, 168, 1, 5), 31));
        assert!(!eligible(Ipv4Addr::new(192, 168, 1, 5), 0));
    }

    #[test]
    fn netmasks_become_prefixes_and_broken_masks_are_refused() {
        assert_eq!(prefix_of(Ipv4Addr::new(255, 255, 255, 0)), Some(24));
        assert_eq!(prefix_of(Ipv4Addr::new(255, 0, 0, 0)), Some(8));
        assert_eq!(prefix_of(Ipv4Addr::new(255, 255, 255, 255)), Some(32));
        assert_eq!(prefix_of(Ipv4Addr::UNSPECIFIED), Some(0));
        assert_eq!(prefix_of(Ipv4Addr::new(255, 0, 255, 0)), None);
        assert_eq!(prefix_of(Ipv4Addr::new(0, 255, 255, 255)), None);
    }
}
