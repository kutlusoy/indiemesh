//! Which shared secret a peer must have used to be admitted (IM-PostQuantum: known contacts).
//! The rule is the same on every link type: the secret has to belong to the identity that
//! authenticated, a boolean "some secret was used" is not enough.

use im_core::identity::PeerId;
use im_session::Psk;
use std::{collections::HashMap, vec::Vec};

#[derive(Clone, Default)]
pub struct PskRules {
    /// Per contact: the secrets it may use (current and previous), and whether it must use one.
    bound: HashMap<PeerId, (Vec<Psk>, bool)>,
    /// The open pairing code, valid for a peer that has no secret yet.
    pairing: Option<Psk>,
}

impl PskRules {
    pub fn new(pairing: Option<Psk>) -> Self {
        Self {
            bound: HashMap::new(),
            pairing,
        }
    }

    /// `peer` has these secrets; with `strict` it is not served without one.
    pub fn bind(&mut self, peer: PeerId, secrets: Vec<Psk>, strict: bool) {
        self.bound.insert(peer, (secrets, strict));
    }

    /// Every secret an initiator may name.
    pub fn secrets(&self) -> Vec<Psk> {
        self.bound
            .values()
            .flat_map(|(keys, _)| keys.iter().copied())
            .chain(self.pairing)
            .collect()
    }

    /// Whether `peer`, authenticated, may run under `used` (None: no secret).
    pub fn admits(&self, peer: PeerId, used: Option<Psk>) -> bool {
        match (self.bound.get(&peer), used) {
            (Some((keys, _)), Some(used)) => keys.contains(&used),
            (Some((_, strict)), None) => !strict,
            (None, Some(used)) => Some(used) == self.pairing,
            (None, None) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use im_core::identity::IdentityKey;
    use std::vec;

    fn peer(seed: u8) -> PeerId {
        IdentityKey::from_seed(&[seed; 32])
            .unwrap()
            .peer_id()
            .unwrap()
    }

    #[test]
    fn a_secret_counts_only_for_its_owner() {
        let mut rules = PskRules::new(Some([9; 32]));
        rules.bind(peer(1), vec![[1; 32], [2; 32]], true);
        rules.bind(peer(2), vec![[3; 32]], false);
        assert!(rules.admits(peer(1), Some([1; 32])) && rules.admits(peer(1), Some([2; 32])));
        assert!(!rules.admits(peer(1), Some([3; 32])) && !rules.admits(peer(1), Some([9; 32])));
        assert!(!rules.admits(peer(1), None), "strict");
        assert!(rules.admits(peer(2), None), "not strict");
        assert!(!rules.admits(peer(2), Some([1; 32])));
        assert!(rules.admits(peer(5), None) && rules.admits(peer(5), Some([9; 32])));
        assert!(!rules.admits(peer(5), Some([1; 32])));
    }
}
