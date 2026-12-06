//! Parsing and indexing of the bundled locale files.

use std::collections::{BTreeMap, HashMap};

use crate::{I18nError, Locale};

/// Name of the table that holds the review status of each key (ADR 0005, D4). It is not a message.
const STATUS_TABLE: &str = "status";

/// The bundled catalogue files, one per supported language (ADR 0005, D1).
const SOURCES: [(Locale, &str); 10] = [
    (Locale::En, include_str!("../locales/en.toml")),
    (Locale::De, include_str!("../locales/de.toml")),
    (Locale::Es, include_str!("../locales/es.toml")),
    (Locale::Fr, include_str!("../locales/fr.toml")),
    (Locale::Pt, include_str!("../locales/pt.toml")),
    (Locale::Ja, include_str!("../locales/ja.toml")),
    (Locale::Ko, include_str!("../locales/ko.toml")),
    (Locale::ZhHans, include_str!("../locales/zh-Hans.toml")),
    (Locale::ZhHant, include_str!("../locales/zh-Hant.toml")),
    (Locale::Ar, include_str!("../locales/ar.toml")),
];

/// The indexed messages of all ten languages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalogue {
    tables: HashMap<Locale, BTreeMap<String, String>>,
}

impl Catalogue {
    /// Parses the ten bundled files and indexes their messages.
    ///
    /// Fails only when a bundled file is malformed; the test suite guarantees that none is.
    ///
    /// # Errors
    ///
    /// Returns [`I18nError::Malformed`] with the tag of the first file that does not parse.
    pub fn load() -> Result<Self, I18nError> {
        let mut tables = HashMap::with_capacity(SOURCES.len());
        for (locale, source) in SOURCES {
            tables.insert(locale, parse_table(locale, source)?);
        }
        Ok(Self { tables })
    }

    /// Number of languages indexed.
    #[must_use]
    pub fn language_count(&self) -> usize {
        self.tables.len()
    }

    /// Number of message keys one language carries.
    #[must_use]
    pub fn key_count(&self, locale: Locale) -> usize {
        self.tables.get(&locale).map_or(0, BTreeMap::len)
    }

    /// Returns the message of `key` in `locale`, or `None` when that language does not carry the key.
    #[must_use]
    pub fn get(&self, locale: Locale, key: &str) -> Option<&str> {
        self.tables.get(&locale)?.get(key).map(String::as_str)
    }
}

/// Parses one bundled file into its flat message map, skipping the `[status]` table.
fn parse_table(locale: Locale, source: &str) -> Result<BTreeMap<String, String>, I18nError> {
    let malformed = I18nError::Malformed(locale.tag());
    let table: toml::Table = toml::from_str(source).map_err(|_| malformed)?;
    let mut messages = BTreeMap::new();
    for (key, value) in table {
        if key == STATUS_TABLE {
            continue;
        }
        let text = value.as_str().ok_or(malformed)?;
        messages.insert(key, text.to_owned());
    }
    Ok(messages)
}
