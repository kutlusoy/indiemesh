//! Radio rules of a country for raw LoRa (IM-Radio: LoRa). A table that is looked up offline by the
//! ISO 3166-1 code the owner chooses: nothing is derived from the language, the IP address or a
//! position. A country without an entry has no profile and does not borrow one of a similar
//! region. Every entry carries its sources and the day somebody checked them against the
//! regulation; an entry nobody has checked (`checked: None`) does not allow a transmission in a
//! release. The table is no legal advice: the owner stays responsible for the rules that apply
//! where the board runs.

/// One sub-band: where it lies, how much of the time a station may transmit in it (parts per
/// thousand, 1000 = no limit) and the largest effective radiated power (tenths of dBm).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Band {
    pub from_hz: u32,
    pub to_hz: u32,
    pub duty_permille: u16,
    pub erp_dbm_x10: i16,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Profile {
    pub name: &'static str,
    pub bands: &'static [Band],
    pub source: &'static str,
    /// The day the entry was checked against the regulation (`YYYY-MM-DD`); `None`: not checked.
    pub checked: Option<&'static str>,
}

const fn band(from_khz: u32, to_khz: u32, duty_permille: u16, erp_dbm_x10: i16) -> Band {
    Band {
        from_hz: from_khz * 1000,
        to_hz: to_khz * 1000,
        duty_permille,
        erp_dbm_x10,
    }
}

/// 25 mW ERP is 14.0 dBm, 500 mW is 27.0 dBm.
pub static EU868: Profile = Profile {
    name: "EU868",
    bands: &[
        band(863_000, 865_000, 1, 140),
        band(865_000, 868_000, 10, 140),
        band(868_000, 868_600, 10, 140),
        band(868_700, 869_200, 1, 140),
        band(869_400, 869_650, 100, 270),
        band(869_700, 870_000, 10, 140),
    ],
    source: "EU implementing decision 2025/105 and ETSI EN 300 220, from memory of the table, not read for this entry",
    checked: None,
};

/// The profile of a country, or none. Only countries whose rules were looked at are in the table;
/// the others are added one by one with their own source.
pub fn profile(country: &str) -> Option<&'static Profile> {
    match country.to_ascii_uppercase().as_str() {
        "AT" | "DE" | "CH" | "TR" => Some(&EU868),
        _ => None,
    }
}

impl Profile {
    /// The sub-band that holds the whole occupied bandwidth around `frequency_hz`.
    pub fn band_for(&self, frequency_hz: u32, bandwidth_hz: u32) -> Option<&Band> {
        let low = frequency_hz.checked_sub(bandwidth_hz / 2)?;
        let high = frequency_hz.checked_add(bandwidth_hz / 2)?;
        self.bands
            .iter()
            .find(|b| low >= b.from_hz && high <= b.to_hz)
    }
}

impl Band {
    /// The largest conducted power at the antenna port, in tenths of dBm, for an antenna of
    /// `gain_dbi_x10` (tenths of dBi): an ERP limit is the EIRP limit less 2.15 dB.
    pub fn conducted_limit_x10(&self, gain_dbi_x10: i16) -> i16 {
        // 2.15 dB, taken as 2.1: rounded against the owner
        self.erp_dbm_x10 + 21 - gain_dbi_x10
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_countries_have_a_profile_and_none_is_borrowed() {
        assert_eq!(profile("at"), Some(&EU868));
        assert_eq!(profile("DE"), Some(&EU868));
        for other in ["US", "AU", "IN", "JP", "KR", "FR", "", "XX"] {
            assert!(profile(other).is_none(), "{other}");
        }
    }

    #[test]
    fn the_whole_channel_must_lie_inside_one_sub_band() {
        let p = &EU868;
        // 868.1 MHz with 125 kHz: 868.0375 to 868.1625, inside 868.0 to 868.6
        assert_eq!(p.band_for(868_100_000, 125_000).unwrap().duty_permille, 10);
        // 868.65 is in the gap between two sub-bands
        assert!(p.band_for(868_650_000, 125_000).is_none());
        // 868.55 with 125 kHz reaches 868.6125, over the edge
        assert!(p.band_for(868_550_000, 125_000).is_none());
        assert!(p.band_for(915_000_000, 125_000).is_none());
        assert_eq!(p.band_for(869_525_000, 125_000).unwrap().duty_permille, 100);
    }

    #[test]
    fn the_power_limit_takes_the_antenna_into_account() {
        let b = EU868.band_for(868_100_000, 125_000).unwrap();
        // 14.0 dBm ERP is 16.1 dBm EIRP: a 2 dBi antenna leaves 14.1 dBm at the port
        assert_eq!(b.conducted_limit_x10(20), 141);
        assert!(b.conducted_limit_x10(0) > b.conducted_limit_x10(50));
    }

    #[test]
    fn an_entry_that_nobody_checked_says_so() {
        assert!(EU868.checked.is_none());
    }
}
