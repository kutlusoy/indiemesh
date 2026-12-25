//! The settings of a board, kept in its flash so that they can be chosen when the board is
//! flashed, without building the firmware again (IM-Radio: standalone relay). One record of
//! 308 octets in the third sector of the NVS partition, written by the flasher (`tools/flasher`) from
//! a text file; the firmware falls back to the build settings when there is none or it is
//! damaged.

use crate::Settings;
use alloc::vec::Vec;
use sha2::{Digest, Sha256};

pub const LEN: usize = 308;
const MAGIC: [u8; 4] = *b"IMC1";
pub const MAX_KEYS: usize = 8;

const RELAY: u8 = 1;
const LED_LOW: u8 = 2;
const AUTO_UPDATE: u8 = 4;
const HAS_SEED: u8 = 8;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    /// Forward for others; off makes an endpoint that only announces itself.
    pub relay: bool,
    /// Install a newer signed image by itself (IM-Radio: updates over the air). Off by default.
    pub auto_update: bool,
    /// The status light is on when the pin is low.
    pub led_active_low: bool,
    pub led_pin: u8,
    /// Neighbours on the radio, 1 to 16 (ESP-NOW takes 20 peers).
    pub neighbours: u8,
    /// Signature checks per second, 1 to 100.
    pub verify_per_second: u8,
    /// Beacon interval in milliseconds, 500 to 600000.
    pub beacon_ms: u32,
    /// How many of the update keys must sign, 1 to the number of keys.
    pub threshold: u8,
    /// A fixed identity instead of the one made at the first start.
    pub seed: Option<[u8; 32]>,
    /// Release keys that updates must be signed by, at most eight.
    pub keys: Vec<[u8; 32]>,
}

impl Default for Record {
    fn default() -> Self {
        Self {
            relay: true,
            auto_update: false,
            led_active_low: true,
            led_pin: 8,
            neighbours: 12,
            verify_per_second: 5,
            beacon_ms: 3_000,
            threshold: 2,
            seed: None,
            keys: Vec::new(),
        }
    }
}

impl Record {
    pub fn encode(&self) -> [u8; LEN] {
        let mut out = [0u8; LEN];
        out[..4].copy_from_slice(&MAGIC);
        let mut flags = 0;
        if self.relay {
            flags |= RELAY;
        }
        if self.led_active_low {
            flags |= LED_LOW;
        }
        if self.auto_update {
            flags |= AUTO_UPDATE;
        }
        if self.seed.is_some() {
            flags |= HAS_SEED;
        }
        out[4] = flags;
        out[5] = self.neighbours;
        out[6] = self.verify_per_second;
        out[7] = self.led_pin;
        out[8..12].copy_from_slice(&self.beacon_ms.to_be_bytes());
        out[12] = self.threshold;
        out[13] = self.keys.len().min(MAX_KEYS) as u8;
        if let Some(seed) = &self.seed {
            out[16..48].copy_from_slice(seed);
        }
        for (n, key) in self.keys.iter().take(MAX_KEYS).enumerate() {
            out[48 + 32 * n..80 + 32 * n].copy_from_slice(key);
        }
        let check = Sha256::digest(&out[..LEN - 4]);
        out[LEN - 4..].copy_from_slice(&check[..4]);
        out
    }

