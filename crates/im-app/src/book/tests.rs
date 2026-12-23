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
    assert_eq!(book.next_dial(&connected, now), Some(tcp("21.1.1.1:80")));
    // The second one is in a prefix that has a neighbour already, and the
    // first is waiting for its retry time.
    assert_eq!(book.next_dial(&connected, now), Some(tcp("20.1.1.1:80")));
    assert_eq!(book.next_dial(&connected, now), None);
    let later = now + RETRY;
    assert!(book.next_dial(&connected, later).is_some());
    // An address that is connected is never dialed again.
    let all = [
        "20.1.1.1:80".parse().unwrap(),
        "21.1.1.1:80".parse().unwrap(),
    ];
    assert_eq!(book.next_dial(&all, later + RETRY), None);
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
