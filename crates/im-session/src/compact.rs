//! Compact link handshake for radio (IM-Radio: compact profile). Two nodes
//! that know each other's identity (met over a richer path, or accepted on
//! first use) open a session in two messages of 96 and 48 octets, against
//! 428 octets in four flights for the open handshake.
//!
//! It is the Noise pattern IK. The static keys are the X25519 forms of the
//! Ed25519 identities, so possession of the static key proves the identity;
//! no signature travels. The responder maps the static key it decrypts to a
//! cached identity and refuses anyone else.
//!
//! What it does not give: the initiator's identity is hidden from passive
//! observers but not from someone who later learns the responder's key; the
//! first message can be replayed to make the responder answer, but the
//! replaying party cannot read or send records, so the responder must
//! deliver nothing before the first record of the initiator opens.

use super::{
    datagram, exact, next_psk, EntropySource, Profile, Psk, Resolver, SessionError, TAG_LEN,
};
use alloc::boxed::Box;
use im_core::identity::{IdentityKey, PeerId};
use snow::{Builder, HandshakeState};
use zeroize::Zeroizing;

const SUITE: &str = "Noise_IK_25519_ChaChaPoly_SHA256";
const SUITE_PSK: &str = "Noise_IKpsk2_25519_ChaChaPoly_SHA256";
/// The octet in front of a first message that carries the pre-shared key suite.
pub const PSK_SUITE: u8 = 1;
const PROLOGUE: &[u8] = b"IndieMesh/IM-0036/v1/compact";

/// The sessions are datagram sessions (explicit sequence numbers, replay
/// window): a radio loses and reorders frames.
pub type Session = datagram::Session;

/// `e`, the encrypted static key with its tag, the tag of the empty payload.
pub const FIRST_LEN: usize = 32 + 32 + TAG_LEN + TAG_LEN;
/// `e` and the tag of the empty payload.
pub const SECOND_LEN: usize = 32 + TAG_LEN;
/// The suite octet, then the same message under the pre-shared key suite.
pub const FIRST_PSK_LEN: usize = 1 + FIRST_LEN;

fn builder(
    local: &IdentityKey,
    entropy: EntropySource,
) -> Result<(Builder<'static>, Zeroizing<[u8; 32]>), SessionError> {
    builder_for(SUITE, local, entropy)
}

fn builder_for(
    suite: &str,
    local: &IdentityKey,
    entropy: EntropySource,
) -> Result<(Builder<'static>, Zeroizing<[u8; 32]>), SessionError> {
    let secret = Zeroizing::new(local.x25519_secret());
    Ok((
        Builder::with_resolver(suite.parse()?, Box::new(Resolver(entropy))),
        secret,
    ))
}

pub struct Initiator {
    noise: HandshakeState,
    peer: PeerId,
    psk: Option<Psk>,
}

impl Initiator {
    /// `peer` is the cached identity of the responder.
    pub fn start(
        local: &IdentityKey,
        peer: PeerId,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_LEN]), SessionError> {
        let (builder, secret) = builder(local, entropy)?;
        let remote = peer.x25519_public();
        let mut noise = builder
            .local_private_key(&*secret)?
            .remote_public_key(&remote)?
            .prologue(PROLOGUE)?
            .build_initiator()?;
        let mut message = [0; FIRST_LEN];
        exact(noise.write_message(&[], &mut message)?, FIRST_LEN)?;
        Ok((
            Self {
                noise,
                peer,
                psk: None,
            },
            message,
        ))
    }

    /// Like `start`, under a secret shared with `peer`.
    pub fn start_psk(
        local: &IdentityKey,
        peer: PeerId,
        psk: Psk,
        entropy: EntropySource,
    ) -> Result<(Self, [u8; FIRST_PSK_LEN]), SessionError> {
        let (builder, secret) = builder_for(SUITE_PSK, local, entropy)?;
        let remote = peer.x25519_public();
        let mut noise = builder
            .local_private_key(&*secret)?
            .remote_public_key(&remote)?
            .prologue(PROLOGUE)?
            .psk(2, &psk)?
            .build_initiator()?;
        let mut message = [0; FIRST_PSK_LEN];
        message[0] = PSK_SUITE;
        exact(noise.write_message(&[], &mut message[1..])?, FIRST_LEN)?;
        Ok((
            Self {
                noise,
                peer,
                psk: Some(psk),
            },
            message,
        ))
    }

    pub fn finish(self, message: &[u8]) -> Result<Session, SessionError> {
        Ok(self.finish_next(message)?.0)
    }

    /// Also returns the secret for the next session, when a secret was used.
    pub fn finish_next(mut self, message: &[u8]) -> Result<(Session, Option<Psk>), SessionError> {
        exact(message.len(), SECOND_LEN)?;
        exact(self.noise.read_message(message, &mut [])?, 0)?;
        let next = self
            .psk
            .map(|psk| next_psk(&psk, self.noise.get_handshake_hash()));
        let noise = self.noise.into_stateless_transport_mode()?;
        Ok((Session::new(noise, self.peer, Profile::Datagram), next))
    }
}

