//! Settings fixed when the firmware is built. Set the variables when calling cargo, for
//! example `IM_RELAY=0 IM_LED_PIN=2 cargo build --release`; nothing is read at run time.

use im_relay::Settings;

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

pub fn settings() -> Settings {
    let mut s = Settings::lite();
    // IM_RELAY=0 builds an endpoint: it joins and announces itself but forwards nothing.
    s.relay = number(option_env!("IM_RELAY"), 1) != 0;
    s.beacon_ms = number(option_env!("IM_BEACON_MS"), s.beacon_ms);
    s.router.max_neighbours = number(option_env!("IM_NEIGHBOURS"), 4).clamp(1, 8) as usize;
    s.router.verify_per_second = number(option_env!("IM_VERIFY_PER_SECOND"), 5) as u32;
    s
}
