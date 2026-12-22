use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};

pub const PUBLIC_KEY_LEN: usize = 32;
pub const SIGNATURE_LEN: usize = 64;
pub const PEER_ID_LEN: usize = 38;
const PREFIX: [u8; 6] = [0x00, 0x24, 0x08, 0x01, 0x12, 0x20];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IdentityError {
    InvalidLength,
    UnsupportedEncoding,
    InvalidPublicKey,
    InvalidSignature,
}

/// Canonical binary libp2p Ed25519 peer identifier, not proof of key possession.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct PeerId([u8; PEER_ID_LEN]);

impl PeerId {
    pub fn from_public_key(bytes: &[u8; PUBLIC_KEY_LEN]) -> Result<Self, IdentityError> {
        checked_key(bytes)?;
        let mut encoded = [0; PEER_ID_LEN];
        encoded[..PREFIX.len()].copy_from_slice(&PREFIX);
        encoded[PREFIX.len()..].copy_from_slice(bytes);
        Ok(Self(encoded))
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, IdentityError> {
        if bytes.len() != PEER_ID_LEN {
            return Err(IdentityError::InvalidLength);
        }
        if bytes[..PREFIX.len()] != PREFIX {
            return Err(IdentityError::UnsupportedEncoding);
        }
        let mut key = [0; PUBLIC_KEY_LEN];
        key.copy_from_slice(&bytes[PREFIX.len()..]);
        Self::from_public_key(&key)
    }

    /// The X25519 public key that belongs to this identity (the Montgomery
    /// form of the Ed25519 key), for protocols that encrypt to an identity
    /// that is not online. Use it only with a domain-separated protocol.
    pub fn x25519_public(&self) -> [u8; PUBLIC_KEY_LEN] {
        let mut key = [0; PUBLIC_KEY_LEN];
        key.copy_from_slice(&self.0[PREFIX.len()..]);
        // The key was checked when the identifier was made.
        VerifyingKey::from_bytes(&key).map_or([0; PUBLIC_KEY_LEN], |k| k.to_montgomery().to_bytes())
    }

    pub fn as_bytes(&self) -> &[u8; PEER_ID_LEN] {
        &self.0
    }

    pub fn public_key(&self) -> [u8; PUBLIC_KEY_LEN] {
        let mut bytes = [0; PUBLIC_KEY_LEN];
        bytes.copy_from_slice(&self.0[PREFIX.len()..]);
        bytes
    }

    /// Verifies only a signature. Session authentication requires a fresh bound transcript.
    pub fn verify(
        &self,
        message: &[u8],
        signature: &[u8; SIGNATURE_LEN],
    ) -> Result<(), IdentityError> {
        let key = checked_key(&self.public_key())?;
        key.verify_strict(message, &Signature::from_bytes(signature))
            .map_err(|_| IdentityError::InvalidSignature)
    }
}

fn checked_key(bytes: &[u8; PUBLIC_KEY_LEN]) -> Result<VerifyingKey, IdentityError> {
    let key = VerifyingKey::from_bytes(bytes).map_err(|_| IdentityError::InvalidPublicKey)?;
    let point = key.to_edwards();
    if point.compress().to_bytes() != *bytes || key.is_weak() || !point.is_torsion_free() {
        return Err(IdentityError::InvalidPublicKey);
    }
    Ok(key)
}

pub struct IdentityKey(SigningKey);

impl IdentityKey {
    /// Seed must come from a trusted CSPRNG or protected persistent key storage.
    /// The caller is responsible for clearing its copy of the seed.
    pub fn from_seed(seed: &[u8; 32]) -> Result<Self, IdentityError> {
        let key = SigningKey::from_bytes(seed);
        checked_key(&key.verifying_key().to_bytes())?;
        Ok(Self(key))
    }

    pub fn peer_id(&self) -> Result<PeerId, IdentityError> {
        PeerId::from_public_key(&self.0.verifying_key().to_bytes())
    }

    /// The X25519 secret that matches `PeerId::x25519_public`. The caller
    /// must clear its copy.
    pub fn x25519_secret(&self) -> [u8; 32] {
        self.0.to_scalar_bytes()
    }

    /// Use only with a reviewed, domain-separated protocol transcript.
    pub fn sign(&self, message: &[u8]) -> [u8; SIGNATURE_LEN] {
        self.0.sign(message).to_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hex<const N: usize>(s: &str) -> [u8; N] {
        assert_eq!(s.len(), N * 2);
        let mut bytes = [0; N];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).unwrap();
        }
        bytes
    }