    /// Strict: the check, every range and every unused octet must be right, so a damaged or
    /// foreign record is never half used.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != LEN || bytes[..4] != MAGIC {
            return None;
        }
        if Sha256::digest(&bytes[..LEN - 4])[..4] != bytes[LEN - 4..] {
            return None;
        }
        let flags = bytes[4];
        if flags & !(RELAY | LED_LOW | AUTO_UPDATE | HAS_SEED) != 0 || bytes[14..16] != [0, 0] {
            return None;
        }
        let count = usize::from(bytes[13]);
        if count > MAX_KEYS {
            return None;
        }
        let record = Self {
            relay: flags & RELAY != 0,
            auto_update: flags & AUTO_UPDATE != 0,
            led_active_low: flags & LED_LOW != 0,
            neighbours: bytes[5],
            verify_per_second: bytes[6],
            led_pin: bytes[7],
            beacon_ms: u32::from_be_bytes(bytes[8..12].try_into().ok()?),
            threshold: bytes[12],
            seed: (flags & HAS_SEED != 0)
                .then(|| bytes[16..48].try_into().ok())
                .flatten(),
            keys: (0..count)
                .map(|n| bytes[48 + 32 * n..80 + 32 * n].try_into().ok())
                .collect::<Option<Vec<_>>>()?,
        };
        let unused_seed = flags & HAS_SEED == 0 && bytes[16..48].iter().any(|b| *b != 0);
        let unused_keys = bytes[48 + 32 * count..LEN - 4].iter().any(|b| *b != 0);
        let in_range = (1..=16).contains(&record.neighbours)
            && (1..=100).contains(&record.verify_per_second)
            && (500..=600_000).contains(&record.beacon_ms)
            && (record.keys.is_empty() || (1..=count).contains(&usize::from(record.threshold)));
        (in_range && !unused_seed && !unused_keys).then_some(record)
    }

    /// The router and relay settings this record asks for.
    pub fn settings(&self) -> Settings {
        let mut s = Settings::lite();
        s.relay = self.relay;
        s.beacon_ms = u64::from(self.beacon_ms);
        s.router.max_neighbours = usize::from(self.neighbours);
        s.router.verify_per_second = u32::from(self.verify_per_second);
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Record {
        Record {
            relay: true,
            auto_update: true,
            led_active_low: false,
            led_pin: 2,
            neighbours: 3,
            verify_per_second: 7,
            beacon_ms: 4_000,
            threshold: 2,
            seed: Some([0x5A; 32]),
            keys: alloc::vec![[0x11; 32], [0x22; 32], [0x33; 32]],
        }
    }

    #[test]
    fn a_record_survives_the_flash_and_damage_is_noticed() {
        let record = sample();
        let bytes = record.encode();
        assert_eq!(Record::decode(&bytes), Some(record));
        assert_eq!(
            Record::decode(&Record::default().encode()),
            Some(Record::default())
        );
        // Every flipped octet is refused: the check covers all of them.
        for at in 0..LEN {
            let mut bad = bytes;
            bad[at] ^= 1;
            assert!(Record::decode(&bad).is_none(), "octet {at}");
        }
        assert!(Record::decode(&bytes[..LEN - 1]).is_none());
        // Erased flash is no record.
        assert!(Record::decode(&[0xFF; LEN]).is_none());
    }

    #[test]
    fn values_out_of_range_are_not_taken_even_with_a_good_check() {
        for change in [
            |r: &mut Record| r.neighbours = 0,
            |r: &mut Record| r.neighbours = 17,
            |r: &mut Record| r.verify_per_second = 0,
            |r: &mut Record| r.beacon_ms = 100,
            |r: &mut Record| r.threshold = 0,
            |r: &mut Record| r.threshold = 4,
        ] {
            let mut r = sample();
            change(&mut r);
            assert!(Record::decode(&r.encode()).is_none());
        }
        // Without keys the threshold means nothing.
        let r = Record {
            threshold: 0,
            ..Record::default()
        };
        assert!(Record::decode(&r.encode()).is_some());
    }

    #[test]
    fn the_record_matches_the_tool_that_writes_it() {
        // tools/flasher must produce exactly these octets for tools/relay.conf.example's
        // sample values (the same case in tools/flasher/src/conf.rs).
        let bytes = sample().encode();
        assert_eq!(
            &bytes[..16],
            &[b'I', b'M', b'C', b'1', 0x0D, 3, 7, 2, 0, 0, 0x0F, 0xA0, 2, 3, 0, 0]
        );
        assert_eq!(bytes[16], 0x5A);
        assert_eq!(bytes[48], 0x11);
        assert_eq!(bytes[80], 0x22);
        assert_eq!(bytes[112], 0x33);
        assert_eq!(bytes[144], 0);
    }

    #[test]
    fn the_settings_follow_the_record() {
        let s = sample().settings();
        assert!(s.relay);
        assert_eq!(s.beacon_ms, 4_000);
        assert_eq!(s.router.max_neighbours, 3);
        assert_eq!(s.router.verify_per_second, 7);
    }
}
