//! The string catalogue of `i18n/*.json`, compiled into the program.

use std::collections::HashMap;

const EN: &str = include_str!("../../../i18n/en.json");
const DE: &str = include_str!("../../../i18n/de.json");
const ES: &str = include_str!("../../../i18n/es.json");
const FR: &str = include_str!("../../../i18n/fr.json");
const IT: &str = include_str!("../../../i18n/it.json");
const TR: &str = include_str!("../../../i18n/tr.json");
const RU: &str = include_str!("../../../i18n/ru.json");
const PT: &str = include_str!("../../../i18n/pt.json");
const PL: &str = include_str!("../../../i18n/pl.json");
const NL: &str = include_str!("../../../i18n/nl.json");
const ZH: &str = include_str!("../../../i18n/zh.json");
const JA: &str = include_str!("../../../i18n/ja.json");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lang {
    En,
    De,
    Es,
    Fr,
    It,
    Tr,
    Ru,
    Pt,
    Pl,
    Nl,
    Zh,
    Ja,
}

impl Lang {
    /// From a locale such as `de_DE.UTF-8`, `de-AT` or `en_US`; English when
    /// unknown.
    pub fn from_locale(locale: &str) -> Self {
        let base = locale
            .split(['_', '-', '.', '@'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        match base.as_str() {
            "de" => Self::De,
            "es" => Self::Es,
            "fr" => Self::Fr,
            "it" => Self::It,
            "tr" => Self::Tr,
            "ru" => Self::Ru,
            "pt" => Self::Pt,
            "pl" => Self::Pl,
            "nl" => Self::Nl,
            "zh" => Self::Zh,
            "ja" => Self::Ja,
            _ => Self::En,
        }
    }

    /// The system language from the usual environment variables.
    pub fn from_env() -> Self {
        for name in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
            if let Ok(value) = std::env::var(name) {
                if !value.is_empty() && value != "C" && value != "POSIX" {
                    return Self::from_locale(&value);
                }
            }
        }
        Self::En
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct ParseError(pub usize);

/// Parses a flat JSON object of strings (the only shape the catalogue has).
pub fn parse(source: &str) -> Result<HashMap<String, String>, ParseError> {
    let bytes = source.as_bytes();
    let mut at = 0;
    let mut out = HashMap::new();
    let skip = |at: &mut usize| {
        while *at < bytes.len() && bytes[*at].is_ascii_whitespace() {
            *at += 1;
        }
    };
    skip(&mut at);
    if bytes.get(at) != Some(&b'{') {
        return Err(ParseError(at));
    }
    at += 1;
    skip(&mut at);
    if bytes.get(at) == Some(&b'}') {
        at += 1;
    } else {
        loop {
            skip(&mut at);
            if bytes.get(at) != Some(&b'"') {
                return Err(ParseError(at));
            }
            let key = string(source, &mut at)?;
            skip(&mut at);
            if bytes.get(at) != Some(&b':') {
                return Err(ParseError(at));
            }
            at += 1;
            skip(&mut at);
            if bytes.get(at) != Some(&b'"') {
                return Err(ParseError(at));
            }
            let value = string(source, &mut at)?;
            if out.insert(key, value).is_some() {
                return Err(ParseError(at));
            }
            skip(&mut at);
            match bytes.get(at) {
                Some(b',') => at += 1,
                Some(b'}') => {
                    at += 1;
                    break;
                }
                _ => return Err(ParseError(at)),
            }
        }
    }
    skip(&mut at);
    if at != bytes.len() {
        return Err(ParseError(at));
    }
    Ok(out)
}

fn string(source: &str, at: &mut usize) -> Result<String, ParseError> {
    let bytes = source.as_bytes();
    *at += 1;
    let mut out = String::new();
    loop {
        let start = *at;
        while *at < bytes.len() && bytes[*at] != b'"' && bytes[*at] != b'\\' {
            *at += 1;
        }
        out.push_str(&source[start..*at]);
        match bytes.get(*at) {
            Some(b'"') => {
                *at += 1;
                return Ok(out);
            }
            Some(b'\\') => {
                let escape = *bytes.get(*at + 1).ok_or(ParseError(*at))?;
                *at += 2;
                match escape {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let hex = source.get(*at..*at + 4).ok_or(ParseError(*at))?;
                        let code = u32::from_str_radix(hex, 16).map_err(|_| ParseError(*at))?;
                        out.push(char::from_u32(code).ok_or(ParseError(*at))?);
                        *at += 4;
                    }
                    _ => return Err(ParseError(*at)),
                }
            }
            _ => return Err(ParseError(*at)),
        }
    }
}

pub struct Text {
    lang: Lang,
    table: HashMap<String, String>,
    fallback: HashMap<String, String>,
}

impl Text {
    pub fn new(lang: Lang) -> Self {
        let en = parse(EN).expect("en.json is valid");
        let table = match lang {
            Lang::En => en.clone(),
            Lang::De => parse(DE).expect("de.json is valid"),
            Lang::Es => parse(ES).expect("es.json is valid"),
            Lang::Fr => parse(FR).expect("fr.json is valid"),
            Lang::It => parse(IT).expect("it.json is valid"),
            Lang::Tr => parse(TR).expect("tr.json is valid"),
            Lang::Ru => parse(RU).expect("ru.json is valid"),
            Lang::Pt => parse(PT).expect("pt.json is valid"),
            Lang::Pl => parse(PL).expect("pl.json is valid"),
            Lang::Nl => parse(NL).expect("nl.json is valid"),
            Lang::Zh => parse(ZH).expect("zh.json is valid"),
            Lang::Ja => parse(JA).expect("ja.json is valid"),
        };
        Self {
            lang,
            table,
            fallback: en,
        }
    }

    pub fn lang(&self) -> Lang {
        self.lang
    }

    /// The text for `key`, the English one if the language lacks it, the key
    /// itself if nobody has it (so a missing text is visible, not blank).
    pub fn get<'a>(&'a self, key: &'a str) -> &'a str {
        self.table
            .get(key)
            .or_else(|| self.fallback.get(key))
            .map_or(key, String::as_str)
    }

    /// `get` with `{name}` placeholders replaced.
    pub fn format(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut text = self.get(key).to_owned();
        for (name, value) in args {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.fallback.keys().map(String::as_str)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_catalogues_parse_and_have_the_same_keys() {
        let en = parse(EN).unwrap();
        assert!(en.len() >= 50);
        let mut a: Vec<_> = en.keys().collect();
        a.sort();
        for other in [DE, ES, FR, IT, TR, RU, PT, PL, NL, ZH, JA] {
            let table = parse(other).unwrap();
            let mut b: Vec<_> = table.keys().collect();
            b.sort();
            assert_eq!(a, b);
        }
    }

    #[test]
    fn placeholders_are_filled_and_missing_keys_stay_visible() {
        let text = Text::new(Lang::De);
        assert_eq!(
            text.format("simple.add.done", &[("name", "Berit")]),
            "Berit wurde hinzugefügt."
        );
        assert_eq!(text.get("simple.nope"), "simple.nope");
        assert_eq!(Text::new(Lang::En).get("simple.welcome.start"), "Start");
        assert_eq!(text.get("simple.welcome.start"), "Los geht's");
    }

    #[test]
    fn the_language_follows_the_locale() {
        assert_eq!(Lang::from_locale("de_DE.UTF-8"), Lang::De);
        assert_eq!(Lang::from_locale("de-AT"), Lang::De);
        assert_eq!(Lang::from_locale("en_US"), Lang::En);
        assert_eq!(Lang::from_locale("fr_FR"), Lang::Fr);
        assert_eq!(Lang::from_locale("tr-TR"), Lang::Tr);
        assert_eq!(Lang::from_locale("zh_CN.UTF-8"), Lang::Zh);
        assert_eq!(Lang::from_locale("sv_SE"), Lang::En);
        assert_eq!(Lang::from_locale(""), Lang::En);
    }

    #[test]
    fn the_parser_is_strict() {
        assert_eq!(parse(r#"{"a":"b\u00e4\n"}"#).unwrap()["a"], "bä\n");
        for bad in [
            "",
            "{",
            r#"{"a"}"#,
            r#"{"a":1}"#,
            r#"{"a":"b",}"#,
            r#"{"a":"b"} x"#,
            r#"{"a":"b","a":"c"}"#,
            r#"{"a":"\q"}"#,
            r#"{"a":"\u12"}"#,
            r#"["a"]"#,
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }
}
