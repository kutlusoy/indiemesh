use super::*;

fn key(seed: u8) -> IdentityKey {
    IdentityKey::from_seed(&[seed; 32]).unwrap()
}

fn id(seed: u8) -> PeerId {
    key(seed).peer_id().unwrap()
}

#[test]
fn invitation_round_trip_and_every_byte_is_authenticated() {
    let card = Invitation::create(&key(1), Caps::GATEWAY.union(Caps::RELAY), 500).unwrap();
    let encoded = card.encode();
    assert_eq!(Invitation::decode(&encoded), Ok(card));
    assert_eq!(card.peer(), id(1));
    assert_eq!(card.offers(), Caps::GATEWAY.union(Caps::RELAY));
    assert_eq!(card.not_after(), 500);
    for index in 0..INVITATION_LEN {
        let mut changed = encoded;
        changed[index] ^= 1;
        assert!(Invitation::decode(&changed).is_err(), "byte {index}");
    }
    for len in [0, INVITATION_LEN - 1, INVITATION_LEN + 1] {
        let mut longer = [0; INVITATION_LEN + 1];
        longer[..INVITATION_LEN].copy_from_slice(&encoded);
        assert_eq!(
            Invitation::decode(&longer[..len]),
            Err(TrustError::InvalidLength)
        );
    }
}

#[test]
fn invitation_rejects_unknown_capability_bits_even_when_signed() {
    let mut body = Invitation::create(&key(1), Caps::NONE, 0).unwrap().encode();
    body[4 + PEER_ID_LEN] = 0x10;
    let (input, len) = signed_input(INVITATION_LABEL, &body[..INVITATION_LEN - SIGNATURE_LEN]);
    let signature = key(1).sign(&input[..len]);
    body[INVITATION_LEN - SIGNATURE_LEN..].copy_from_slice(&signature);
    assert_eq!(Invitation::decode(&body), Err(TrustError::InvalidEncoding));
}

#[test]
fn invitation_expiry_uses_caller_time() {
    let open = Invitation::create(&key(1), Caps::NONE, 0).unwrap();
    assert!(open.is_valid_at(u64::MAX));
    let limited = Invitation::create(&key(1), Caps::NONE, 100).unwrap();
    assert!(limited.is_valid_at(100));
    assert!(!limited.is_valid_at(101));
}

#[test]
fn signed_statements_are_domain_separated() {
    let card = Invitation::create(&key(1), Caps::NONE, 0).unwrap().encode();
    let mut as_revocation = [0; REVOCATION_LEN];
    as_revocation[..4].copy_from_slice(b"IMR1");
    as_revocation[4..4 + PEER_ID_LEN].copy_from_slice(id(1).as_bytes());
    as_revocation[4 + PEER_ID_LEN..].copy_from_slice(&card[INVITATION_LEN - SIGNATURE_LEN..]);
    assert_eq!(
        Revocation::decode(&as_revocation),
        Err(TrustError::InvalidSignature)
    );
}

#[test]
fn introduction_round_trip_and_self_introduction_rejected() {
    let statement = Introduction::create(&key(1), id(2), Caps::MESSAGE, 90).unwrap();
    let encoded = statement.encode();
    assert_eq!(Introduction::decode(&encoded), Ok(statement));
    assert_eq!(statement.introducer(), id(1));
    assert_eq!(statement.introduced(), id(2));
    for index in 0..INTRODUCTION_LEN {
        let mut changed = encoded;
        changed[index] ^= 1;
        assert!(Introduction::decode(&changed).is_err(), "byte {index}");
    }
    assert_eq!(
        Introduction::create(&key(1), id(1), Caps::MESSAGE, 0),
        Err(TrustError::SelfReference)
    );
}

#[test]
fn revocation_round_trip_and_forgery_rejected() {
    let revocation = Revocation::create(&key(1)).unwrap();
    let encoded = revocation.encode();
    assert_eq!(Revocation::decode(&encoded), Ok(revocation));
    assert_eq!(revocation.peer(), id(1));
    let mut forged = encoded;
    forged[4..4 + PEER_ID_LEN].copy_from_slice(id(2).as_bytes());
    assert_eq!(
        Revocation::decode(&forged),
        Err(TrustError::InvalidSignature)
    );
}

#[test]
fn verified_peer_gets_only_granted_capabilities() {
    let mut store = TrustStore::<4>::new(id(9));
    assert!(!store.authorized(&id(1), Caps::MESSAGE, 0));
    store.trust_verified(id(1), Caps::MESSAGE).unwrap();
    assert!(store.authorized(&id(1), Caps::MESSAGE, 0));
    assert!(!store.authorized(&id(1), Caps::RELAY, 0));
    assert!(!store.authorized(&id(1), Caps::NONE, 0));
    assert_eq!(store.get(&id(1)).unwrap().level(), Level::Verified);
    assert_eq!(
        store.trust_verified(id(9), Caps::MESSAGE),
        Err(TrustError::SelfReference)
    );
}

