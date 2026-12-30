//! The settings file of a standalone board (tools/relay.conf.example) as the record the firmware
//! reads (im_relay::config::Record); the same rules as the old relay_config.py.

use im_relay::config::{Lora, Record};

pub struct Parsed {
    pub antenna: Option<bool>,
    pub record: Record,
    /// The file names the status light itself (a board profile then leaves it alone).
    pub led_named: bool,
}

const NAMES: [&str; 12] = [
    "mode",
    "relay",
    "neighbours",
    "beacon_ms",
    "verify_per_second",
    "led_pin",
    "led_active_low",
    "auto_update",
    "seed",
    "lora",
    "country",
    "antenna_gain_dbi",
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

/// LoRa needs a country that has a profile in the table of the firmware (nothing is borrowed from
/// a similar country) and the gain of the antenna, which lowers the power the board may use.
fn lora(on: bool, country: &str, gain: &str) -> Result<Option<Lora>, String> {
    if !on {
        return Ok(None);
    }
    let code = country.to_ascii_uppercase();
    let bytes = code.as_bytes();
    if bytes.len() != 2 || !bytes.iter().all(u8::is_ascii_uppercase) {
        return Err(
            "country: two letters (ISO 3166-1, for example AT) are needed for lora = yes".into(),
        );
    }
    if im_radio::region::profile(&code).is_none() {
        return Err(format!(
            "country: there is no radio profile for {code} yet, so LoRa cannot be set up for it"
        ));
    }
    let gain: f32 = gain
        .parse()
        .map_err(|_| "antenna_gain_dbi: a number such as 2.15".to_string())?;
    if !(-10.0..=12.0).contains(&gain) {
        return Err("antenna_gain_dbi: -10 to 12".into());
    }
    Ok(Some(Lora {
        country: [bytes[0], bytes[1]],
        gain_dbi_x10: (gain * 10.0).round() as i8,
    }))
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
    let seed = get("seed", "");
    let lora = lora(
        yes("lora", &get("lora", "no"))?,
        &get("country", ""),
        &get("antenna_gain_dbi", "0"),
    )?;
    let record = Record {
        relay: yes("relay", &get("relay", "yes"))?,
        auto_update: yes("auto_update", &get("auto_update", "no"))?,
        led_active_low: yes("led_active_low", &get("led_active_low", "yes"))?,
        led_pin: number("led_pin", &get("led_pin", "8"), 0, 255)? as u8,
        neighbours: number("neighbours", &get("neighbours", "12"), 1, 16)? as u8,
        verify_per_second: number("verify_per_second", &get("verify_per_second", "5"), 1, 100)?
            as u8,
        beacon_ms: number("beacon_ms", &get("beacon_ms", "3000"), 500, 600_000)?,
        seed: if seed.is_empty() {
            None
        } else {
            Some(key("seed", &seed)?)
        },
        secret: None,
        lora,
    };
    let led_named = v
        .iter()
        .any(|(n, _)| *n == "led_pin" || *n == "led_active_low");
    Ok(Parsed {
        antenna: Some(antenna),
        record,
        led_named,
    })
}

fn word(on: bool) -> &'static str {
    if on {
        "yes"
    } else {
        "no"
    }
}

/// The settings as a `relay.conf`, the same file `parse` reads: what the person chose in the
/// window is kept for the next board. The update secret is never written here (it has its own
/// file); the light, a fixed identity and LoRa only when they were set.
pub fn render(record: &Record, antenna: bool, led_named: bool) -> String {
    let mut out = String::from(
        "# IndieMesh board settings, written by the flasher from what was chosen in its window.\n\
         # See relay.conf.example in the release for what every line means.\n",
    );
    out.push_str(&format!(
        "mode = {}\nrelay = {}\nneighbours = {}\nbeacon_ms = {}\nverify_per_second = {}\nauto_update = {}\n",
        if antenna { "antenna" } else { "standalone" },
        word(record.relay),
        record.neighbours,
        record.beacon_ms,
        record.verify_per_second,
        word(record.auto_update),
    ));
    if led_named {
        out.push_str(&format!(
            "led_pin = {}\nled_active_low = {}\n",
            record.led_pin,
            word(record.led_active_low)
        ));
    }
    if let Some(l) = &record.lora {
        out.push_str(&format!(
            "lora = yes\ncountry = {}\nantenna_gain_dbi = {}\n",
            l.country(),
            f32::from(l.gain_dbi_x10) / 10.0
        ));
    }
    if let Some(seed) = &record.seed {
        let hex: String = seed.iter().map(|b| format!("{b:02x}")).collect();
        out.push_str(&format!("seed = {hex}\n"));
    }
    out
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
             verify_per_second = 7\nbeacon_ms = 4000\nlora = yes\ncountry = at\nantenna_gain_dbi = 2.2\nseed = {}\n",
            "5a".repeat(32),
        );
        let mut record = parse(&text).unwrap().record;
        record.secret = Some([0x11; 32]);
        let out = record.encode();
        assert_eq!(
            out[..16],
            [0x49, 0x4D, 0x43, 0x31, 0x1D, 3, 7, 2, 0, 0, 0x0F, 0xA0, 1, b'A', b'T', 22]
        );
        assert!(out[16] == 0x5A && out[48] == 0x11 && out[79] == 0x11 && out[80] == 0);
    }

    #[test]
    fn a_written_file_reads_back_the_same() {
        let text = format!(
            "relay = no\nauto_update = yes\nled_active_low = no\nled_pin = 2\nneighbours = 3\n\
             verify_per_second = 7\nbeacon_ms = 4000\nlora = yes\ncountry = at\nantenna_gain_dbi = 2.2\nseed = {}\n",
            "5a".repeat(32),
        );
        let first = parse(&text).unwrap();
        let again = parse(&render(&first.record, false, true)).unwrap();
        assert_eq!(again.record, first.record);
        assert!(again.led_named && again.antenna == Some(false));
        let plain = parse(&render(&Record::default(), true, false)).unwrap();
        assert_eq!(plain.record, Record::default());
        assert_eq!(plain.antenna, Some(true));
        assert!(!plain.led_named);
        // The secret never lands in the file.
        let with_secret = Record {
            secret: Some([0x77; 32]),
            ..Record::default()
        };
        assert!(!render(&with_secret, false, false).contains("77"));
    }

    #[test]
    fn mistakes_are_refused() {
        for bad in [
            "neighbours = 0",
            "beacon_ms = 10",
            "relay = maybe",
            "lora = yes",
            "lora = yes\ncountry = US",
            "lora = yes\ncountry = AT\nantenna_gain_dbi = 40",
            "colour = red",
            "seed = 12",
            "mode = both",
            "neighbours",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
