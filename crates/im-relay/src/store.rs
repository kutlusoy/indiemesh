//! The identity and the boot counter in flash. Two sectors take turns, each holds one record
//! with a generation number and a check; a write that is cut short leaves the other sector
//! valid, so the board never loses its identity to a power failure.

use sha2::{Digest, Sha256};

pub const SECTOR: u32 = 4096;
const MAGIC: [u8; 4] = *b"IMR1";
const LEN: usize = 48;

/// What the board keeps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Saved {
    pub seed: [u8; 32],
    /// Times the board started, for the announcement sequence.
    pub boots: u32,
}

/// Flash as the store needs it. A write goes to an erased sector at a 4 octet aligned offset.
pub trait Flash {
    fn read(&mut self, offset: u32, out: &mut [u8]) -> bool;
    fn erase(&mut self, offset: u32) -> bool;
    fn write(&mut self, offset: u32, data: &[u8]) -> bool;
}

fn encode(saved: &Saved, generation: u32) -> [u8; LEN] {
    let mut out = [0u8; LEN];
    out[..4].copy_from_slice(&MAGIC);
    out[4..8].copy_from_slice(&generation.to_be_bytes());
    out[8..12].copy_from_slice(&saved.boots.to_be_bytes());
    out[12..44].copy_from_slice(&saved.seed);
    let check = Sha256::digest(&out[..44]);
    out[44..].copy_from_slice(&check[..4]);
    out
}

fn decode(raw: &[u8; LEN]) -> Option<(Saved, u32)> {
    if raw[..4] != MAGIC || Sha256::digest(&raw[..44])[..4] != raw[44..] {
        return None;
    }
    Some((
        Saved {
            seed: raw[12..44].try_into().ok()?,
            boots: u32::from_be_bytes(raw[8..12].try_into().ok()?),
        },
        u32::from_be_bytes(raw[4..8].try_into().ok()?),
    ))
}

/// The newest valid record of the two sectors at `base` and `base + SECTOR`, and where it is.
pub fn load<F: Flash>(flash: &mut F, base: u32) -> Option<(Saved, u32, u32)> {
    let mut newest: Option<(Saved, u32, u32)> = None;
    for slot in 0..2 {
        let at = base + slot * SECTOR;
        let mut raw = [0u8; LEN];
        if !flash.read(at, &mut raw) {
            continue;
        }
        if let Some((saved, generation)) = decode(&raw) {
            if newest.is_none_or(|(_, g, _)| generation.wrapping_sub(g) as i32 > 0) {
                newest = Some((saved, generation, at));
            }
        }
    }
    newest
}

/// Writes `saved` into the sector that does not hold the newest record.
pub fn save<F: Flash>(flash: &mut F, base: u32, saved: &Saved) -> bool {
    let (generation, target) = match load(flash, base) {
        Some((_, generation, at)) => (
            generation.wrapping_add(1),
            if at == base { base + SECTOR } else { base },
        ),
        None => (1, base),
    };
    flash.erase(target) && flash.write(target, &encode(saved, generation))
}

/// The board's start: the saved seed and a counter one higher, written back at once. With no
/// valid record `fresh` makes the seed. Returns what the board runs with and whether it was kept.
pub fn start<F: Flash>(
    flash: &mut F,
    base: u32,
    fresh: impl FnOnce() -> Option<[u8; 32]>,
) -> Option<(Saved, bool)> {
    let saved = match load(flash, base) {
        Some((old, _, _)) => Saved {
            seed: old.seed,
            boots: old.boots.wrapping_add(1),
        },
        None => Saved {
            seed: fresh()?,
            boots: 1,
        },
    };
    let kept = save(flash, base, &saved);
    Some((saved, kept))
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec::Vec;

    struct Mem(Vec<u8>);

    impl Flash for Mem {
        fn read(&mut self, offset: u32, out: &mut [u8]) -> bool {
            let at = offset as usize;
            out.copy_from_slice(&self.0[at..at + out.len()]);
            true
        }
        fn erase(&mut self, offset: u32) -> bool {
            self.0[offset as usize..(offset + SECTOR) as usize].fill(0xFF);
            true
        }
        fn write(&mut self, offset: u32, data: &[u8]) -> bool {
            assert!(offset.is_multiple_of(4) && data.len().is_multiple_of(4));
            let at = offset as usize;
            self.0[at..at + data.len()].copy_from_slice(data);
            true
        }
    }

    fn blank() -> Mem {
        Mem(alloc::vec![0xFF; 3 * SECTOR as usize])
    }

    #[test]
    fn the_first_start_makes_an_identity_and_later_starts_keep_it() {
        let mut flash = blank();
        let (first, kept) = start(&mut flash, SECTOR, || Some([7; 32])).unwrap();
        assert!(kept);
        assert_eq!((first.seed, first.boots), ([7; 32], 1));
        let (second, _) = start(&mut flash, SECTOR, || Some([9; 32])).unwrap();
        assert_eq!((second.seed, second.boots), ([7; 32], 2));
        for boots in 3..10 {
            assert_eq!(start(&mut flash, SECTOR, || None).unwrap().0.boots, boots);
        }
        // Nothing outside the two sectors was touched.
        assert!(flash.0[..SECTOR as usize].iter().all(|b| *b == 0xFF));
    }

    #[test]
    fn a_write_cut_short_leaves_the_last_record() {
        let mut flash = blank();
        start(&mut flash, 0, || Some([1; 32])).unwrap();
        start(&mut flash, 0, || None).unwrap();
        let (good, _, at) = load(&mut flash, 0).unwrap();
        let other = if at == 0 { SECTOR } else { 0 };
        // The next write died after erasing and writing half a record.
        flash.erase(other);
        let torn = encode(
            &Saved {
                seed: [2; 32],
                boots: 99,
            },
            77,
        );
        flash.write(other, &torn[..24]);
        assert_eq!(load(&mut flash, 0).unwrap().0, good);
        // A flipped bit in the newest record falls back to the older one, never to nothing.
        let mut flash = blank();
        start(&mut flash, 0, || Some([1; 32])).unwrap();
        start(&mut flash, 0, || None).unwrap();
        let (_, _, newest) = load(&mut flash, 0).unwrap();
        flash.0[newest as usize + 20] ^= 1;
        let (old, _, _) = load(&mut flash, 0).unwrap();
        assert_eq!((old.seed, old.boots), ([1; 32], 1));
    }

    #[test]
    fn nothing_valid_asks_for_a_fresh_seed_and_a_failed_entropy_stops() {
        let mut flash = blank();
        assert!(load(&mut flash, 0).is_none());
        assert!(start(&mut flash, 0, || None).is_none());
    }
}
