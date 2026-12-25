//! Settings fixed when the firmware is built. Set the variables when calling cargo, for
//! example `IM_RELAY=0 IM_LED_PIN=2 cargo build --release`; nothing is read at run time.

const fn text(value: Option<&'static str>) -> &'static [u8] {
    match value {
        Some(v) => v.as_bytes(),
        None => b"",
    }
}

const fn number(value: Option<&'static str>, default: u64) -> u64 {
    let bytes = text(value);
    if bytes.is_empty() {
        return default;
    }
    let mut n = 0u64;
    let mut i = 0;
    while i < bytes.len() {
        assert!(bytes[i].is_ascii_digit(), "a setting is not a number");
        n = n * 10 + (bytes[i] - b'0') as u64;
        i += 1;
    }
    n
}

const fn nibble(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'a'..=b'f' => c - b'a' + 10,
        b'A'..=b'F' => c - b'A' + 10,
        _ => panic!("IM_SEED is not hexadecimal"),
    }
}

/// `IM_SEED`: 64 hexadecimal digits, a fixed identity instead of the one made at the first
/// start. Everybody with the image has this identity; use it for tests, not for a network.
pub const SEED: Option<[u8; 32]> = {
    let bytes = text(option_env!("IM_SEED"));
    if bytes.is_empty() {
        None
    } else {
        assert!(bytes.len() == 64, "IM_SEED needs 64 hexadecimal digits");
        let mut seed = [0u8; 32];
        let mut i = 0;
        while i < 32 {
            seed[i] = nibble(bytes[2 * i]) << 4 | nibble(bytes[2 * i + 1]);
            i += 1;
        }
        Some(seed)
    }
};

/// `IM_LED_PIN`: GPIO of the status light (default 8, the light of most C3 and C6 boards).
pub const LED_PIN: u8 = number(option_env!("IM_LED_PIN"), 8) as u8;
/// `IM_LED_ACTIVE_LOW=1`: the light is on when the pin is low (default on the C3 boards).
pub const LED_ACTIVE_LOW: bool = number(option_env!("IM_LED_ACTIVE_LOW"), 1) != 0;

/// The build settings as a record: what the board runs with when its flash holds none.
pub fn record() -> im_relay::config::Record {
    let keys = update::KEYS;
    im_relay::config::Record {
        relay: number(option_env!("IM_RELAY"), 1) != 0,
        auto_update: update::AUTO,
        led_active_low: LED_ACTIVE_LOW,
        led_pin: LED_PIN,
        neighbours: number(option_env!("IM_NEIGHBOURS"), 12).clamp(1, 16) as u8,
        verify_per_second: number(option_env!("IM_VERIFY_PER_SECOND"), 5).clamp(1, 100) as u8,
        beacon_ms: number(option_env!("IM_BEACON_MS"), 3_000).clamp(500, 600_000) as u32,
        threshold: update::THRESHOLD as u8,
        seed: SEED,
        keys: keys.0[..keys.1].to_vec(),
    }
}

/// Updates over the air (IM-Radio: updates over the air): the owner's choices that the check of
/// `im-update` takes. The runtime record of the flasher replaces the auto update switch, the
/// keys and the threshold.
#[allow(dead_code)]
pub mod update {
    use super::{nibble, number, text};

    /// The kind of device of this build, as the manifests name it.
    #[cfg(feature = "esp32c2")]
    pub const TARGET: u8 = im_update::ESP32C2;
    #[cfg(feature = "esp32c3")]
    pub const TARGET: u8 = im_update::ESP32C3;
    #[cfg(feature = "esp32c5")]
    pub const TARGET: u8 = im_update::ESP32C5;
    #[cfg(feature = "esp32c6")]
    pub const TARGET: u8 = im_update::ESP32C6;
    #[cfg(feature = "esp32c61")]
    pub const TARGET: u8 = im_update::ESP32C61;

    /// `IM_BOARD`: the board model for manifests that name one (default 0: any board).
    pub const BOARD: u16 = number(option_env!("IM_BOARD"), 0) as u16;

    /// `IM_AUTO_UPDATE`: install a newer signed image on its own. On by default: a board has no
    /// screen, so nobody could confirm, and it only takes images that enough pinned keys signed.
    pub const AUTO: bool = number(option_env!("IM_AUTO_UPDATE"), 1) != 0;
    /// `IM_VERSION`: the version of this image, a whole number that goes up with every release.
    pub const VERSION: u32 = number(option_env!("IM_VERSION"), 1) as u32;
    /// `IM_UPDATE_THRESHOLD`: how many of the pinned keys must sign (default 2).
    pub const THRESHOLD: usize = number(option_env!("IM_UPDATE_THRESHOLD"), 2) as usize;

    /// `IM_UPDATE_KEYS`: up to 8 release keys, 64 hexadecimal digits each, separated by commas.
    /// Without keys no update is ever accepted.
    pub const KEYS: ([[u8; 32]; im_update::MAX_KEYS], usize) = {
        let bytes = text(option_env!("IM_UPDATE_KEYS"));
        let mut keys = [[0u8; 32]; im_update::MAX_KEYS];
        let mut count = 0;
        let mut i = 0;
        while i < bytes.len() {
            assert!(count < im_update::MAX_KEYS, "too many update keys");
            assert!(
                i + 64 <= bytes.len(),
                "an update key needs 64 hexadecimal digits"
            );
            let mut n = 0;
            while n < 32 {
                keys[count][n] = nibble(bytes[i + 2 * n]) << 4 | nibble(bytes[i + 2 * n + 1]);
                n += 1;
            }
            count += 1;
            i += 64;
            if i < bytes.len() {
                assert!(bytes[i] == b',', "update keys are separated by commas");
                i += 1;
            }
        }
        (keys, count)
    };
}
