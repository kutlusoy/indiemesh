use super::*;

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

#[test]
fn an_announcement_is_129_octets_and_round_trips() {
    let ann = Announcement::sign(&key(1), 7, 60, FLAG_FORWARDING).unwrap();
    let bytes = encode_announce(32, &ann);
    assert_eq!(bytes.len(), 129);
    assert_eq!(
        decode(&bytes).unwrap(),
        Frame::Announce {
            hop_limit: 32,
            announcement: ann
        }
    );
    ann.verify().unwrap();
}

#[test]
fn the_signature_covers_the_signed_fields_only() {
    let ann = Announcement::sign(&key(1), 7, 60, 0).unwrap();
    // Relays change these fields.
    let relayed = Announcement {
        hops: 9,
        metric: 400,
        path_mtu: 200,
        ..ann
    };
    relayed.verify().unwrap();
    for forged in [
        Announcement { sequence: 8, ..ann },
        Announcement {
            lifetime: 61,
            ..ann
        },
        Announcement {
            flags: FLAG_GATEWAY,
            ..ann
        },
        Announcement {
            identity: *key(2).peer_id().unwrap().as_bytes(),
            ..ann
        },
    ] {
        assert_eq!(forged.verify(), Err(WireError::InvalidSignature));
    }
}

#[test]
fn destination_ids_are_stable_and_distinct() {
    let a = key(1).peer_id().unwrap();
    let b = key(2).peer_id().unwrap();
    assert_eq!(DestId::of(&a), DestId::of(&a));
    assert_ne!(DestId::of(&a), DestId::of(&b));
    // Known value: first 16 octets of SHA-256("IndieMesh/IM-0034/v1/destination:" || peer id).
    let mut hash = Sha256::new();
    hash.update(b"IndieMesh/IM-0034/v1/destination:");
    hash.update(a.as_bytes());
    assert_eq!(DestId::of(&a).as_bytes()[..], hash.finalize()[..16]);
}

#[test]
fn data_and_error_frames_round_trip() {
    let a = DestId::of(&key(1).peer_id().unwrap());
    let b = DestId::of(&key(2).peer_id().unwrap());
    let bytes = encode_data(9, &a, &b, b"payload");
    assert_eq!(bytes.len(), 36 + 7);
    assert_eq!(
        decode(&bytes).unwrap(),
        Frame::Data {
            hop_limit: 9,
            destination: a,
            source: b,
            payload: b"payload"
        }
    );
    assert_eq!(
        decode(&encode_error(&a)).unwrap(),
        Frame::Error { destination: a }
    );
}

#[test]
fn malformed_frames_are_rejected() {
    let ann = Announcement::sign(&key(1), 1, 60, 0).unwrap();
    let good = encode_announce(8, &ann);
    assert_eq!(decode(&[]), Err(WireError::Truncated));
    assert_eq!(decode(&good[..120]), Err(WireError::Truncated));
    let mut long = good.clone();
    long.push(0);
    assert_eq!(decode(&long), Err(WireError::TrailingBytes));
    let mut reserved = good.clone();
    reserved[3] = 1;
    assert_eq!(decode(&reserved), Err(WireError::NonZeroReserved));
    let mut version = good.clone();
    version[4] = 3;
    assert_eq!(decode(&version), Err(WireError::UnsupportedVersion));
    let mut flags = good.clone();
    let at = 4 + 2 + PEER_ID_LEN + 4 + 2;
    flags[at + 1] = 0x80;
    assert_eq!(decode(&flags), Err(WireError::UnknownFlags));
    // An invalid key is found when the signature is verified, not when decoding.
    let mut identity = good.clone();
    identity[6] = 0xFF;
    let Frame::Announce { announcement, .. } = decode(&identity).unwrap() else {
        panic!("not an announcement");
    };
    assert_eq!(announcement.verify(), Err(WireError::InvalidIdentity));
    assert_eq!(decode(&[7, 1, 0, 0]), Err(WireError::UnknownKind));
    assert_eq!(decode(&[2, 1, 0, 0]), Err(WireError::Unsupported));
    assert_eq!(decode(&[0, 1, 0, 0, 1, 2, 3]), Err(WireError::Truncated));
    let mut error = encode_error(&DestId::from_bytes([1; 16]));
    error.push(0);
    assert_eq!(decode(&error), Err(WireError::TrailingBytes));
}

#[test]
fn decoding_never_panics_on_arbitrary_input() {
    let ann = Announcement::sign(&key(3), 1, 60, 0).unwrap();
    let good = encode_announce(8, &ann);
    // Every prefix and every single-octet corruption decodes or errors.
    for len in 0..good.len() {
        let _ = decode(&good[..len]);
    }
    for at in 0..good.len() {
        for value in [0u8, 1, 0x7F, 0x80, 0xFF] {
            let mut copy = good.clone();
            copy[at] = value;
            let _ = decode(&copy);
        }
    }
}

#[test]
fn a_service_record_round_trips_and_checks_its_lengths() {
    let key = IdentityKey::from_seed(&[5; 32]).unwrap();
    for count in 0..=MAX_SERVICES {
        let services: Vec<[u8; SERVICE_LEN]> = (0..count as u8).map(|t| [t; SERVICE_LEN]).collect();
        let record = ServiceRecord::sign(&key, 7, 60, &services).unwrap();
        record.verify().unwrap();
        let frame = encode_services(9, &record);
        assert_eq!(frame.len(), ServiceRecord::frame_len(count));
        assert_eq!(
            decode(&frame),
            Ok(Frame::Services {
                hop_limit: 9,
                record
            })
        );
        assert_eq!(decode(&frame[..frame.len() - 1]), Err(WireError::Truncated));
        let mut longer = frame.clone();
        longer.push(0);
        assert_eq!(decode(&longer), Err(WireError::TrailingBytes));
    }
    let too_many = alloc::vec![[0u8; SERVICE_LEN]; MAX_SERVICES + 1];
    assert_eq!(
        ServiceRecord::sign(&key, 1, 1, &too_many),
        Err(WireError::TooManyServices)
    );
    let record = ServiceRecord::sign(&key, 7, 60, &[[1; SERVICE_LEN]]).unwrap();
    let mut changed = record;
    changed.services[0][0] ^= 1;
    assert_eq!(changed.verify(), Err(WireError::InvalidSignature));
}