#[test]
fn blocked_identity_stays_blocked_until_explicitly_unblocked() {
    let mut store = TrustStore::<4>::new(id(9));
    store.trust_verified(id(1), Caps::MESSAGE).unwrap();
    store.block(id(1)).unwrap();
    assert!(!store.authorized(&id(1), Caps::MESSAGE, 0));
    assert_eq!(
        store.trust_verified(id(1), Caps::MESSAGE),
        Err(TrustError::Blocked)
    );
    assert!(!store.remove(&id(1)));
    assert!(store.unblock(&id(1)));
    assert!(!store.authorized(&id(1), Caps::MESSAGE, 0));
    store.trust_verified(id(1), Caps::MESSAGE).unwrap();
}

#[test]
fn introductions_need_a_verified_introducer_with_the_introduce_capability() {
    let mut store = TrustStore::<4>::new(id(9));
    let statement = Introduction::create(&key(1), id(2), Caps::MESSAGE, 0).unwrap();
    assert_eq!(
        store.accept_introduction(&statement, 0),
        Err(TrustError::NotAuthorized)
    );
    store.trust_verified(id(1), Caps::MESSAGE).unwrap();
    assert_eq!(
        store.accept_introduction(&statement, 0),
        Err(TrustError::NotAuthorized)
    );
    store
        .trust_verified(id(1), Caps::MESSAGE.union(Caps::INTRODUCE))
        .unwrap();
    assert_eq!(store.accept_introduction(&statement, 0), Ok(Outcome::Added));
    assert!(store.authorized(&id(2), Caps::MESSAGE, 0));
    assert_eq!(store.get(&id(2)).unwrap().introducer(), Some(id(1)));
}

#[test]
fn introduced_peers_are_limited_and_not_transitive() {
    let mut store = TrustStore::<4>::new(id(9));
    store
        .trust_verified(id(1), Caps::MESSAGE.union(Caps::INTRODUCE))
        .unwrap();
    let wide = Introduction::create(
        &key(1),
        id(2),
        Caps::MESSAGE
            .union(Caps::RELAY)
            .union(Caps::GATEWAY)
            .union(Caps::INTRODUCE),
        0,
    )
    .unwrap();
    store.accept_introduction(&wide, 0).unwrap();
    assert!(store.authorized(&id(2), Caps::MESSAGE, 0));
    for denied in [Caps::RELAY, Caps::GATEWAY, Caps::INTRODUCE] {
        assert!(!store.authorized(&id(2), denied, 0));
    }
    let chained = Introduction::create(&key(2), id(3), Caps::MESSAGE, 0).unwrap();
    assert_eq!(
        store.accept_introduction(&chained, 0),
        Err(TrustError::NotAuthorized)
    );
    let no_message = Introduction::create(&key(1), id(4), Caps::RELAY, 0).unwrap();
    assert_eq!(
        store.accept_introduction(&no_message, 0),
        Err(TrustError::NotAuthorized)
    );
}

#[test]
fn introduction_never_downgrades_or_overrides_a_decision() {
    let mut store = TrustStore::<4>::new(id(9));
    store
        .trust_verified(id(1), Caps::MESSAGE.union(Caps::INTRODUCE))
        .unwrap();
    store
        .trust_verified(id(2), Caps::MESSAGE.union(Caps::RELAY))
        .unwrap();
    let verified = Introduction::create(&key(1), id(2), Caps::MESSAGE, 0).unwrap();
    assert_eq!(
        store.accept_introduction(&verified, 0),
        Ok(Outcome::Unchanged)
    );
    assert_eq!(store.get(&id(2)).unwrap().level(), Level::Verified);
    assert!(store.authorized(&id(2), Caps::RELAY, 0));
    store.block(id(3)).unwrap();
    let blocked = Introduction::create(&key(1), id(3), Caps::MESSAGE, 0).unwrap();
    assert_eq!(
        store.accept_introduction(&blocked, 0),
        Err(TrustError::Blocked)
    );
    let own = Introduction::create(&key(1), id(9), Caps::MESSAGE, 0).unwrap();
    assert_eq!(
        store.accept_introduction(&own, 0),
        Err(TrustError::SelfReference)
    );
}

#[test]
fn introduced_entries_expire_and_expired_statements_are_refused() {
    let mut store = TrustStore::<4>::new(id(9));
    store
        .trust_verified(id(1), Caps::MESSAGE.union(Caps::INTRODUCE))
        .unwrap();
    let statement = Introduction::create(&key(1), id(2), Caps::MESSAGE, 100).unwrap();
    assert_eq!(
        store.accept_introduction(&statement, 101),
        Err(TrustError::Expired)
    );
    store.accept_introduction(&statement, 100).unwrap();
    assert!(store.authorized(&id(2), Caps::MESSAGE, 100));
    assert!(!store.authorized(&id(2), Caps::MESSAGE, 101));
    assert_eq!(store.expire(101), 1);
    assert!(store.get(&id(2)).is_none());
    assert!(store.get(&id(1)).is_some());
}

