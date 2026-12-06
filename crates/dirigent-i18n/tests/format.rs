//! Locale-aware dates and numbers (PFL4, ADR 0005 D6).
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_i18n::{CalendarDate, format_date, format_iso_date, format_number};

const DATE: CalendarDate = CalendarDate { year: 2026, month: 12, day: 7 };

#[test]
fn format_date_per_tag() {
    let table = [
        ("en", "07/12/2026"),
        ("de", "7.12.2026"),
        ("ar", "07/12/2026"),
        ("es", "07/12/2026"),
        ("fr", "07/12/2026"),
        ("pt", "07/12/2026"),
        ("ja", "2026/12/07"),
        ("zh-Hans", "2026/12/07"),
        ("zh-Hant", "2026/12/07"),
        ("ko", "2026. 12. 07."),
        ("xx", "07/12/2026"),
    ];
    for (tag, expected) in table {
        assert_eq!(format_date(tag, DATE), expected, "tag {tag}");
    }
}

#[test]
fn format_date_iso_for_server() {
    assert_eq!(format_iso_date(DATE), "2026-12-07");
    let early = CalendarDate { year: 987, month: 1, day: 2 };
    assert_eq!(format_iso_date(early), "0987-01-02");
}

#[test]
fn format_number_per_tag() {
    let table = [
        ("en", "1,234,567"),
        ("de", "1.234.567"),
        ("fr", "1\u{202F}234\u{202F}567"),
        ("es", "1.234.567"),
        ("ja", "1,234,567"),
        ("ar", "1,234,567"),
    ];
    for (tag, expected) in table {
        assert_eq!(format_number(tag, 1_234_567), expected, "tag {tag}");
    }
}

#[test]
fn format_number_small_and_negative() {
    assert_eq!(format_number("en", 0), "0");
    assert_eq!(format_number("en", 999), "999");
    assert_eq!(format_number("de", 1000), "1.000");
    assert_eq!(format_number("en", -1234), "-1,234");
    assert_eq!(format_number("en", i64::MIN), "-9,223,372,036,854,775,808");
}
