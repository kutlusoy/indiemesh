use crate::{Error, TryCryptoRng};
use im_core::identity::{IdentityKey, PeerId};
use ml_dsa::{
    EncodedSignature, EncodedVerifyingKey, Keypair, MlDsa44, Signature, SigningKey, VerifyingKey,
};
use sha2::{Digest, Sha384};
use zeroize::Zeroizing;

pub const ED_PUBLIC_LEN: usize = 32;
pub const ML_PUBLIC_LEN: usize = 1312;
pub const PUBLIC_LEN: usize = ED_PUBLIC_LEN + ML_PUBLIC_LEN;
pub const ED_SIGNATURE_LEN: usize = 64;
pub const ML_SIGNATURE_LEN: usize = 2420;
pub const SIGNATURE_LEN: usize = ED_SIGNATURE_LEN + ML_SIGNATURE_LEN;
pub const ID_LEN: usize = 52;
pub const TRANSCRIPT_HASH_LEN: usize = 48;
const ID_PREFIX: [u8; 4] = [b'I', b'P', 1, 1];
const ID_DOMAIN: &[u8] = b"IndieMesh/IM-0013/v1/identity:";
const PROOF_DOMAIN: &[u8] = b"IndieMesh/IM-0013/v1/identity-proof:";
pub const PROOF_LEN: usize = PROOF_DOMAIN.len() + 1 + 2 * ID_LEN + TRANSCRIPT_HASH_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct HybridPeerId([u8; ID_LEN]);

impl HybridPeerId {
    pub fn decode(bytes: &[u8]) -> Result<Self, Error> {
        let bytes: [u8; ID_LEN] = bytes.try_into().map_err(|_| Error::InvalidLength)?;
        if bytes[..4] != ID_PREFIX {
            return Err(Error::InvalidIdentity);
        }
        Ok(Self(bytes))
    }

    pub fn as_bytes(&self) -> &[u8; ID_LEN] {
        &self.0
    }

