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
///
/// The bundled files use a deliberately tiny subset of TOML: blank lines, `#` comments, one `[status]` header and
/// `"key" = "value"` lines whose strings carry no backslash. A full TOML parser (with the `config` and `toml_parser`
/// crates behind it) would add about 40 KiB of WebAssembly to the browser bundle for that, so this reads the subset
/// itself and rejects anything else as malformed. `tests/catalogue.rs` parses every bundled file with it.
fn parse_table(locale: Locale, source: &str) -> Result<BTreeMap<String, String>, I18nError> {
    let malformed = I18nError::Malformed(locale.tag());
    let mut messages = BTreeMap::new();
    let mut in_status = false;
    for line in source.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(header) = line.strip_prefix('[') {
            if header.strip_suffix(']') != Some(STATUS_TABLE) {
                return Err(malformed);
            }
            in_status = true;
            continue;
        }
        let (key, value) = line.split_once('=').ok_or(malformed)?;
        let (key, value) = (unquote(key.trim()).ok_or(malformed)?, unquote(value.trim()).ok_or(malformed)?);
        if in_status {
            continue;
        }
        if messages.insert(key.to_owned(), value.to_owned()).is_some() {
            return Err(malformed);
        }
    }
    Ok(messages)
}

/// The text between a pair of double quotes, or `None` when the text is not one plain quoted string: no escapes and
/// no further quote inside.
fn unquote(text: &str) -> Option<&str> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    (!inner.contains(['"', '\\'])).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hand-written reader gives exactly what a full TOML parser gives for every bundled file: the same keys with
    /// the same texts, and the `[status]` table left out.
    #[test]
    fn the_small_reader_agrees_with_a_full_toml_parser_on_every_bundled_file() {
        for (locale, source) in SOURCES {
            let ours = parse_table(locale, source).expect("bundled file parses");
            let full: toml::Table = toml::from_str(source).expect("valid toml");
            let expected: BTreeMap<String, String> = full
                .into_iter()
                .filter(|(key, _)| key != STATUS_TABLE)
                .map(|(key, value)| (key, value.as_str().expect("string value").to_owned()))
                .collect();
            assert_eq!(ours, expected, "{} differs", locale.tag());
        }
    }

    /// Anything outside the subset is refused, never half-read.
    #[test]
    fn input_outside_the_subset_is_malformed() {
        for bad in [
            "\"a\" = \"b\\n\"",
            "\"a\" = 'b'",
            "a = \"b\"",
            "\"a\" \"b\"",
            "\"a\" = \"b\"\n\"a\" = \"c\"",
            "[other]\n\"a\" = \"b\"",
            "\"a\" = \"b\" # trailing",
            "\"a\" = \"he said \"hi\"\"",
            "\"a\" = \"\"\"multi\"\"\"",
        ] {
            assert_eq!(parse_table(Locale::En, bad), Err(I18nError::Malformed("en")), "accepted: {bad:?}");
        }
    }

    /// Comments, blank lines and the status table are skipped; the status keys are not messages.
    #[test]
    fn comments_blank_lines_and_the_status_table_are_skipped() {
        let source = "# c\n\n\"a\" = \"b\"\n  \"c\" = \"d e\"  \n[status]\n\"a\" = \"draft\"\n";
        let table = parse_table(Locale::En, source).expect("parses");
        assert_eq!(table.len(), 2);
        assert_eq!(table.get("a").map(String::as_str), Some("b"));
        assert_eq!(table.get("c").map(String::as_str), Some("d e"));
    }
}
