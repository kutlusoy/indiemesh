#![cfg(feature = "conservative")]

use getrandom::SysRng;
use im_pq::{conservative::*, identity, Error};

fn seeds(offset: u8) -> [u8; SEEDS_LEN] {
    core::array::from_fn(|i| offset.wrapping_add(i as u8))
}

#[test]
fn full_proof_requires_every_signature_and_binds_identity() {
    let a = ConservativeIdentity::from_seeds(&seeds(1)).unwrap();
    let b = ConservativeIdentity::from_seeds(&seeds(2)).unwrap();
    let ap = a.public_key().peer_id();
    let bp = b.public_key().peer_id();
    let ctx = ProofContext::new(identity::Role::Initiator, ap, bp, [5; 48]).unwrap();
    let proof = a.sign(&ctx, &mut SysRng).unwrap();
    assert_eq!(a.public_key().verify(&ctx, &proof), Ok(()));
    for position in [
        0,
        identity::ED_SIGNATURE_LEN,
        identity::SIGNATURE_LEN,
        SIGNATURE_LEN - 1,
    ] {
        let mut bad = proof;
        bad[position] ^= 1;
        assert_eq!(
            a.public_key().verify(&ctx, &bad),
            Err(Error::InvalidSignature)
        );
    }
    assert_eq!(
        a.public_key()
            .verify(&ctx, &proof[..identity::SIGNATURE_LEN]),
        Err(Error::InvalidLength)
    );
    let changed = ProofContext::new(identity::Role::Initiator, ap, bp, [6; 48]).unwrap();
    assert_eq!(
        a.public_key().verify(&changed, &proof),
        Err(Error::InvalidSignature)
    );
    let reversed = ProofContext::new(identity::Role::Responder, bp, ap, [5; 48]).unwrap();
    assert_eq!(
        a.public_key().verify(&reversed, &proof),
        Err(Error::InvalidSignature)
    );
    let wrong = ProofContext::new(identity::Role::Responder, ap, bp, [5; 48]).unwrap();
    assert_eq!(
        a.public_key().verify(&wrong, &proof),
        Err(Error::InvalidIdentity)
    );
    let mut bundle = *a.public_key().as_bytes();
    bundle[PUBLIC_LEN - 1] ^= 1;
    let changed_key = ConservativePublicKey::decode(&bundle).unwrap();
    assert_ne!(changed_key.peer_id(), ap);
    assert_eq!(
        changed_key.verify(&ctx, &proof),
        Err(Error::InvalidIdentity)
    );
}

#[test]
fn restore_and_suite_separation() {
    let seed = seeds(7);
    let restored = IdentitySeeds::import(&seed).unwrap().identity().unwrap();
    let a = ConservativeIdentity::from_seeds(&seed).unwrap();
    assert_eq!(a.public_key().as_bytes(), restored.public_key().as_bytes());
    assert_eq!(
        ConservativePeerId::decode(a.public_key().peer_id().as_bytes()),
        Ok(a.public_key().peer_id())
    );
    assert!(identity::HybridPeerId::decode(a.public_key().peer_id().as_bytes()).is_err());
    let old = identity::HybridPublicKey::decode(&a.public_key().as_bytes()[..identity::PUBLIC_LEN])
        .unwrap();
    assert!(ConservativePeerId::decode(old.peer_id().as_bytes()).is_err());
    assert!(ConservativePublicKey::decode(old.as_bytes()).is_err());
    assert!(IdentitySeeds::import(&[0; SEEDS_LEN]).is_err());
    assert!(IdentitySeeds::import(&seed[..SEEDS_LEN - 1]).is_err());
    assert!(ProofContext::new(
        identity::Role::Initiator,
        a.public_key().peer_id(),
        a.public_key().peer_id(),
        [0; 48]
    )
    .is_err());
}

struct FailAfter(usize);
impl rand_core::TryRng for FailAfter {
    type Error = std::io::Error;

    fn try_next_u32(&mut self) -> Result<u32, Self::Error> {
        let mut bytes = [0; 4];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn try_next_u64(&mut self) -> Result<u64, Self::Error> {
        let mut bytes = [0; 8];
        self.try_fill_bytes(&mut bytes)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), Self::Error> {
        if out.len() > self.0 {
            return Err(std::io::Error::other("test entropy failure"));
        }
        self.0 -= out.len();
        out.fill(0x55);
        Ok(())
    }
}
impl rand_core::TryCryptoRng for FailAfter {}

#[test]
fn entropy_failure_cannot_select_a_partial_proof() {
    assert!(matches!(
        IdentitySeeds::generate(&mut FailAfter(0)),
        Err(Error::Entropy)
    ));
    let a = ConservativeIdentity::from_seeds(&seeds(1)).unwrap();
    let b = ConservativeIdentity::from_seeds(&seeds(2)).unwrap();
    let ctx = ProofContext::new(
        identity::Role::Initiator,
        a.public_key().peer_id(),
        b.public_key().peer_id(),
        [5; 48],
    )
    .unwrap();
    assert_eq!(a.sign(&ctx, &mut FailAfter(0)), Err(Error::Entropy));
    assert_eq!(a.sign(&ctx, &mut FailAfter(16)), Err(Error::Signing));
}
