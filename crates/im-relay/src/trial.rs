//! The first start of a new image after an update (IM-Radio: updates over the air). The prebuilt
//! bootloader has no rollback of its own, so the new image does it: the first start is a trial, it
//! counts as good only after it ran a while, and a start that finds a trial that was never
//! confirmed (a crash, a hang caught by the watchdog, a power cut) goes back to the old slot and
//! never takes that version again. A board that nobody can reach thus survives an image that
//! starts but does not work.

use sha2::{Digest, Sha256};

/// The state of the running slot as the OTA data holds it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Slot {
    /// Nothing is recorded (a board flashed over USB) or the state is settled.
    Settled,
    /// Just activated by an update: this is the first start.
    New,
    /// A trial start was made and not confirmed.
    Pending,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Start {
    Normal,
    /// First start of a new image: mark it pending, confirm it after `CONFIRM_MS`.
    Trial,
    /// The last trial did not confirm: ban this version and go back to the old slot.
    RollBack,
}

/// How long a trial image must run before it counts as good.
pub const CONFIRM_MS: u64 = 120_000;

pub fn start(slot: Slot) -> Start {
    match slot {
        Slot::Settled => Start::Normal,
        Slot::New => Start::Trial,
        Slot::Pending => Start::RollBack,
    }
}

pub const FLOOR_LEN: usize = 12;
const MAGIC: [u8; 4] = *b"IMB1";

/// The lowest version that updates may bring: one above the last version that failed its trial.
pub fn floor_encode(version: u32) -> [u8; FLOOR_LEN] {
    let mut out = [0u8; FLOOR_LEN];
    out[..4].copy_from_slice(&MAGIC);
    out[4..8].copy_from_slice(&version.to_be_bytes());
    let check = Sha256::digest(&out[..8]);
    out[8..].copy_from_slice(&check[..4]);
    out
}

pub fn floor_decode(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != FLOOR_LEN || bytes[..4] != MAGIC {
        return None;
    }
    if Sha256::digest(&bytes[..8])[..4] != bytes[8..] {
        return None;
    }
    Some(u32::from_be_bytes(bytes[4..8].try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_confirmed_trial_stays() {
        assert_eq!(start(Slot::Settled), Start::Normal);
        assert_eq!(start(Slot::New), Start::Trial);
        assert_eq!(start(Slot::Pending), Start::RollBack);
    }

    #[test]
    fn the_floor_record_is_strict() {
        let bytes = floor_encode(7);
        assert_eq!(floor_decode(&bytes), Some(7));
        for at in 0..FLOOR_LEN {
            let mut bad = bytes;
            bad[at] ^= 1;
            assert!(floor_decode(&bad).is_none(), "octet {at}");
        }
        assert!(floor_decode(&[0xFF; FLOOR_LEN]).is_none());
    }
}
