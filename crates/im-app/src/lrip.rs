//! Long range endpoint discovery (IM-Routing: endpoints on the air). A node with an address
//! that others can dial lists it as one entry of its signed service record. The routing
//! passes the record over every link, radio links included, so far away radio islands learn
//! where to dial once one of them reaches the internet. The entry is only a hint: it is
//! dialed with the open handshake like any address of the book.

use crate::book::Endpoint;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

/// First octets of an endpoint entry. The identifiers of services are hashes, so a name does
/// not collide with this prefix except by a chance of one in four billion.
pub const MAGIC: [u8; 4] = *b"IMEP";
/// Most addresses one record lists (each takes one of its entries).
pub const MAX_ENDPOINTS: usize = 2;
const TCP4: u8 = 1;
const UDP4: u8 = 2;

/// The entry for `endpoint`: magic, kind, address, port, zeros. IPv6 does not fit one entry
/// and is not carried yet.
pub fn encode(endpoint: Endpoint) -> Option<[u8; crate::SERVICE_LEN]> {
    let IpAddr::V4(ip) = endpoint.addr.ip() else {
        return None;
    };
    if endpoint.addr.port() == 0 || !crate::book::is_public(endpoint.addr.ip()) {
        return None;
    }
    let mut out = [0; crate::SERVICE_LEN];
    out[..4].copy_from_slice(&MAGIC);
    out[4] = if endpoint.udp { UDP4 } else { TCP4 };
    out[5..9].copy_from_slice(&ip.octets());
    out[9..11].copy_from_slice(&endpoint.addr.port().to_be_bytes());
    Some(out)
}

/// The endpoint of an entry; strict: anything unknown is no endpoint.
pub fn decode(entry: &[u8; crate::SERVICE_LEN]) -> Option<Endpoint> {
    if entry[..4] != MAGIC || entry[11..].iter().any(|b| *b != 0) {
        return None;
    }
    let udp = match entry[4] {
        TCP4 => false,
        UDP4 => true,
        _ => return None,
    };
    let ip = Ipv4Addr::new(entry[5], entry[6], entry[7], entry[8]);
    let port = u16::from_be_bytes([entry[9], entry[10]]);
    (port != 0).then_some(Endpoint {
        addr: SocketAddr::new(IpAddr::V4(ip), port),
        udp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(text: &str, udp: bool) -> Endpoint {
        Endpoint {
            addr: text.parse().unwrap(),
            udp,
        }
    }

    #[test]
    fn an_endpoint_survives_the_entry_and_nothing_else_is_taken() {
        for e in [at("93.184.216.34:47474", false), at("8.8.8.8:1", true)] {
            assert_eq!(decode(&encode(e).unwrap()), Some(e));
        }
        // Not public, port zero, IPv6: not carried.
        assert!(encode(at("192.168.1.2:47474", false)).is_none());
        assert!(encode(at("10.0.0.1:47474", false)).is_none());
        assert!(encode(at("93.184.216.34:0", false)).is_none());
        assert!(encode(at("[2001:db8::1]:47474", false)).is_none());
        let good = encode(at("93.184.216.34:47474", false)).unwrap();
        for at in 0..crate::SERVICE_LEN {
            let mut bad = good;
            bad[at] ^= 0x80;
            if at <= 4 || at > 10 {
                assert_eq!(decode(&bad), None, "octet {at}");
            }
        }
        assert_eq!(decode(&[7; 16]), None);
    }
}