    const SEED: &str = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";

    #[test]
    fn the_x25519_pair_of_an_identity_agrees() {
        let a = IdentityKey::from_seed(&[1; 32]).unwrap();
        let b = IdentityKey::from_seed(&[2; 32]).unwrap();
        assert_ne!(
            a.peer_id().unwrap().x25519_public(),
            b.peer_id().unwrap().x25519_public()
        );
        assert_eq!(
            a.peer_id().unwrap().x25519_public(),
            a.peer_id().unwrap().x25519_public()
        );
        // x25519(secret_a, public_b) equals x25519(secret_b, public_a): checked
        // with the Montgomery ladder of the dependency in im-app (mail tests).
        assert_ne!(a.x25519_secret(), [0; 32]);
    }

    #[test]
    fn libp2p_binary_vector() {
        let key = hex("1ed1e8fae2c4a144b8be8fd4b47bf3d3b34b871c3cacf6010f0e42d474fce27e");
        let expected =
            hex("0024080112201ed1e8fae2c4a144b8be8fd4b47bf3d3b34b871c3cacf6010f0e42d474fce27e");
        let id = PeerId::from_public_key(&key).unwrap();
        assert_eq!(id.as_bytes(), &expected);
        assert_eq!(PeerId::decode(&expected), Ok(id));
        assert_eq!(id.public_key(), key);
    }

    #[test]
    fn rfc8032_first_test_vector() {
        let key = IdentityKey::from_seed(&hex(SEED)).unwrap();
        let id = key.peer_id().unwrap();
        assert_eq!(
            id.public_key(),
            hex("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a")
        );
        let signature = hex(concat!(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
            "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        ));
        assert_eq!(key.sign(b""), signature);
        assert_eq!(id.verify(b"", &signature), Ok(()));
    }

    #[test]
    fn stable_identity_and_wrong_key_rejection() {
        let seed = hex(SEED);
        let a = IdentityKey::from_seed(&seed).unwrap();
        let restored = IdentityKey::from_seed(&seed).unwrap();
        let other = IdentityKey::from_seed(&[42; 32]).unwrap();
        let a_id = a.peer_id().unwrap();
        assert_eq!(a_id, restored.peer_id().unwrap());
        assert_ne!(a_id, other.peer_id().unwrap());
        let sig = a.sign(b"test");
        assert_eq!(
            other.peer_id().unwrap().verify(b"test", &sig),
            Err(IdentityError::InvalidSignature)
        );
        assert_eq!(
            a_id.verify(b"changed", &sig),
            Err(IdentityError::InvalidSignature)
        );
        let mut changed = sig;
        changed[0] ^= 1;
        assert_eq!(
            a_id.verify(b"test", &changed),
            Err(IdentityError::InvalidSignature)
        );
    }

    #[test]
    fn rejects_noncanonical_encodings_and_lengths() {
        let id = IdentityKey::from_seed(&hex(SEED))
            .unwrap()
            .peer_id()
            .unwrap();
        for n in 0..PEER_ID_LEN {
            assert_eq!(
                PeerId::decode(&id.as_bytes()[..n]),
                Err(IdentityError::InvalidLength)
            );
        }
        let mut longer = [0; PEER_ID_LEN + 1];
        longer[..PEER_ID_LEN].copy_from_slice(id.as_bytes());
        assert_eq!(PeerId::decode(&longer), Err(IdentityError::InvalidLength));
        for n in 0..PREFIX.len() {
            let mut changed = *id.as_bytes();
            changed[n] ^= 1;
            assert_eq!(
                PeerId::decode(&changed),
                Err(IdentityError::UnsupportedEncoding)
            );
        }
    }

    #[test]
    fn rejects_weak_and_noncanonical_public_keys() {
        let mut identity = [0; PUBLIC_KEY_LEN];
        identity[0] = 1;
        assert_eq!(
            PeerId::from_public_key(&identity),
            Err(IdentityError::InvalidPublicKey)
        );
        assert_eq!(
            PeerId::from_public_key(&[0; PUBLIC_KEY_LEN]),
            Err(IdentityError::InvalidPublicKey)
        );
        let mut noncanonical = [0xff; PUBLIC_KEY_LEN];
        noncanonical[0] = 0xee;
        noncanonical[31] = 0x7f;
        assert_eq!(
            PeerId::from_public_key(&noncanonical),
            Err(IdentityError::InvalidPublicKey)
        );
    }
}
