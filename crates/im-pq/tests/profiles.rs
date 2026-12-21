use getrandom::SysRng;
use im_pq::{agreement, identity::*, Error};
use rand_core::{TryCryptoRng, TryRng};

fn id(a: u8, b: u8) -> HybridIdentity {
    HybridIdentity::from_seeds(&[a; 32], &[b; 32]).unwrap()
}

fn hex<const N: usize>(s: &str) -> [u8; N] {
    assert_eq!(s.len(), N * 2);
    core::array::from_fn(|i| u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap())
}

#[test]
fn independent_openssl_peer_id_vector_and_restore() {
    let a = id(1, 2);
    let expected = hex("495001015c815f4cb4b21d4da371c35028bfea75c04e583c153789af58b7d730ea7f634acbab8ef190d73b005191b928da46d8a0");
    assert_eq!(a.public_key().peer_id().as_bytes(), &expected);
    let restored = IdentitySeeds::import(&[&[1; 32][..], &[2; 32][..]].concat())
        .unwrap()
        .identity()
        .unwrap();
    assert_eq!(a.public_key().as_bytes(), restored.public_key().as_bytes());
    assert_eq!(
        HybridPeerId::decode(&expected),
        Ok(a.public_key().peer_id())
    );
    assert!(matches!(
        HybridIdentity::from_seeds(&[1; 32], &[1; 32]),
        Err(Error::InvalidIdentity)
    ));
    assert!(HybridPeerId::decode(&[0; 38]).is_err());
    let mut invalid = expected;
    invalid[3] = 2;
    assert_eq!(HybridPeerId::decode(&invalid), Err(Error::InvalidIdentity));
}

#[test]
fn both_signatures_are_mandatory_and_roles_bound() {
    let a = id(1, 2);
    let b = id(3, 4);
    let ap = a.public_key().peer_id();
    let bp = b.public_key().peer_id();
    let ctx = ProofContext::new(Role::Initiator, ap, bp, [5; 48]).unwrap();
    let signature = a.sign(&ctx, &mut SysRng).unwrap();
    assert_eq!(a.public_key().verify(&ctx, &signature), Ok(()));
    assert_ne!(a.sign(&ctx, &mut SysRng).unwrap(), signature);
    for position in [0, 63, 64, SIGNATURE_LEN - 1] {
        let mut bad = signature;
        bad[position] ^= 1;
        assert_eq!(
            a.public_key().verify(&ctx, &bad),
            Err(Error::InvalidSignature)
        );
    }
    assert_eq!(
        a.public_key().verify(&ctx, &signature[..64]),
        Err(Error::InvalidLength)
    );
    let altered = ProofContext::new(Role::Initiator, ap, bp, [6; 48]).unwrap();
    assert_eq!(
        a.public_key().verify(&altered, &signature),
        Err(Error::InvalidSignature)
    );
    let swapped = ProofContext::new(Role::Responder, ap, bp, [5; 48]).unwrap();
    assert_eq!(
        a.public_key().verify(&swapped, &signature),
        Err(Error::InvalidIdentity)
    );
    assert_eq!(a.sign(&swapped, &mut SysRng), Err(Error::InvalidIdentity));
    let responder = b.sign(&swapped, &mut SysRng).unwrap();
    assert_eq!(b.public_key().verify(&swapped, &responder), Ok(()));
    let reversed = ProofContext::new(Role::Responder, bp, ap, [5; 48]).unwrap();
    assert_eq!(
        a.public_key().verify(&reversed, &signature),
        Err(Error::InvalidSignature)
    );
    assert!(ProofContext::new(Role::Initiator, ap, ap, [5; 48]).is_err());
}

#[test]
fn either_public_key_substitution_changes_identity() {
    let a = id(1, 2);
    let b = id(3, 4);
    let ap = a.public_key().peer_id();
    let ctx = ProofContext::new(Role::Initiator, ap, b.public_key().peer_id(), [5; 48]).unwrap();
    let sig = a.sign(&ctx, &mut SysRng).unwrap();
    for changed in [id(1, 4), id(3, 2)] {
        assert_ne!(ap, changed.public_key().peer_id());
        assert_eq!(
            changed.public_key().verify(&ctx, &sig),
            Err(Error::InvalidIdentity)
        );
    }
    let mut bytes = *a.public_key().as_bytes();
    bytes[..32].fill(0);
    assert!(HybridPublicKey::decode(&bytes).is_err());
    assert!(HybridPublicKey::decode(&bytes[..PUBLIC_LEN - 1]).is_err());
}