/// Answers the first message. `known` maps the X25519 static key the
/// initiator proved to a cached identity; `None` refuses it.
pub fn accept(
    local: &IdentityKey,
    entropy: EntropySource,
    message: &[u8],
    known: impl Fn(&[u8; 32]) -> Option<PeerId>,
) -> Result<(Session, [u8; SECOND_LEN]), SessionError> {
    exact(message.len(), FIRST_LEN)?;
    let (builder, secret) = builder(local, entropy)?;
    let mut noise = builder
        .local_private_key(&*secret)?
        .prologue(PROLOGUE)?
        .build_responder()?;
    exact(noise.read_message(message, &mut [])?, 0)?;
    let proven: [u8; 32] = noise
        .get_remote_static()
        .and_then(|s| s.try_into().ok())
        .ok_or(SessionError::Noise)?;
    let peer = known(&proven).ok_or(SessionError::Authentication)?;
    if Some(peer) == local.peer_id().ok() {
        return Err(SessionError::SameIdentity);
    }
    let mut reply = [0; SECOND_LEN];
    exact(noise.write_message(&[], &mut reply)?, SECOND_LEN)?;
    let session = Session::new(
        noise.into_stateless_transport_mode()?,
        peer,
        Profile::Datagram,
    );
    Ok((session, reply))
}

