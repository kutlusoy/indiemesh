//! Board profiles: what a chip alone does not tell. An ESP32-S3 can carry anything, so the person
//! says which board it is; the profile only sets what the firmware must not guess (the status
//! light). The pins come from the seller's pin chart of the board and are the ones of the Heltec
//! WiFi LoRa 32 V3; they are to be confirmed on the board before a radio is driven.

use im_relay::config::Record;

pub const NO_LED: u8 = 255;

pub struct Profile {
    pub name: &'static str,
    pub led_pin: u8,
    pub led_active_low: bool,
    /// The board carries a LoRa chip.
    pub lora: bool,
}

/// The choices for a chip that has more than one kind of board, or none for the other chips.
pub fn choices(chip: &str) -> &'static [Profile] {
    const S3: [Profile; 2] = [
        Profile {
            name: "Heltec WiFi LoRa 32 V3 or compatible (Ulegqin ESP32 V3 LoRa, SX1262, OLED)",
            led_pin: 35,
            led_active_low: false,
            lora: true,
        },
        Profile {
            name: "Another ESP32-S3 board (no status light)",
            led_pin: NO_LED,
            led_active_low: false,
            lora: false,
        },
    ];
    if chip == "esp32s3" {
        &S3
    } else {
        &[]
    }
}

/// The record with the status light of the chosen profile, unless the owner named a pin in
/// relay.conf. A chip with choices and no choice gives nothing: the flasher does not go on. LoRa
/// settings for a board without a LoRa chip are refused rather than written.
pub fn apply(
    chip: &str,
    choice: Option<usize>,
    owner_set_led: bool,
    record: &mut Record,
) -> Result<(), String> {
    let list = choices(chip);
    if list.is_empty() {
        return match record.lora {
            Some(_) => Err(
                "relay.conf asks for LoRa, but this chip has no known LoRa board profile".into(),
            ),
            None => Ok(()),
        };
    }
    let Some(profile) = choice.and_then(|n| list.get(n)) else {
        return Err("Choose which board this is.".into());
    };
    if record.lora.is_some() && !profile.lora {
        return Err(
            "relay.conf asks for LoRa, but the chosen board profile has no LoRa chip.".into(),
        );
    }
    if !owner_set_led {
        record.led_pin = profile.led_pin;
        record.led_active_low = profile.led_active_low;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_s3_needs_a_choice_and_never_keeps_the_pin_of_the_c3() {
        let mut r = Record::default();
        assert_eq!(r.led_pin, 8);
        assert!(apply("esp32s3", None, false, &mut r).is_err());
        assert!(apply("esp32s3", Some(0), false, &mut r).is_ok());
        assert_eq!((r.led_pin, r.led_active_low), (35, false));
        assert!(apply("esp32s3", Some(1), false, &mut r).is_ok());
        assert_eq!(r.led_pin, NO_LED);
        // The owner's own pin wins, other chips are left alone.
        let mut own = Record {
            led_pin: 2,
            ..Record::default()
        };
        assert!(apply("esp32s3", Some(1), true, &mut own).is_ok());
        assert_eq!(own.led_pin, 2);
        let mut c3 = Record::default();
        assert!(apply("esp32c3", None, false, &mut c3).is_ok());
        assert_eq!(c3.led_pin, 8);
        // LoRa only for a board that has the chip
        let lora = Some(im_relay::config::Lora {
            country: *b"AT",
            gain_dbi_x10: 0,
        });
        let mut want = Record {
            lora,
            ..Record::default()
        };
        assert!(apply("esp32c3", None, false, &mut want).is_err());
        assert!(apply("esp32s3", Some(1), false, &mut want).is_err());
        assert!(apply("esp32s3", Some(0), false, &mut want).is_ok());
    }
}
