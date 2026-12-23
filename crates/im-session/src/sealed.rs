//! Messages sealed to an identity that may be offline (applications/programs section 10).
//! One message of the Noise pattern X: the sender's static key is
//! authenticated, the recipient's static key must be known, and nobody else
//! can read the payload. The static keys are the X25519 forms of the
//! Ed25519 identities (`PeerId::x25519_public`, `IdentityKey::x25519_secret`).
//!
//! What this does not give: forward secrecy against a later loss of the
//! recipient's key (the recipient key is long lived by design, the sender
//! cannot wait for a handshake), and sender deniability. A sender key that
//! leaks lets an attacker send messages that look like they come from the
//! sender to that sender's recipients (key compromise impersonation).

use super::{EntropySource, Resolver, SessionError};
use alloc::{boxed::Box, vec::Vec};
use im_core::identity::{IdentityKey, PeerId, PEER_ID_LEN};
use snow::Builder;
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

const SUITE: &str = "Noise_X_25519_ChaChaPoly_SHA256";
const PROLOGUE: &[u8] = b"IndieMesh/IM-0051/v1/sealed";
const TAG: usize = 16;
/// Ephemeral key, the encrypted static key and its tag, the tag of the payload.
const OVERHEAD: usize = 32 + 32 + TAG + TAG;
/// Octets added to the payload: the sender identity travels inside.
pub const EXTRA: usize = OVERHEAD + PEER_ID_LEN;

/// Seals `payload` to `recipient`, authenticated by `sender`.
pub fn seal(
    sender: &IdentityKey,
    recipient: &PeerId,
    payload: &[u8],
    entropy: EntropySource,
) -> Result<Vec<u8>, SessionError> {
    let me = sender.peer_id().map_err(|_| SessionError::Authentication)?;
    let secret = Zeroizing::new(sender.x25519_secret());
    let public = recipient.x25519_public();
    let mut noise = Builder::with_resolver(SUITE.parse()?, Box::new(Resolver(entropy)))
        .local_private_key(&*secret)?
        .remote_public_key(&public)?
        .prologue(PROLOGUE)?
        .build_initiator()?;
    let mut plain = Zeroizing::new(Vec::with_capacity(PEER_ID_LEN + payload.len()));
    plain.extend_from_slice(me.as_bytes());
    plain.extend_from_slice(payload);
    let mut out = alloc::vec![0u8; plain.len() + OVERHEAD];
    let n = noise.write_message(&plain, &mut out)?;
    out.truncate(n);
    Ok(out)
}

/// Opens a sealed message; returns the authenticated sender and the payload.
pub fn open(
    recipient: &IdentityKey,
    sealed: &[u8],
    entropy: EntropySource,
) -> Result<(PeerId, Vec<u8>), SessionError> {
    if sealed.len() < EXTRA {
        return Err(SessionError::InvalidLength);
    }
    let secret = Zeroizing::new(recipient.x25519_secret());
    let mut noise = Builder::with_resolver(SUITE.parse()?, Box::new(Resolver(entropy)))
        .local_private_key(&*secret)?
        .prologue(PROLOGUE)?
        .build_responder()?;
    let mut plain = Zeroizing::new(alloc::vec![0u8; sealed.len()]);
    let n = noise.read_message(sealed, &mut plain)?;
    if n < PEER_ID_LEN || !noise.is_handshake_finished() {
        return Err(SessionError::Noise);
    }
    let sender = PeerId::decode(&plain[..PEER_ID_LEN]).map_err(|_| SessionError::Authentication)?;
    // The identity inside must be the one whose key authenticated the message.
    let proven = noise.get_remote_static().ok_or(SessionError::Noise)?;
    if !bool::from(proven.ct_eq(&sender.x25519_public())) {
        return Err(SessionError::Authentication);
    }
    Ok((sender, plain[PEER_ID_LEN..n].to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EntropyError;

    fn entropy(out: &mut [u8]) -> Result<(), EntropyError> {
        getrandom::fill(out).map_err(|_| EntropyError)
    }

    fn key(seed: u8) -> IdentityKey {
        IdentityKey::from_seed(&[seed; 32]).unwrap()
    }

    #[test]
    fn only_the_recipient_opens_and_learns_the_sender() {
        let (a, b, c) = (key(1), key(2), key(3));
        let sealed = seal(&a, &b.peer_id().unwrap(), b"see you at six", entropy).unwrap();
        assert_eq!(sealed.len(), b"see you at six".len() + EXTRA);
        let (sender, payload) = open(&b, &sealed, entropy).unwrap();
        assert_eq!(sender, a.peer_id().unwrap());
        assert_eq!(payload, b"see you at six");
        assert!(open(&c, &sealed, entropy).is_err());
        assert!(!sealed.windows(6).any(|w| w == b"see yo"));
    }

    #[test]
    fn an_empty_payload_and_every_change_are_handled() {
        let (a, b) = (key(1), key(2));
        let sealed = seal(&a, &b.peer_id().unwrap(), b"", entropy).unwrap();
        assert_eq!(open(&b, &sealed, entropy).unwrap().1, b"");
        let sealed = seal(&a, &b.peer_id().unwrap(), b"payload", entropy).unwrap();
        for at in 0..sealed.len() {
            let mut changed = sealed.clone();
            changed[at] ^= 1;
            assert!(open(&b, &changed, entropy).is_err(), "byte {at}");
        }
        for cut in 0..sealed.len() {
            assert!(open(&b, &sealed[..cut], entropy).is_err(), "cut {cut}");
        }
    }

    #[test]
    fn two_seals_of_the_same_message_differ() {
        let (a, b) = (key(1), key(2));
        let one = seal(&a, &b.peer_id().unwrap(), b"x", entropy).unwrap();
        let two = seal(&a, &b.peer_id().unwrap(), b"x", entropy).unwrap();
        assert_ne!(one, two);
    }
}