/// Answers a first message of the pre-shared key suite. `known` maps the
/// proven static key to a cached identity, `psk_of` gives the secret shared
/// with that identity; a contact without one is refused. Also returns the
/// secret for the next session.
pub fn accept_psk(
    local: &IdentityKey,
    entropy: EntropySource,
    message: &[u8],
    known: impl Fn(&[u8; 32]) -> Option<PeerId>,
    psk_of: impl Fn(PeerId) -> Option<Psk>,
) -> Result<(Session, [u8; SECOND_LEN], Psk), SessionError> {
    exact(message.len(), FIRST_PSK_LEN)?;
    if message[0] != PSK_SUITE {
        return Err(SessionError::Noise);
    }
    let body = &message[1..];
    // The first message does not depend on the secret, so it is read once
    // to learn who is calling and once more under the secret of that contact.
    let (builder, secret) = builder_for(SUITE_PSK, local, entropy)?;
    let mut probe = builder
        .local_private_key(&*secret)?
        .prologue(PROLOGUE)?
        .psk(2, &[0; 32])?
        .build_responder()?;
    exact(probe.read_message(body, &mut [])?, 0)?;
    let proven: [u8; 32] = probe
        .get_remote_static()
        .and_then(|s| s.try_into().ok())
        .ok_or(SessionError::Noise)?;
    let peer = known(&proven).ok_or(SessionError::Authentication)?;
    if Some(peer) == local.peer_id().ok() {
        return Err(SessionError::SameIdentity);
    }
    let psk = Zeroizing::new(psk_of(peer).ok_or(SessionError::Authentication)?);
    let (builder, secret) = builder_for(SUITE_PSK, local, entropy)?;
    let mut noise = builder
        .local_private_key(&*secret)?
        .prologue(PROLOGUE)?
        .psk(2, &psk)?
        .build_responder()?;
    exact(noise.read_message(body, &mut [])?, 0)?;
    let mut reply = [0; SECOND_LEN];
    exact(noise.write_message(&[], &mut reply)?, SECOND_LEN)?;
    let next = next_psk(&psk, noise.get_handshake_hash());
    let session = Session::new(
        noise.into_stateless_transport_mode()?,
        peer,
        Profile::Datagram,
    );
    Ok((session, reply, next))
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

    fn lookup(of: &[&IdentityKey]) -> impl Fn(&[u8; 32]) -> Option<PeerId> {
        let ids: alloc::vec::Vec<PeerId> = of.iter().map(|k| k.peer_id().unwrap()).collect();
        move |s| ids.iter().copied().find(|p| &p.x25519_public() == s)
    }

    #[test]
    fn two_messages_open_a_session_and_records_flow() {
        let (a, b) = (key(1), key(2));
        let (init, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
        assert_eq!(first.len(), 96);
        let (mut bs, second) = accept(&b, entropy, &first, lookup(&[&a])).unwrap();
        assert_eq!(second.len(), 48);
        let mut as_ = init.finish(&second).unwrap();
        assert_eq!(as_.peer(), b.peer_id().unwrap());
        assert_eq!(bs.peer(), a.peer_id().unwrap());
        let mut record = [0u8; 64];
        let mut plain = [0u8; 64];
        let n = as_.seal(b"hello", 64, &mut record).unwrap();
        assert_eq!(bs.open(&record[..n], &mut plain).unwrap(), 5);
        let n = bs.seal(b"back", 64, &mut record).unwrap();
        assert_eq!(as_.open(&record[..n], &mut plain).unwrap(), 4);
    }

    #[test]
    fn strangers_and_wrong_targets_are_refused() {
        let (a, b, c) = (key(1), key(2), key(3));
        let (_, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
        assert!(accept(&b, entropy, &first, lookup(&[&c])).is_err());
        assert!(accept(&c, entropy, &first, lookup(&[&a])).is_err());
    }

    #[test]
    fn every_change_and_cut_fails() {
        let (a, b) = (key(1), key(2));
        let (init, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
        for at in 0..first.len() {
            let mut changed = first;
            changed[at] ^= 1;
            assert!(
                accept(&b, entropy, &changed, lookup(&[&a])).is_err(),
                "{at}"
            );
        }
        for cut in 0..first.len() {
            assert!(accept(&b, entropy, &first[..cut], lookup(&[&a])).is_err());
        }
        let (_, second) = accept(&b, entropy, &first, lookup(&[&a])).unwrap();
        for at in 0..second.len() {
            let (init, first) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
            let (_, mut second) = accept(&b, entropy, &first, lookup(&[&a])).unwrap();
            second[at] ^= 1;
            assert!(init.finish(&second).is_err(), "{at}");
        }
        drop(init);
    }

    #[test]
    fn a_shared_secret_opens_the_session_and_is_renewed() {
        let (a, b) = (key(1), key(2));
        let psk = [9u8; 32];
        let (init, first) = Initiator::start_psk(&a, b.peer_id().unwrap(), psk, entropy).unwrap();
        assert_eq!(first.len(), FIRST_PSK_LEN);
        let (mut bs, second, next_b) =
            accept_psk(&b, entropy, &first, lookup(&[&a]), |_| Some(psk)).unwrap();
        let (mut as_, next_a) = init.finish_next(&second).unwrap();
        assert_eq!(next_a, Some(next_b));
        assert_ne!(next_b, psk);
        let mut record = [0u8; 64];
        let mut plain = [0u8; 64];
        let n = as_.seal(b"hello", 64, &mut record).unwrap();
        assert_eq!(bs.open(&record[..n], &mut plain).unwrap(), 5);
    }

    #[test]
    fn a_wrong_or_missing_secret_fails() {
        let (a, b) = (key(1), key(2));
        let (init, first) =
            Initiator::start_psk(&a, b.peer_id().unwrap(), [9; 32], entropy).unwrap();
        // The contact has another secret: the reply does not open.
        let (_, second, _) =
            accept_psk(&b, entropy, &first, lookup(&[&a]), |_| Some([8; 32])).unwrap();
        assert!(init.finish_next(&second).is_err());
        // The contact has none: refused.
        assert!(accept_psk(&b, entropy, &first, lookup(&[&a]), |_| None).is_err());
        // A plain first message is not taken for the secret suite and back.
        let (_, plain) = Initiator::start(&a, b.peer_id().unwrap(), entropy).unwrap();
        assert!(accept_psk(&b, entropy, &plain, lookup(&[&a]), |_| Some([9; 32])).is_err());
        assert!(accept(&b, entropy, &first, lookup(&[&a])).is_err());
    }
}
