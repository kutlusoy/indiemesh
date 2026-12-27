use super::*;
use im_core::identity::IdentityKey;

fn peer(seed: u8) -> PeerId {
    IdentityKey::from_seed(&[seed; 32])
        .unwrap()
        .peer_id()
        .unwrap()
}

fn tcp(text: &str) -> Endpoint {
    Endpoint {
        addr: text.parse().unwrap(),
        udp: false,
    }
}

fn udp(text: &str) -> Endpoint {
    Endpoint {
        addr: text.parse().unwrap(),
        udp: true,
    }
}

#[test]
fn payload_round_trips_and_rejects_damage() {
    let payload = Payload {
        tcp_port: 47474,
        udp_port: 47475,
        entries: vec![(tcp("8.8.8.8:80"), 3), (udp("[2001:db8::1]:9"), 600)],
        seen: None,
        reach: None,
    };
    let bytes = payload.encode();
    assert_eq!(Payload::decode(&bytes), Some(payload));
    for cut in 0..bytes.len() {
        assert!(Payload::decode(&bytes[..cut]).is_none(), "cut {cut}");
    }
    let mut long = bytes.clone();
    long.push(0);
    assert!(Payload::decode(&long).is_none());
    let mut bad = bytes.clone();
    bad[5] = 9;
    assert!(Payload::decode(&bad).is_none());
    let mut many = vec![0, 1, 0, 2, 17];
    many.extend(std::iter::repeat_n(0, 17 * 9));
    assert!(Payload::decode(&many).is_none());
}

#[test]
fn the_address_seen_travels_with_the_payload_and_nothing_trails_it() {
    for seen in ["93.184.216.34", "2001:db8::7"] {
        let payload = Payload {
            tcp_port: 1,
            udp_port: 2,
            entries: vec![(tcp("8.8.8.8:80"), 3)],
            seen: Some(seen.parse().unwrap()),
            reach: Some(seen.len() > 10),
        };
        let bytes = payload.encode();
        assert_eq!(Payload::decode(&bytes), Some(payload));
        for cut in 0..bytes.len() {
            let _ = Payload::decode(&bytes[..cut]);
        }
        let mut long = bytes.clone();
        long.push(0);
        assert!(Payload::decode(&long).is_none());
        // Cut inside the address or before the answer: a shorter payload is still a payload only
        // when the cut falls on a field boundary, so the last octet is the only such cut here.
        assert!(Payload::decode(&bytes[..bytes.len() - 2]).is_none());
        let mut twice = bytes.clone();
        twice.push(0x12);
        assert!(Payload::decode(&twice).is_none());
    }
}

#[test]
fn private_and_local_addresses_stay_out_unless_the_source_is_private() {
    let now = Instant::now();
    let mut book = Book::default();
    assert!(!book.learn(peer(1), tcp("192.168.1.5:80"), false, now));
    assert!(!book.learn(peer(1), tcp("10.0.0.1:80"), false, now));
    assert!(!book.learn(peer(1), tcp("127.0.0.1:80"), false, now));
    assert!(!book.learn(peer(1), tcp("0.0.0.0:80"), true, now));
    assert!(book.learn(peer(1), tcp("127.0.0.1:81"), true, now));
    assert!(!book.learn(peer(1), tcp("8.8.8.8:0"), false, now));
    assert!(!book.learn(peer(1), tcp("100.64.0.1:80"), false, now));
    assert!(!book.learn(peer(1), tcp("[fe80::1]:80"), false, now));
    assert!(book.learn(peer(1), tcp("192.168.1.5:80"), true, now));
    assert!(book.learn(peer(1), tcp("8.8.8.8:80"), false, now));
    assert_eq!(book.len(), 3);
}

#[test]
fn one_source_and_one_prefix_cannot_fill_the_book() {
    let now = Instant::now();
    let mut book = Book::default();
    for i in 0..100u16 {
        let ip = format!("{}.{}.1.1:80", 20 + i / 50, i % 50 + 1);
        book.learn(peer(1), tcp(&ip), false, now);
    }
    assert_eq!(book.len(), MAX_PER_SOURCE);
    let mut book = Book::default();
    for i in 0..40u8 {
        book.learn(peer(i), tcp(&format!("30.30.{i}.1:80")), false, now);
    }
    assert_eq!(book.len(), MAX_PER_PREFIX);
    let mut book = Book::default();
    for i in 0..=255u8 {
        for j in 0..2u8 {
            book.learn(
                peer(i),
                tcp(&format!("{}.{}.1.1:80", 40 + j, i)),
                false,
                now,
            );
        }
    }
    assert!(book.len() <= MAX_ENTRIES);
}

