//! Unauthenticated shares only. A complete authenticated handshake and KDF are required.
use crate::{Error, TryCryptoRng};
use ml_kem::{
    ml_kem_768::{Ciphertext, DecapsulationKey, EncapsulationKey},
    Decapsulate, KeyExport,
};
use x25519_dalek::{PublicKey, StaticSecret};
use zeroize::{Zeroize, Zeroizing};

pub const KEM_PUBLIC_LEN: usize = 1184;
pub const KEM_CIPHERTEXT_LEN: usize = 1088;
pub const X25519_LEN: usize = 32;
pub const OFFER_LEN: usize = KEM_PUBLIC_LEN + X25519_LEN;
pub const RESPONSE_LEN: usize = KEM_CIPHERTEXT_LEN + X25519_LEN;
pub const SECRET_LEN: usize = 64;

pub struct SharedSecret(Zeroizing<[u8; SECRET_LEN]>);

impl SharedSecret {
    /// Input to a reviewed transcript-bound KDF, never a transport key.
    pub fn as_bytes(&self) -> &[u8; SECRET_LEN] {
        &self.0
    }
}

pub struct Initiator {
    kem: DecapsulationKey,
    x: StaticSecret,
}

fn x_secret<R: TryCryptoRng + ?Sized>(rng: &mut R) -> Result<StaticSecret, Error> {
    let mut secret = Zeroizing::new([0; X25519_LEN]);
    rng.try_fill_bytes(&mut secret[..])
        .map_err(|_| Error::Entropy)?;
    Ok(StaticSecret::from(*secret))
}

fn x_shared(secret: &StaticSecret, public: &[u8]) -> Result<x25519_dalek::SharedSecret, Error> {
    let public =
        PublicKey::from(<[u8; X25519_LEN]>::try_from(public).map_err(|_| Error::InvalidLength)?);
    let shared = secret.diffie_hellman(&public);
    if !shared.was_contributory() {
        return Err(Error::InvalidKey);
    }
    Ok(shared)
}

fn combine(kem: &[u8], x: &x25519_dalek::SharedSecret) -> SharedSecret {
    let mut out = Zeroizing::new([0u8; SECRET_LEN]);
    out[..32].copy_from_slice(kem);
    out[32..].copy_from_slice(x.as_bytes());
    SharedSecret(out)
}

impl Initiator {
    pub fn start<R: TryCryptoRng + ?Sized>(rng: &mut R) -> Result<(Self, [u8; OFFER_LEN]), Error> {
        let mut seed = Zeroizing::new(ml_kem::Seed::default());
        rng.try_fill_bytes(&mut seed[..])
            .map_err(|_| Error::Entropy)?;
        let kem = DecapsulationKey::from_seed(*seed);
        let x = x_secret(rng)?;
        let mut offer = [0; OFFER_LEN];
        offer[..KEM_PUBLIC_LEN].copy_from_slice(&kem.encapsulation_key().to_bytes());
        offer[KEM_PUBLIC_LEN..].copy_from_slice(PublicKey::from(&x).as_bytes());
        Ok((Self { kem, x }, offer))
    }

    pub fn finish(self, response: &[u8]) -> Result<SharedSecret, Error> {
        if response.len() != RESPONSE_LEN {
            return Err(Error::InvalidLength);
        }
        let x = x_shared(&self.x, &response[KEM_CIPHERTEXT_LEN..])?;
        let ciphertext = Ciphertext::try_from(&response[..KEM_CIPHERTEXT_LEN])
            .map_err(|_| Error::InvalidLength)?;
        let mut kem = self.kem.decapsulate(&ciphertext);
        let shared = combine(&kem, &x);
        kem.zeroize();
        Ok(shared)
    }
}

pub fn respond<R: TryCryptoRng + ?Sized>(
    offer: &[u8],
    rng: &mut R,
) -> Result<([u8; RESPONSE_LEN], SharedSecret), Error> {
    if offer.len() != OFFER_LEN {
        return Err(Error::InvalidLength);
    }
    let encoded = ml_kem::Key::<EncapsulationKey>::try_from(&offer[..KEM_PUBLIC_LEN])
        .map_err(|_| Error::InvalidLength)?;
    let kem = EncapsulationKey::new(&encoded).map_err(|_| Error::InvalidKey)?;
    let x = x_secret(rng)?;
    let shared_x = x_shared(&x, &offer[KEM_PUBLIC_LEN..])?;
    // FIPS 203 internal encapsulation requires 32 fresh uniform random octets.
    let mut randomness = Zeroizing::new(ml_kem::B32::default());
    rng.try_fill_bytes(&mut randomness[..])
        .map_err(|_| Error::Entropy)?;
    let (ciphertext, mut shared_kem) = kem.encapsulate_deterministic(&randomness);
    let shared = combine(&shared_kem, &shared_x);
    shared_kem.zeroize();
    let mut response = [0; RESPONSE_LEN];
    response[..KEM_CIPHERTEXT_LEN].copy_from_slice(&ciphertext);
    response[KEM_CIPHERTEXT_LEN..].copy_from_slice(PublicKey::from(&x).as_bytes());
    Ok((response, shared))
}
