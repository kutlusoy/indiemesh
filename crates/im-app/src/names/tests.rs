use super::*;
use crate::{
    gateway::tests::{join, key},
    Config,
};
use std::time::Duration;

#[test]
fn a_claim_round_trips_and_every_change_breaks_it() {
    let claim = NameClaim::sign(&key(1), "Berit's shop").unwrap();
    claim.verify().unwrap();
    let bytes = claim.encode();
    assert_eq!(NameClaim::decode(&bytes), Ok(claim.clone()));
    for cut in 0..bytes.len() {
        assert!(NameClaim::decode(&bytes[..cut]).is_err(), "cut {cut}");
    }
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(NameClaim::decode(&longer).is_err());
    for at in 0..bytes.len() {
        let mut changed = bytes.clone();
        changed[at] ^= 1;
        assert_ne!(NameClaim::decode(&changed), Ok(claim.clone()), "byte {at}");
    }
}

#[test]
fn names_must_be_plain_and_short() {
    for bad in ["", " x", "x ", "a\nb", "a\u{7}b", &"x".repeat(MAX_NAME + 1)] {
        assert_eq!(
            NameClaim::sign(&key(1), bad),
            Err(NameError::InvalidName),
            "{bad:?}"
        );
    }
    assert!(NameClaim::sign(&key(1), &"ü".repeat(MAX_NAME / 2)).is_ok());
}

#[test]
fn suggestions_are_bounded_replaced_and_may_be_ambiguous() {
    let mut list = Suggestions::new(2);
    let (a, b, c) = (key(1), key(2), key(3));
    assert!(list.add(&NameClaim::sign(&a, "shop").unwrap()));
    assert!(list.add(&NameClaim::sign(&b, "shop").unwrap()));
    // Full of other identities; a known identity may still change its name.
    assert!(!list.add(&NameClaim::sign(&c, "other").unwrap()));
    assert!(list.add(&NameClaim::sign(&a, "bakery").unwrap()));
    assert_eq!(list.name_of(&a.peer_id().unwrap()), Some("bakery"));
    assert_eq!(list.find("shop"), vec![b.peer_id().unwrap()]);
    assert!(list.find("none").is_empty());
    assert!(list.add(&NameClaim::sign(&a, "shop").unwrap()));
    assert_eq!(list.find("shop").len(), 2);
    // A forged claim never enters.
    let mut forged = NameClaim::sign(&a, "x").unwrap();
    forged.name = "y".into();
    assert!(!list.add(&forged));
}

fn ask(server_claim: Option<NameClaim>) -> Result<Option<NameClaim>, NameError> {
    let mut asker = Node::new(key(1), Config::default()).unwrap();
    let mut server = Node::new(key(2), Config::default()).unwrap();
    join(&mut asker, &mut server);
    let mut names = NameServer::new(server_claim);
    names.poll(&mut server, &[]);
    let mut query = NameQuery::open(&mut asker, server.peer_id()).unwrap();
    for _ in 0..2_000 {
        asker.poll(Duration::from_millis(2));
        let events = server.poll(Duration::from_millis(2));
        names.poll(&mut server, &events);
        match query.poll(&mut asker) {
            Ok(None) => {}
            other => return other,
        }
    }
    Ok(None)
}

#[test]
fn a_peer_answers_with_its_signed_claim() {
    let claim = NameClaim::sign(&key(2), "Tom").unwrap();
    assert_eq!(ask(Some(claim.clone())), Ok(Some(claim)));
}

#[test]
fn a_peer_cannot_name_somebody_else_and_a_silent_peer_says_nothing() {
    let other = NameClaim::sign(&key(3), "Not me").unwrap();
    assert_eq!(ask(Some(other)), Err(NameError::BadSignature));
    assert!(!matches!(ask(None), Ok(Some(_))));
}

#[test]
fn the_short_form_has_eight_characters_and_parses_back() {
    let address =
        Address::from_peer_id(&IdentityKey::from_seed(&[4; 32]).unwrap().peer_id().unwrap());
    let key = short_key(&address);
    let text = String::from_utf8(address.encode().to_vec()).unwrap();
    assert_eq!(key, format!("{}{}", &text[..3], &text[51..]));
    let shown = short_name(Some("Ali"), &address);
    assert_eq!(shown, format!("Ali@{key}.indie"));
    assert_eq!(parse_short(&shown), Some(("Ali".to_owned(), key.clone())));
    assert_eq!(parse_short(&shown.to_uppercase()).map(|p| p.1), Some(key));
    for bad in [
        "",
        "@abcdefgh.indie",
        "ali@abcdefg.indie",
        "ali@abcdefgh1.indie",
        "ali@abcdefgh",
        "ali@abcdefg1.indie",
        "ali abcdefgh.indie",
    ] {
        assert_eq!(parse_short(bad), None, "{bad}");
    }
}
