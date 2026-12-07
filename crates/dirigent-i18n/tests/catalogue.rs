//! Acceptance tests of the locale catalogue and lookup (PFL1, ADR 0005).

use dirigent_i18n::{Catalogue, I18nError, Locale, t};

const TAGS: [&str; 10] = ["en", "de", "es", "fr", "pt", "ja", "ko", "zh-Hans", "zh-Hant", "ar"];

const SEED_KEYS: [&str; 4] =
    ["app.title", "settings.docs.title", "settings.backup.title", "settings.update.title"];

#[test]
fn catalogue_indexes_ten_languages_and_thirteen_english_keys() {
    let catalogue = Catalogue::load().expect("bundled catalogues parse");
    assert_eq!(catalogue.language_count(), 10);
    assert_eq!(catalogue.key_count(Locale::En), 13);
    for key in SEED_KEYS {
        assert!(catalogue.get(Locale::En, key).is_some(), "en lacks {key}");
    }
}

#[test]
fn catalogue_every_supported_tag_parses_and_carries_the_seed_keys() {
    let catalogue = Catalogue::load().expect("bundled catalogues parse");
    for tag in TAGS {
        let locale = Locale::parse(tag).expect("supported tag");
        assert_eq!(locale.tag(), tag);
        for key in SEED_KEYS {
            assert!(catalogue.get(locale, key).is_some(), "{tag} lacks {key}");
        }
    }
}

#[test]
fn catalogue_unknown_tag_is_rejected_without_echo() {
    let err = Locale::parse("xx").expect_err("xx is not a supported tag");
    assert_eq!(err, I18nError::UnknownLocale);
    assert!(!err.to_string().contains("xx"));
}

#[test]
fn catalogue_lookup_returns_the_translation_for_a_present_key() {
    assert_eq!(t(Locale::En, "app.title"), "Dirigent");
    assert_eq!(t(Locale::De, "settings.docs.title"), "Dokumentation");
}

#[test]
fn catalogue_lookup_returns_the_key_itself_when_no_language_has_it() {
    assert_eq!(t(Locale::De, "missing.key"), "missing.key");
    assert_eq!(t(Locale::En, "missing.key"), "missing.key");
}
