//! PFL3 acceptance tests: the interface locale and the `lang` and `dir` attributes (P5 look plan, PFL3).
//!
//! The binary's `i18n` module is included by path, as the editor tests do. The functions under test are pure, so the
//! tests run natively under `cargo test`; the DOM write in `apply_html` is not covered here.

#![allow(dead_code, unused_imports)]
// Test-only file: the tests use assert helpers, not `unwrap` or `expect`.
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/i18n.rs"]
mod i18n;

mod i18n_ctx {
    use dirigent_i18n::Locale;

    use super::i18n::{html_attrs, locale_from_tag, tr_for};

    // Acceptance 1: locale `ar` gives `dir` = `rtl` and `lang` = `ar`.
    #[test]
    fn arabic_sets_rtl_and_lang_ar() {
        assert_eq!(html_attrs(locale_from_tag("ar")), ("ar", "rtl"));
    }

    // Acceptance 2: locale `de` gives `dir` = `ltr` and `lang` = `de`.
    #[test]
    fn german_sets_ltr_and_lang_de() {
        assert_eq!(html_attrs(locale_from_tag("de")), ("de", "ltr"));
    }

    // Acceptance 3: the message of a key in `ja` is the Japanese string.
    #[test]
    fn japanese_lookup_returns_the_ja_string() {
        assert_eq!(tr_for(Locale::Ja, "settings.docs.title"), "ドキュメント");
    }

    // A stored tag the catalogue does not know falls back to English.
    #[test]
    fn unknown_tag_falls_back_to_english() {
        assert_eq!(locale_from_tag("xx"), Locale::En);
        assert_eq!(html_attrs(locale_from_tag("xx")), ("en", "ltr"));
    }
}
