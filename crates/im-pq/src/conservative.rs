//! Experimental authentication requiring three independent signature families.
use crate::{
    identity::{self, HybridIdentity, HybridPublicKey, Role},
    Error, TryCryptoRng,
};
use sha2::{Digest, Sha384};
use slh_dsa::{signature::Keypair, Sha2_128s, Signature, SigningKey, VerifyingKey};
use zeroize::Zeroizing;

pub const SLH_PUBLIC_LEN: usize = 32;
pub const SLH_SIGNATURE_LEN: usize = 7856;
pub const SEEDS_LEN: usize = 112;
pub const PUBLIC_LEN: usize = identity::PUBLIC_LEN + SLH_PUBLIC_LEN;
pub const SIGNATURE_LEN: usize = identity::SIGNATURE_LEN + SLH_SIGNATURE_LEN;
pub const ID_LEN: usize = identity::ID_LEN;
const ID_PREFIX: [u8; 4] = [b'I', b'P', 1, 2];
const ID_DOMAIN: &[u8] = b"IndieMesh/IM-0016/v1/identity:";
const PROOF_DOMAIN: &[u8] = b"IndieMesh/IM-0016/v1/identity-proof:";
pub const PROOF_LEN: usize = PROOF_DOMAIN.len() + 1 + 2 * ID_LEN + identity::TRANSCRIPT_HASH_LEN;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct ConservativePeerId([u8; ID_LEN]);

impl ConservativePeerId {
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

pub struct ProofContext {
    role: Role,
    initiator: ConservativePeerId,
    responder: ConservativePeerId,
    transcript_hash: [u8; identity::TRANSCRIPT_HASH_LEN],
}

impl ProofContext {
    pub fn new(
        role: Role,
        initiator: ConservativePeerId,
        responder: ConservativePeerId,
        transcript_hash: [u8; identity::TRANSCRIPT_HASH_LEN],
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

    pub fn expected_signer(&self) -> ConservativePeerId {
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

pub struct ConservativePublicKey {
    bytes: [u8; PUBLIC_LEN],
    hybrid: HybridPublicKey,
    slh: VerifyingKey<Sha2_128s>,
}

impl ConservativePublicKey {
    pub fn decode(input: &[u8]) -> Result<Self, Error> {
        let bytes: [u8; PUBLIC_LEN] = input.try_into().map_err(|_| Error::InvalidLength)?;
        let hybrid = HybridPublicKey::decode(&bytes[..identity::PUBLIC_LEN])?;
        let slh = VerifyingKey::try_from(&bytes[identity::PUBLIC_LEN..])
            .map_err(|_| Error::InvalidIdentity)?;
        Ok(Self { bytes, hybrid, slh })
    }

    pub fn as_bytes(&self) -> &[u8; PUBLIC_LEN] {
        &self.bytes
    }

    pub fn peer_id(&self) -> ConservativePeerId {
        ConservativePeerId::from_public(&self.bytes)
    }

    pub fn verify(&self, context: &ProofContext, signature: &[u8]) -> Result<(), Error> {
        if signature.len() != SIGNATURE_LEN {
            return Err(Error::InvalidLength);
        }
        if self.peer_id() != context.expected_signer() {
            return Err(Error::InvalidIdentity);
        }
        let message = context.encode();
        self.hybrid
            .verify_message(&message, &signature[..identity::SIGNATURE_LEN])?;
        let signature = Signature::<Sha2_128s>::try_from(&signature[identity::SIGNATURE_LEN..])
            .map_err(|_| Error::InvalidSignature)?;
        self.slh
            .try_verify_with_context(&message, b"", &signature)
            .map_err(|_| Error::InvalidSignature)
    }
}

/// Independent Ed25519, ML-DSA and SLH-DSA seed material.
pub struct IdentitySeeds(Zeroizing<[u8; SEEDS_LEN]>);

fn validate_seeds(seeds: &[u8; SEEDS_LEN]) -> Result<(), Error> {
    // Reject identical complete seed components and repeated 16-byte segments.
    // These checks do not establish entropy or independence.
    let (parts, _) = seeds.as_chunks::<16>();
    for (i, part) in parts.iter().enumerate() {
        if parts[..i].contains(part) {
            return Err(Error::InvalidIdentity);
        }
    }
    Ok(())
}

impl IdentitySeeds {
    pub fn generate<R: TryCryptoRng + ?Sized>(rng: &mut R) -> Result<Self, Error> {
        let mut seeds = Zeroizing::new([0; SEEDS_LEN]);
        rng.try_fill_bytes(&mut seeds[..])
            .map_err(|_| Error::Entropy)?;
        validate_seeds(&seeds)?;
        Ok(Self(seeds))
    }

    pub fn import(input: &[u8]) -> Result<Self, Error> {
        let seeds =
            Zeroizing::new(<[u8; SEEDS_LEN]>::try_from(input).map_err(|_| Error::InvalidLength)?);
        validate_seeds(&seeds)?;
        Ok(Self(seeds))
    }

    pub fn as_bytes(&self) -> &[u8; SEEDS_LEN] {
        &self.0
    }

    pub fn identity(&self) -> Result<ConservativeIdentity, Error> {
        ConservativeIdentity::from_seeds(&self.0)
    }
}

pub struct ConservativeIdentity {
    hybrid: HybridIdentity,
    slh: SigningKey<Sha2_128s>,
    public: ConservativePublicKey,
}

impl ConservativeIdentity {
    /// Import independent seeds obtained from a trusted CSPRNG. The caller clears its copies.
    pub fn from_seeds(seeds: &[u8; SEEDS_LEN]) -> Result<Self, Error> {
        validate_seeds(seeds)?;
        let hybrid = HybridIdentity::from_seeds(
            seeds[..32].try_into().unwrap(),
            seeds[32..64].try_into().unwrap(),
        )?;
        let slh = SigningKey::<Sha2_128s>::slh_keygen_internal(
            &seeds[64..80],
            &seeds[80..96],
            &seeds[96..112],
        );
        let mut bytes = [0; PUBLIC_LEN];
        bytes[..identity::PUBLIC_LEN].copy_from_slice(hybrid.public_key().as_bytes());
        bytes[identity::PUBLIC_LEN..].copy_from_slice(&slh.verifying_key().to_bytes());
        let public = ConservativePublicKey::decode(&bytes)?;
        Ok(Self {
            hybrid,
            slh,
            public,
        })
    }

    pub fn public_key(&self) -> &ConservativePublicKey {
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
        let message = context.encode();
        let mut randomness = Zeroizing::new([0; 16]);
        rng.try_fill_bytes(&mut randomness[..])
            .map_err(|_| Error::Entropy)?;
        let hybrid = self.hybrid.sign_message(&message, rng)?;
        let slh = self
            .slh
            .try_sign_with_context(&message, b"", Some(&randomness[..]))
            .map_err(|_| Error::Signing)?;
        let mut signature = [0; SIGNATURE_LEN];
        signature[..identity::SIGNATURE_LEN].copy_from_slice(&hybrid);
        signature[identity::SIGNATURE_LEN..].copy_from_slice(&slh.to_bytes());
        Ok(signature)
    }
}