#[test]
fn only_verified_endpoints_are_shared_and_failures_age_entries_out() {
    let now = Instant::now();
    let mut book = Book::default();
    book.learn(peer(1), tcp("8.8.8.8:80"), false, now);
    assert!(book.share(false, now).is_empty());
    book.mark_ok(tcp("8.8.8.8:80"), now);
    book.mark_ok(tcp("192.168.1.2:80"), now);
    let later = now + Duration::from_secs(600);
    let shared = book.share(false, later);
    assert_eq!(shared, vec![(tcp("8.8.8.8:80"), 10)]);
    assert_eq!(book.share(true, later).len(), 2);
    for _ in 0..MAX_FAILS {
        book.mark_fail(tcp("8.8.8.8:80"), later);
    }
    assert_eq!(book.len(), 1);
}

#[test]
fn dials_prefer_new_prefixes_and_wait_between_tries() {
    let now = Instant::now();
    let mut book = Book::default();
    book.learn(peer(1), tcp("20.1.1.1:80"), false, now);
    book.learn(peer(1), tcp("21.1.1.1:80"), false, now);
    let connected = ["20.1.9.9:80".parse().unwrap()];
    assert_eq!(
        book.next_dial(&connected, now, false),
        Some(tcp("21.1.1.1:80"))
    );
    // The second one is in a prefix that has a neighbour already, and the
    // first is waiting for its retry time.
    assert_eq!(
        book.next_dial(&connected, now, false),
        Some(tcp("20.1.1.1:80"))
    );
    assert_eq!(book.next_dial(&connected, now, false), None);
    let later = now + RETRY;
    assert!(book.next_dial(&connected, later, false).is_some());
    // An address that is connected is never dialed again.
    let all = [
        "20.1.1.1:80".parse().unwrap(),
        "21.1.1.1:80".parse().unwrap(),
    ];
    assert_eq!(book.next_dial(&all, later + RETRY, false), None);
}

#[test]
fn decoding_survives_random_input() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    for _ in 0..5000 {
        let len = (state % 120) as usize;
        let bytes: Vec<u8> = (0..len)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                state as u8
            })
            .collect();
        let _ = Payload::decode(&bytes);
    }
}

#[test]
fn shares_are_a_random_sample_of_everything_verified() {
    let now = Instant::now();
    let mut book = Book::default();
    for i in 0..40u8 {
        book.mark_ok(tcp(&format!("{}.{}.1.1:80", 20 + i / 8, i)), now);
    }
    let mut seen = std::collections::HashSet::new();
    for _ in 0..20 {
        let shared = book.share(false, now);
        assert_eq!(shared.len(), MAX_SHARED);
        seen.extend(shared.into_iter().map(|(e, _)| e));
    }
    assert!(seen.len() > 30, "only {} different endpoints", seen.len());
}

#[test]
fn far_dials_need_a_prefix_without_a_neighbour() {
    let now = Instant::now();
    let mut book = Book::default();
    book.learn(peer(1), tcp("20.1.1.1:80"), false, now);
    let near = ["20.1.9.9:80".parse().unwrap()];
    assert_eq!(book.next_dial(&near, now, true), None);
    book.learn(peer(1), tcp("21.1.1.1:80"), false, now);
    assert_eq!(book.next_dial(&near, now, true), Some(tcp("21.1.1.1:80")));
}

#[test]
fn restored_endpoints_are_verified_but_old() {
    let now = Instant::now();
    let mut book = Book::default();
    book.restore(tcp("8.8.8.8:80"), now);
    book.restore(tcp("8.8.8.8:80"), now);
    book.restore(tcp("8.8.4.4:0"), now);
    assert_eq!(book.verified(), vec![tcp("8.8.8.8:80")]);
    let shared = book.share(false, now);
    assert_eq!(shared.len(), 1);
    assert!(shared[0].1 >= 1000 || shared[0].1 == 0);
    assert_eq!(book.next_dial(&[], now, false), Some(tcp("8.8.8.8:80")));
}