#[test]
fn removing_or_blocking_an_introducer_drops_what_it_introduced() {
    for block in [false, true] {
        let mut store = TrustStore::<4>::new(id(9));
        store
            .trust_verified(id(1), Caps::MESSAGE.union(Caps::INTRODUCE))
            .unwrap();
        store
            .accept_introduction(
                &Introduction::create(&key(1), id(2), Caps::MESSAGE, 0).unwrap(),
                0,
            )
            .unwrap();
        if block {
            store.block(id(1)).unwrap();
        } else {
            assert!(store.remove(&id(1)));
        }
        assert!(store.get(&id(2)).is_none());
        assert!(!store.authorized(&id(2), Caps::MESSAGE, 0));
    }
}

#[test]
fn revocation_blocks_known_identities_and_ignores_unknown_ones() {
    let mut store = TrustStore::<2>::new(id(9));
    store.trust_verified(id(1), Caps::MESSAGE).unwrap();
    assert!(!store.apply_revocation(&Revocation::create(&key(5)).unwrap()));
    assert_eq!(store.len(), 1);
    assert!(store.apply_revocation(&Revocation::create(&key(1)).unwrap()));
    assert_eq!(store.get(&id(1)).unwrap().level(), Level::Blocked);
    assert!(!store.apply_revocation(&Revocation::create(&key(1)).unwrap()));
    assert!(!store.authorized(&id(1), Caps::MESSAGE, 0));
}

#[test]
fn capacity_is_bounded_and_existing_entries_can_be_updated() {
    let mut store = TrustStore::<2>::new(id(9));
    store.trust_verified(id(1), Caps::MESSAGE).unwrap();
    store.trust_verified(id(2), Caps::MESSAGE).unwrap();
    assert_eq!(
        store.trust_verified(id(3), Caps::MESSAGE),
        Err(TrustError::Capacity)
    );
    assert_eq!(store.block(id(3)), Err(TrustError::Capacity));
    store.trust_verified(id(1), Caps::RELAY).unwrap();
    assert_eq!(store.len(), 2);
    assert!(store.authorized(&id(1), Caps::RELAY, 0));
    assert!(!store.authorized(&id(1), Caps::MESSAGE, 0));
    assert!(store.remove(&id(2)));
    store.trust_verified(id(3), Caps::MESSAGE).unwrap();
}

#[test]
fn capability_set_algebra() {
    assert_eq!(Caps::from_bits(16), None);
    assert_eq!(Caps::from_bits(15).unwrap().bits(), 15);
    assert!(Caps::MESSAGE.union(Caps::RELAY).contains(Caps::RELAY));
    assert!(!Caps::MESSAGE.contains(Caps::RELAY));
    assert!(Caps::MESSAGE.contains(Caps::NONE));
    assert_eq!(Caps::MESSAGE.intersect(Caps::RELAY), Caps::NONE);
}

#[test]
fn store_clock_enforces_introduction_expiry_for_admission() {
    let mut store = TrustStore::<4>::new(id(9));
    store
        .trust_verified(id(1), Caps::MESSAGE.union(Caps::INTRODUCE))
        .unwrap();
    store.trust_verified(id(5), Caps::RELAY).unwrap();
    store
        .accept_introduction(
            &Introduction::create(&key(1), id(2), Caps::MESSAGE, 100).unwrap(),
            0,
        )
        .unwrap();
    assert!(store.admits(&id(1)));
    assert!(store.admits(&id(2)));
    assert!(!store.admits(&id(5)));
    assert!(!store.admits(&id(3)));
    assert_eq!(store.advance(100), Ok(0));
    assert!(store.admits(&id(2)));
    assert_eq!(store.advance(50), Err(TrustError::ClockRegression));
    assert_eq!(store.advance(101), Ok(1));
    assert!(!store.admits(&id(2)));
}

#[test]
fn admitted_matches_raw_bytes_without_decoding() {
    let mut store = TrustStore::<2>::new(id(9));
    store.trust_verified(id(1), Caps::MESSAGE).unwrap();
    assert_eq!(store.admitted(id(1).as_bytes()), Some(id(1)));
    assert_eq!(store.admitted(&[0; PEER_ID_LEN]), None);
    assert_eq!(store.admitted(&id(1).as_bytes()[1..]), None);
    store.block(id(1)).unwrap();
    assert_eq!(store.admitted(id(1).as_bytes()), None);
}