    fn from_public(bytes: &[u8; PUBLIC_LEN]) -> Self {
        let mut hash = Sha384::new();
        hash.update(ID_DOMAIN);
        hash.update(bytes);
        let mut output = [0; ID_LEN];
        output[..4].copy_from_slice(&ID_PREFIX);
        output[4..].copy_from_slice(&hash.finalize());
        Self(output)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Role {
    Initiator,
    Responder,
}

pub struct ProofContext {
    role: Role,
    initiator: HybridPeerId,
    responder: HybridPeerId,
    transcript_hash: [u8; TRANSCRIPT_HASH_LEN],
}

impl ProofContext {
    pub fn new(
        role: Role,
        initiator: HybridPeerId,
        responder: HybridPeerId,
        transcript_hash: [u8; TRANSCRIPT_HASH_LEN],
    ) -> Result<Self, Error> {
        if initiator == responder {
            return Err(Error::InvalidContext);
        }
        Ok(Self {
            role,
            initiator,
            responder,
            transcript_hash,
        })
    }

    pub fn expected_signer(&self) -> HybridPeerId {
        match self.role {
            Role::Initiator => self.initiator,
            Role::Responder => self.responder,
        }
    }

    pub fn encode(&self) -> [u8; PROOF_LEN] {
        let mut out = [0; PROOF_LEN];
        let offset = PROOF_DOMAIN.len();
        out[..offset].copy_from_slice(PROOF_DOMAIN);
        out[offset] = match self.role {
            Role::Initiator => 0,
            Role::Responder => 1,
        };
        out[offset + 1..offset + 1 + ID_LEN].copy_from_slice(self.initiator.as_bytes());
        out[offset + 1 + ID_LEN..offset + 1 + 2 * ID_LEN]
            .copy_from_slice(self.responder.as_bytes());
        out[offset + 1 + 2 * ID_LEN..].copy_from_slice(&self.transcript_hash);
        out
    }
}

pub struct HybridPublicKey {
    bytes: [u8; PUBLIC_LEN],
    ed: PeerId,
}

impl HybridPublicKey {
    pub fn decode(input: &[u8]) -> Result<Self, Error> {
        let bytes: [u8; PUBLIC_LEN] = input.try_into().map_err(|_| Error::InvalidLength)?;
        let ed = PeerId::from_public_key(bytes[..ED_PUBLIC_LEN].try_into().unwrap())
            .map_err(|_| Error::InvalidIdentity)?;
        Ok(Self { bytes, ed })
    }

    pub fn as_bytes(&self) -> &[u8; PUBLIC_LEN] {
        &self.bytes
    }

    pub fn peer_id(&self) -> HybridPeerId {
        HybridPeerId::from_public(&self.bytes)
    }

    pub fn verify(&self, context: &ProofContext, signature: &[u8]) -> Result<(), Error> {
        if signature.len() != SIGNATURE_LEN {
            return Err(Error::InvalidLength);
        }
        if self.peer_id() != context.expected_signer() {
            return Err(Error::InvalidIdentity);
        }
        self.verify_message(&context.encode(), signature)
    }

    pub(crate) fn verify_message(&self, message: &[u8], signature: &[u8]) -> Result<(), Error> {
        if signature.len() != SIGNATURE_LEN {
            return Err(Error::InvalidLength);
        }
        let ed_signature = signature[..ED_SIGNATURE_LEN].try_into().unwrap();
        self.ed
            .verify(message, ed_signature)
            .map_err(|_| Error::InvalidSignature)?;
        let encoded = EncodedSignature::<MlDsa44>::try_from(&signature[ED_SIGNATURE_LEN..])
            .map_err(|_| Error::InvalidLength)?;
        let signature = Signature::<MlDsa44>::decode(&encoded).ok_or(Error::InvalidSignature)?;
        let encoded_key = EncodedVerifyingKey::<MlDsa44>::try_from(&self.bytes[ED_PUBLIC_LEN..])
            .map_err(|_| Error::InvalidLength)?;
        let key = VerifyingKey::<MlDsa44>::decode(&encoded_key);
        if !key.verify_with_context(message, b"", &signature) {
            return Err(Error::InvalidSignature);
        }
        Ok(())
    }
}

/// Independent seed pair for protected persistent storage.
pub struct IdentitySeeds(Zeroizing<[u8; 64]>);

impl IdentitySeeds {
    pub fn generate<R: TryCryptoRng + ?Sized>(rng: &mut R) -> Result<Self, Error> {
        let mut seeds = Zeroizing::new([0; 64]);
        rng.try_fill_bytes(&mut seeds[..32])
            .map_err(|_| Error::Entropy)?;
        rng.try_fill_bytes(&mut seeds[32..])
            .map_err(|_| Error::Entropy)?;
        if seeds[..32] == seeds[32..] {
            return Err(Error::InvalidIdentity);
        }
        Ok(Self(seeds))
    }

    pub fn import(input: &[u8]) -> Result<Self, Error> {
        let seeds = Zeroizing::new(<[u8; 64]>::try_from(input).map_err(|_| Error::InvalidLength)?);
        if seeds[..32] == seeds[32..] {
            return Err(Error::InvalidIdentity);
        }
        Ok(Self(seeds))
    }

    /// The caller must protect the seed pair and erase temporary copies.
    pub fn as_bytes(&self) -> &[u8; 64] {
        &self.0
    }

    pub fn identity(&self) -> Result<HybridIdentity, Error> {
        HybridIdentity::from_seeds(
            self.0[..32].try_into().unwrap(),
            self.0[32..].try_into().unwrap(),
        )
    }
}

pub struct HybridIdentity {
    ed: IdentityKey,
    pq: SigningKey<MlDsa44>,
    public: HybridPublicKey,
}

impl HybridIdentity {
    /// Import independent seeds obtained from a trusted CSPRNG. The caller clears its seed copies.
    pub fn from_seeds(ed_seed: &[u8; 32], pq_seed: &[u8; 32]) -> Result<Self, Error> {
        if ed_seed == pq_seed {
            return Err(Error::InvalidIdentity);
        }
        let ed = IdentityKey::from_seed(ed_seed).map_err(|_| Error::InvalidIdentity)?;
        let pq_seed = Zeroizing::new(ml_dsa::Seed::from(*pq_seed));
        let pq = SigningKey::<MlDsa44>::from_seed(&pq_seed);
        let mut bytes = [0; PUBLIC_LEN];
        bytes[..ED_PUBLIC_LEN].copy_from_slice(
            &ed.peer_id()
                .map_err(|_| Error::InvalidIdentity)?
                .public_key(),
        );
        bytes[ED_PUBLIC_LEN..].copy_from_slice(&pq.verifying_key().encode());
        let public = HybridPublicKey::decode(&bytes)?;
        Ok(Self { ed, pq, public })
    }

    pub fn public_key(&self) -> &HybridPublicKey {
        &self.public
    }

    pub fn sign<R: TryCryptoRng + ?Sized>(
        &self,
        context: &ProofContext,
        rng: &mut R,
    ) -> Result<[u8; SIGNATURE_LEN], Error> {
        if self.public.peer_id() != context.expected_signer() {
            return Err(Error::InvalidIdentity);
        }
        self.sign_message(&context.encode(), rng)
    }

    pub(crate) fn sign_message<R: TryCryptoRng + ?Sized>(
        &self,
        message: &[u8],
        rng: &mut R,
    ) -> Result<[u8; SIGNATURE_LEN], Error> {
        let pq = self
            .pq
            .expanded_key()
            .sign_randomized(message, b"", rng)
            .map_err(|_| Error::Signing)?;
        let mut signature = [0; SIGNATURE_LEN];
        signature[..ED_SIGNATURE_LEN].copy_from_slice(&self.ed.sign(message));
        signature[ED_SIGNATURE_LEN..].copy_from_slice(&pq.encode());
        Ok(signature)
    }
}
