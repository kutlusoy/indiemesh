//! Pinned octets of the reliable transport packets (IM-0040, IM-0043
//! section 4). The packets are the plaintext of datagram session records.

use im_link::udp::transport::{Config, Transport};

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn config() -> Config {
    let mut config = Config::new(100);
    config.pacing = false;
    config
}

fn packet(t: &mut Transport, now: u64) -> Vec<u8> {
    let mut out = [0u8; 256];
    let n = t.poll_transmit(now, &mut out).unwrap();
    out[..n].to_vec()
}

fn vectors() -> Vec<(&'static str, Vec<u8>)> {
    let mut a = Transport::new(config(), 0).unwrap();
    let mut b = Transport::new(config(), 0).unwrap();
    a.send(b"hello").unwrap();
    a.send(b"world").unwrap();
    let first = packet(&mut a, 0);
    let second = packet(&mut a, 0);
    // The first data packet is lost: the receiver sees only the second and
    // acknowledges it selectively.
    b.receive(&second, 10).unwrap();
    let selective = packet(&mut b, 10);
    b.receive(&first, 20).unwrap();
    let cumulative = packet(&mut b, 20);
    a.receive(&cumulative, 30).unwrap();
    // After the keepalive interval of an idle link a ping goes out.
    let ping = packet(&mut a, 6_000);
    a.close();
    let close = packet(&mut a, 6_001);
    vec![
        ("data_0", first),
        ("data_1", second),
        ("ack_selective", selective),
        ("ack_cumulative", cumulative),
        ("ping", ping),
        ("close", close),
    ]
}

const PINNED: &[(&str, &str)] = &[
    ("data_0", "010000000068656c6c6f"),
    ("data_1", "0100000001776f726c64"),
    (
        "ack_selective",
        "020000000000400100000000000000000000000000000000000000000000000000000000000000",
    ),
    (
        "ack_cumulative",
        "020000000200400000000000000000000000000000000000000000000000000000000000000000",
    ),
    ("ping", "03"),
    ("close", "04"),
];

#[test]
#[ignore]
fn print_vectors() {
    for (name, bytes) in vectors() {
        println!("(\"{name}\", \"{}\"),", hex(&bytes));
    }
}

#[test]
fn transport_vectors_are_stable() {
    let produced = vectors();
    assert_eq!(produced.len(), PINNED.len());
    for ((name, bytes), (pinned_name, pinned)) in produced.iter().zip(PINNED) {
        assert_eq!(name, pinned_name);
        assert_eq!(&hex(bytes), pinned, "{name}");
    }
}
