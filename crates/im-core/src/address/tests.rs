use super::*;
use crate::identity::IdentityKey;

const VECTOR: &[u8; TEXT_LEN] = b"rkeohxlubhyzl7ks3mwtzos5olfgocn7dwkbeg7toseadnapn5oh2zib";

fn peer(seed: u8) -> PeerId {
    IdentityKey::from_seed(&[seed; 32])
        .unwrap()
        .peer_id()
        .unwrap()
}

#[test]
fn known_vector_for_seed_one() {
    let address = Address::from_peer_id(&peer(1));
    assert_eq!(&address.encode(), VECTOR);
    assert_eq!(Address::decode(VECTOR).unwrap(), address);
}

#[test]
fn round_trip_recovers_the_peer_identifier() {
    for seed in 1..=8 {
        let id = peer(seed);
        let text = Address::from_peer_id(&id).encode();
        assert_eq!(Address::decode(&text).unwrap().to_peer_id().unwrap(), id);
    }
}

#[test]
fn decoding_is_case_insensitive() {
    let mut upper = *VECTOR;
    upper.make_ascii_uppercase();
    assert_eq!(Address::decode(&upper), Address::decode(VECTOR));
}

#[test]
fn wrong_length_characters_and_checksum_are_rejected() {
    assert_eq!(
        Address::decode(&VECTOR[..TEXT_LEN - 1]),
        Err(AddressError::InvalidLength)
    );
    let mut long = [b'a'; TEXT_LEN + 1];
    long[..TEXT_LEN].copy_from_slice(VECTOR);
    assert_eq!(Address::decode(&long), Err(AddressError::InvalidLength));
    for bad in *b"0189=- " {
        let mut text = *VECTOR;
        text[10] = bad;
        assert_eq!(Address::decode(&text), Err(AddressError::InvalidCharacter));
    }
    for index in 0..TEXT_LEN {
        let mut text = *VECTOR;
        text[index] = if text[index] == b'a' { b'b' } else { b'a' };
        assert!(Address::decode(&text).is_err(), "position {index}");
    }
}

#[test]
fn unknown_versions_and_invalid_keys_are_rejected() {
    // A well-formed checksum over an unsupported version.
    let mut binary = [0; BINARY_LEN];
    binary[..PAYLOAD_LEN].copy_from_slice(&peer(1).public_key());
    binary[BINARY_LEN - 1] = 2;
    let sum = checksum(2, &peer(1).public_key());
    binary[PAYLOAD_LEN..PAYLOAD_LEN + CHECKSUM_LEN].copy_from_slice(&sum);
    let text = encode_binary(&binary);
    assert_eq!(
        Address::decode(&text),
        Err(AddressError::UnsupportedVersion)
    );
    // A correct checksum over a key that is not a valid Ed25519 identity.
    let weak = [0; PAYLOAD_LEN];
    let mut binary = [0; BINARY_LEN];
    binary[..PAYLOAD_LEN].copy_from_slice(&weak);
    binary[PAYLOAD_LEN..PAYLOAD_LEN + CHECKSUM_LEN]
        .copy_from_slice(&checksum(VERSION_ED25519, &weak));
    binary[BINARY_LEN - 1] = VERSION_ED25519;
    assert_eq!(
        Address::decode(&encode_binary(&binary)),
        Err(AddressError::InvalidKey)
    );
}

fn encode_binary(binary: &[u8; BINARY_LEN]) -> [u8; TEXT_LEN] {
    let mut text = [0; TEXT_LEN];
    let mut buffer = 0u16;
    let mut bits = 0;
    let mut at = 0;
    for byte in binary {
        buffer = (buffer << 8) | u16::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            text[at] = ALPHABET[usize::from((buffer >> bits) & 31)];
            at += 1;
        }
    }
    text
}

fn host(service: Option<&str>, suffix: &str) -> std::vec::Vec<u8> {
    let mut out = std::vec::Vec::new();
    if let Some(service) = service {
        out.extend_from_slice(service.as_bytes());
        out.push(b'.');
    }
    out.extend_from_slice(VECTOR);
    out.extend_from_slice(suffix.as_bytes());
    out
}

#[test]
fn hosts_with_and_without_a_service_label() {
    let plain = host(None, ".indie");
    let parsed = parse_host(&plain).unwrap();
    assert_eq!(parsed.service, None);
    assert_eq!(parsed.address, Address::from_peer_id(&peer(1)));
    let with_service = host(Some("chat-1"), ".indie");
    assert_eq!(
        parse_host(&with_service).unwrap().service,
        Some(b"chat-1".as_slice())
    );
    assert!(parse_host(&host(None, ".INDIE.")).is_ok());
}

#[test]
fn malformed_hosts_are_rejected() {
    assert_eq!(
        parse_host(&host(None, ".com")),
        Err(AddressError::InvalidHost)
    );
    assert_eq!(parse_host(&host(None, "")), Err(AddressError::InvalidHost));
    assert_eq!(parse_host(b".indie"), Err(AddressError::InvalidLength));
    for service in ["", "-a", "a-", "A", "a_b", "a.b", "é"] {
        assert!(
            parse_host(&host(Some(service), ".indie")).is_err(),
            "{service}"
        );
    }
    let long = "a".repeat(MAX_LABEL_LEN + 1);
    assert_eq!(
        parse_host(&host(Some(&long), ".indie")),
        Err(AddressError::InvalidService)
    );
    let longest = "a".repeat(MAX_LABEL_LEN);
    assert!(parse_host(&host(Some(&longest), ".indie")).is_ok());
}

#[test]
fn text_form_fits_one_dns_label() {
    const { assert!(TEXT_LEN <= MAX_LABEL_LEN) };
}
