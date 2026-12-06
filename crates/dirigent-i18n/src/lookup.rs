//! Locale tags and the `t` lookup with English fallback (ADR 0005, D2).

use std::sync::{Mutex, OnceLock};

use crate::{Catalogue, I18nError};

/// The ten interface languages of ADR 0005.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Locale {
    /// English, the source of truth.
    En,
    /// German.
    De,
    /// Spanish.
    Es,
    /// French.
    Fr,
    /// Portuguese.
    Pt,
    /// Japanese.
    Ja,
    /// Korean.
    Ko,
    /// Simplified Chinese.
    ZhHans,
    /// Traditional Chinese.
    ZhHant,
    /// Arabic, right to left.
    Ar,
}

impl Locale {
    /// Parses one of the ten supported tags.
    ///
    /// # Errors
    ///
    /// Returns [`I18nError::UnknownLocale`] for any other input. The input is not echoed.
    pub fn parse(tag: &str) -> Result<Self, I18nError> {
        match tag {
            "en" => Ok(Self::En),
            "de" => Ok(Self::De),
            "es" => Ok(Self::Es),
            "fr" => Ok(Self::Fr),
            "pt" => Ok(Self::Pt),
            "ja" => Ok(Self::Ja),
            "ko" => Ok(Self::Ko),
            "zh-Hans" => Ok(Self::ZhHans),
            "zh-Hant" => Ok(Self::ZhHant),
            "ar" => Ok(Self::Ar),
            _ => Err(I18nError::UnknownLocale),
        }
    }

    /// The tag of the language, as used in file names and the `lang` attribute.
    #[must_use]
    pub const fn tag(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::De => "de",
            Self::Es => "es",
            Self::Fr => "fr",
            Self::Pt => "pt",
            Self::Ja => "ja",
            Self::Ko => "ko",
            Self::ZhHans => "zh-Hans",
            Self::ZhHant => "zh-Hant",
            Self::Ar => "ar",
        }
    }
}

/// The catalogue, parsed once at first use.
static CATALOGUE: OnceLock<Result<Catalogue, I18nError>> = OnceLock::new();

/// Pairs of (language, key) already reported as missing, so each is logged once.
static LOGGED: Mutex<Vec<(Locale, &'static str)>> = Mutex::new(Vec::new());

/// The parsed catalogue, or `None` when the bundled files failed to parse.
fn catalogue() -> Option<&'static Catalogue> {
    CATALOGUE.get_or_init(Catalogue::load).as_ref().ok()
}

/// Returns the message of `key` in `locale`.
///
/// A key the language does not carry falls back to English, and to `key` itself when English lacks it too.
/// In debug builds a missing key is reported once per language on standard error.
#[must_use]
pub fn t(locale: Locale, key: &'static str) -> &'static str {
    let Some(catalogue) = catalogue() else {
        return key;
    };
    if let Some(text) = catalogue.get(locale, key) {
        return text;
    }
    log_missing(locale, key);
    catalogue.get(Locale::En, key).unwrap_or(key)
}

/// Reports a key missing in `locale`, once per pair, in debug builds only.
fn log_missing(locale: Locale, key: &'static str) {
    if !cfg!(debug_assertions) {
        return;
    }
    let Ok(mut logged) = LOGGED.lock() else {
        return;
    };
    if logged.contains(&(locale, key)) {
        return;
    }
    logged.push((locale, key));
    eprintln!("dirigent-i18n: key missing in {}: {key}", locale.tag());
}
