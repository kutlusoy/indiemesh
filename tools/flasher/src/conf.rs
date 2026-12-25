//! The settings file of a standalone board (tools/relay.conf.example) as the record the firmware
//! reads (im_relay::config::Record); the same rules as the old relay_config.py.

use im_relay::config::{Record, MAX_KEYS};

pub struct Parsed {
    pub antenna: Option<bool>,
    pub record: Record,
}

const NAMES: [&str; 11] = [
    "mode",
    "relay",
    "neighbours",
    "beacon_ms",
    "verify_per_second",
    "led_pin",
    "led_active_low",
    "auto_update",
    "update_keys",
    "update_threshold",
    "seed",
];

fn yes(name: &str, v: &str) -> Result<bool, String> {
    match v.to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" | "on" => Ok(true),
        "no" | "false" | "0" | "off" => Ok(false),
        _ => Err(format!("{name}: yes or no")),
    }
}

fn number(name: &str, v: &str, low: u32, high: u32) -> Result<u32, String> {
    let n: u32 = v.parse().map_err(|_| format!("{name}: a whole number"))?;
    if (low..=high).contains(&n) {
        Ok(n)
    } else {
        Err(format!("{name}: {low} to {high}"))
    }
}

fn key(name: &str, v: &str) -> Result<[u8; 32], String> {
    let bad = || format!("{name}: 64 hexadecimal digits");
    if v.len() != 64 || !v.is_ascii() {
        return Err(bad());
    }
    let mut out = [0u8; 32];
    for (n, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&v[2 * n..2 * n + 2], 16).map_err(|_| bad())?;
    }
    Ok(out)
}

pub fn parse(text: &str) -> Result<Parsed, String> {
    let mut v: Vec<(&str, String)> = Vec::new();
    for (number, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("").trim();
        if line.is_empty() {
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .ok_or_else(|| format!("line {}: expected name = value", number + 1))?;
        let name = name.trim();
        let Some(known) = NAMES.iter().find(|n| **n == name) else {
            return Err(format!("line {}: unknown setting '{name}'", number + 1));
        };
        v.retain(|(n, _)| n != known);
        v.push((known, value.trim().to_string()));
    }
    let get = |name: &str, default: &'static str| -> String {
        v.iter()
            .find(|(n, _)| *n == name)
            .map_or_else(|| default.to_string(), |(_, x)| x.clone())
    };
    let antenna = match get("mode", "standalone").as_str() {
        "standalone" => false,
        "antenna" => true,
        _ => return Err("mode: standalone or antenna".into()),
    };
    let keys = get("update_keys", "")
        .split(',')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|k| key("update_keys", k))
        .collect::<Result<Vec<_>, _>>()?;
    if keys.len() > MAX_KEYS {
        return Err("update_keys: at most 8".into());
    }
    let threshold = number("update_threshold", &get("update_threshold", "2"), 1, 8)? as u8;
    if !keys.is_empty() && usize::from(threshold) > keys.len() {
        return Err("update_threshold: not more than the number of keys".into());
    }
    let seed = get("seed", "");
    let record = Record {
        relay: yes("relay", &get("relay", "yes"))?,
        auto_update: yes("auto_update", &get("auto_update", "yes"))?,
        led_active_low: yes("led_active_low", &get("led_active_low", "yes"))?,
        led_pin: number("led_pin", &get("led_pin", "8"), 0, 255)? as u8,
        neighbours: number("neighbours", &get("neighbours", "12"), 1, 16)? as u8,
        verify_per_second: number("verify_per_second", &get("verify_per_second", "5"), 1, 100)?
            as u8,
        beacon_ms: number("beacon_ms", &get("beacon_ms", "3000"), 500, 600_000)?,
        threshold,
        seed: if seed.is_empty() {
            None
        } else {
            Some(key("seed", &seed)?)
        },
        keys,
    };
    Ok(Parsed {
        antenna: Some(antenna),
        record,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_gives_the_defaults() {
        let p = parse(include_str!("../../relay.conf.example")).unwrap();
        assert_eq!(p.record, Record::default());
        assert_eq!(p.antenna, Some(false));
    }

    #[test]
    fn every_setting_reaches_the_record_like_the_firmware_test() {
        let text = format!(
            "relay = yes\nauto_update = yes\nled_active_low = no\nled_pin = 2\nneighbours = 3\n\
             verify_per_second = 7\nbeacon_ms = 4000\nupdate_threshold = 2\nseed = {}\n\
             update_keys = {},{},{}\n",
            "5a".repeat(32),
            "11".repeat(32),
            "22".repeat(32),
            "33".repeat(32)
        );
        let out = parse(&text).unwrap().record.encode();
        assert_eq!(
            out[..16],
            [0x49, 0x4D, 0x43, 0x31, 0x0D, 3, 7, 2, 0, 0, 0x0F, 0xA0, 2, 3, 0, 0]
        );
        assert!(out[16] == 0x5A && out[48] == 0x11 && out[80] == 0x22 && out[112] == 0x33);
    }

    #[test]
    fn mistakes_are_refused() {
        for bad in [
            "neighbours = 0",
            "beacon_ms = 10",
            "relay = maybe",
            "colour = red",
            "seed = 12",
            "mode = both",
            "neighbours",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
        let one = format!("update_keys = {}\nupdate_threshold = 2", "11".repeat(32));
        assert!(parse(&one).is_err());
    }
}
