//! Pinned octets of the address format (identity/address, releases/freeze section 4).

use im_core::{address::Address, identity::IdentityKey};

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn vectors() -> Vec<(&'static str, String)> {
    let a = Address::from_peer_id(&key(1).peer_id().unwrap());
    let b = Address::from_peer_id(&key(2).peer_id().unwrap());
    let text_a = String::from_utf8(a.encode().to_vec()).unwrap();
    let text_b = String::from_utf8(b.encode().to_vec()).unwrap();
    vec![
        ("address_a", text_a.clone()),
        ("address_b", text_b),
        ("host_a", format!("{text_a}.indie")),
        ("host_a_service", format!("chat-1.{text_a}.indie")),
    ]
}

const PINNED: &[(&str, &str)] = &[
    (
        "address_a",
        "rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib",
    ),
    (
        "address_b",
        "qe4xodvipulv6vvdkrtmgtd6ztfy3curwtxdpis56yhvxd6jwokmwayb",
    ),
    (
        "host_a",
        "rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib.indie",
    ),
    (
        "host_a_service",
        "chat-1.rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib.indie",
    ),
];

#[test]
#[ignore]
fn print_vectors() {
    for (name, text) in vectors() {
        println!("(\"{name}\", \"{text}\"),");
    }
}

#[test]
fn address_vectors_are_stable_and_parse_back() {
    let produced = vectors();
    assert_eq!(produced.len(), PINNED.len());
    for ((name, text), (pinned_name, pinned)) in produced.iter().zip(PINNED) {
        assert_eq!(name, pinned_name);
        assert_eq!(text, pinned, "{name}");
    }
    let a = Address::from_peer_id(&key(1).peer_id().unwrap());
    let decoded = Address::decode(PINNED[0].1.as_bytes()).unwrap();
    assert_eq!(decoded, a);
    let host = im_core::address::parse_host(PINNED[3].1.as_bytes()).unwrap();
    assert_eq!(host.address, a);
    assert_eq!(host.service, Some(&b"chat-1"[..]));
}