#[test]
fn hybrid_agreement_and_fresh_shares() {
    let (a, offer) = agreement::Initiator::start(&mut SysRng).unwrap();
    let (response, b) = agreement::respond(&offer, &mut SysRng).unwrap();
    let a = a.finish(&response).unwrap();
    assert_eq!(a.as_bytes(), b.as_bytes());
    let (a2, offer2) = agreement::Initiator::start(&mut SysRng).unwrap();
    let (response2, b2) = agreement::respond(&offer2, &mut SysRng).unwrap();
    assert_ne!(offer, offer2);
    assert_ne!(response, response2);
    assert_eq!(a2.finish(&response2).unwrap().as_bytes(), b2.as_bytes());
    assert_ne!(a.as_bytes(), b2.as_bytes());
}

#[test]
fn invalid_shares_and_all_zero_x25519_are_rejected() {
    let (a, mut offer) = agreement::Initiator::start(&mut SysRng).unwrap();
    assert!(matches!(
        agreement::respond(&offer[..offer.len() - 1], &mut SysRng),
        Err(Error::InvalidLength)
    ));
    let (mut response, _) = agreement::respond(&offer, &mut SysRng).unwrap();
    offer[agreement::KEM_PUBLIC_LEN..].fill(0);
    assert!(matches!(
        agreement::respond(&offer, &mut SysRng),
        Err(Error::InvalidKey)
    ));
    response[agreement::KEM_CIPHERTEXT_LEN..].fill(0);
    assert!(matches!(a.finish(&response), Err(Error::InvalidKey)));
    let (_, mut offer) = agreement::Initiator::start(&mut SysRng).unwrap();
    offer[..agreement::KEM_PUBLIC_LEN].fill(0xff);
    assert!(matches!(
        agreement::respond(&offer, &mut SysRng),
        Err(Error::InvalidKey)
    ));
    let (a, offer) = agreement::Initiator::start(&mut SysRng).unwrap();
    let (response, _) = agreement::respond(&offer, &mut SysRng).unwrap();
    assert!(matches!(
        a.finish(&response[..response.len() - 1]),
        Err(Error::InvalidLength)
    ));
}

#[test]
fn kem_implicit_rejection_needs_key_confirmation() {
    let (a, offer) = agreement::Initiator::start(&mut SysRng).unwrap();
    let (mut response, b) = agreement::respond(&offer, &mut SysRng).unwrap();
    response[0] ^= 1;
    let a = a.finish(&response).unwrap();
    assert_ne!(a.as_bytes(), b.as_bytes());
    assert_eq!(&a.as_bytes()[32..], &b.as_bytes()[32..]);
}

struct Failed;
impl TryRng for Failed {
    type Error = std::io::Error;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        Err(std::io::Error::other("entropy unavailable"))
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        Err(std::io::Error::other("entropy unavailable"))
    }

    fn try_fill_bytes(&mut self, _: &mut [u8]) -> Result<(), Self::Error> {
        Err(std::io::Error::other("entropy unavailable"))
    }
}
impl TryCryptoRng for Failed {}

#[test]
fn entropy_failure_is_not_replaced_by_a_fallback() {
    assert!(matches!(
        IdentitySeeds::generate(&mut Failed),
        Err(Error::Entropy)
    ));
    assert!(matches!(
        agreement::Initiator::start(&mut Failed),
        Err(Error::Entropy)
    ));
    let (_, offer) = agreement::Initiator::start(&mut SysRng).unwrap();
    assert!(matches!(
        agreement::respond(&offer, &mut Failed),
        Err(Error::Entropy)
    ));
    let a = id(1, 2);
    let b = id(3, 4);
    let ctx = ProofContext::new(
        Role::Initiator,
        a.public_key().peer_id(),
        b.public_key().peer_id(),
        [5; 48],
    )
    .unwrap();
    assert_eq!(a.sign(&ctx, &mut Failed), Err(Error::Signing));
}