#[test]
fn an_endpoint_is_verified_only_for_its_owner() {
    let now = Instant::now();
    let mut book = Book::default();
    book.set_retry(Duration::ZERO);
    let e = tcp("8.8.8.8:80");
    assert!(book.learn_owned(peer(1), e, false, now));
    // Another identity claiming the same endpoint gets its own entry.
    assert!(book.learn_owned(peer(2), e, false, now));
    assert_eq!(book.len(), 2);
    assert!(book.verified().is_empty());
    let mut book = Book::default();
    assert!(book.learn_owned(peer(1), e, false, now));
    assert!(book.verified().is_empty());
    assert!(book.mark_ok_for(e, Some(peer(1)), now));
    assert_eq!(book.verified(), vec![e]);
    // A hint without an owner that is claimed later gets the owner and keeps one entry.
    let mut book = Book::default();
    assert!(book.learn(peer(9), e, false, now));
    assert!(book.learn_owned(peer(1), e, false, now));
    assert_eq!(book.len(), 1);
    assert_eq!(book.next_target(&[], now, false), Some((e, Some(peer(1)))));
    // Failures count against the owner's entry.
    for _ in 0..10 {
        book.mark_fail_for(e, Some(peer(2)), now);
    }
    assert_eq!(book.len(), 1);
    for _ in 0..10 {
        book.mark_fail_for(e, Some(peer(1)), now);
    }
    assert_eq!(book.len(), 0);
}

#[test]
fn a_restored_endpoint_keeps_the_identity_it_answered_as() {
    let mut book = Book::default();
    let now = Instant::now();
    book.restore_owned(tcp("8.8.8.8:80"), Some(peer(1)), now);
    book.restore_owned(tcp("8.8.8.8:80"), Some(peer(1)), now);
    book.restore_owned(tcp("8.8.8.8:80"), Some(peer(2)), now);
    assert_eq!(
        book.kept(),
        vec![
            (tcp("8.8.8.8:80"), Some(peer(1))),
            (tcp("8.8.8.8:80"), Some(peer(2)))
        ]
    );
    // Another identity that answers there gets its own entry; the restored ones stay as they were.
    assert!(book.mark_ok_for(tcp("8.8.8.8:80"), Some(peer(3)), now));
    assert_eq!(book.kept().len(), 3);
}

#[test]
fn a_payload_is_cut_to_the_frame_of_a_small_link() {
    let entries: Vec<(Endpoint, u16)> = (1..=16u8)
        .map(|n| (tcp(&format!("203.0.113.{n}:7000")), u16::from(n)))
        .collect();
    let payload = Payload {
        tcp_port: 7000,
        udp_port: 7001,
        entries: entries.clone(),
        seen: Some("198.51.100.7".parse().unwrap()),
        reach: Some(true),
    };
    let full = payload.encode();
    assert_eq!(payload.encode_within(usize::MAX), full);
    for limit in [100usize, 120, 150, 200] {
        let bytes = payload.encode_within(limit);
        assert!(bytes.len() <= limit, "{limit}: {}", bytes.len());
        let back = Payload::decode(&bytes).expect("a cut payload still decodes");
        assert_eq!((back.tcp_port, back.udp_port), (7000, 7001));
        assert_eq!(
            back.entries[..],
            entries[..back.entries.len()],
            "the first ones stay"
        );
    }
    // At 100 octets the entries shrink before anything else does.
    let small = Payload::decode(&payload.encode_within(100)).unwrap();
    assert!(small.entries.len() < 16 && small.seen.is_some() && small.reach == Some(true));
    // With no room for an entry the address seen goes first, then the answer; the ports stay.
    let mid = Payload::decode(&payload.encode_within(10)).unwrap();
    assert!(mid.entries.is_empty() && mid.seen.is_none() && mid.reach == Some(true));
    let tiny = Payload::decode(&payload.encode_within(5)).unwrap();
    assert!(tiny.entries.is_empty() && tiny.seen.is_none() && tiny.reach.is_none());
    assert_eq!(payload.encode_within(0).len(), 5);
}
