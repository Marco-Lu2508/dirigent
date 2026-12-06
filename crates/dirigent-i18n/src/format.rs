//! Locale-aware dates and numbers (ADR 0005, D6).
//!
//! Pure Rust, so it compiles for `wasm32` and runs without a browser. The browser UI formats through `Intl`
//! and takes its tag from here; the server only writes ISO 8601 (`format_iso_date`).
//! An unknown tag falls back to English.

use crate::Locale;

/// A calendar date in the proleptic Gregorian calendar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CalendarDate {
    /// The year, for example `2026`.
    pub year: i32,
    /// The month, `1` to `12`.
    pub month: u8,
    /// The day of the month, `1` to `31`.
    pub day: u8,
}

/// Formats a date for the language `tag` as its short numeric form.
///
/// English, Spanish, French, Portuguese and Arabic write day/month/year, German writes `7.12.2026`, Japanese and
/// both Chinese variants write year/month/day, and Korean writes `2026. 12. 07.`.
#[must_use]
pub fn format_date(tag: &str, date: CalendarDate) -> String {
    let CalendarDate { year, month, day } = date;
    match Locale::parse(tag).unwrap_or(Locale::En) {
        Locale::En | Locale::Es | Locale::Fr | Locale::Pt | Locale::Ar => {
            format!("{day:02}/{month:02}/{year}")
        }
        Locale::De => format!("{day}.{month}.{year}"),
        Locale::Ja | Locale::ZhHans | Locale::ZhHant => format!("{year}/{month:02}/{day:02}"),
        Locale::Ko => format!("{year}. {month:02}. {day:02}."),
    }
}

/// Formats a date as ISO 8601 (`2026-12-07`). Used by the server, whatever the user's language.
#[must_use]
pub fn format_iso_date(date: CalendarDate) -> String {
    let CalendarDate { year, month, day } = date;
    format!("{year:04}-{month:02}-{day:02}")
}

/// Formats an integer for the language `tag` with thousands grouping.
///
/// The grouping separator is `,` for English, Japanese, Korean, Chinese and Arabic, `.` for German, Spanish and
/// Portuguese, and a narrow no-break space for French. Digits are always ASCII.
#[must_use]
pub fn format_number(tag: &str, n: i64) -> String {
    let separator = match Locale::parse(tag).unwrap_or(Locale::En) {
        Locale::De | Locale::Es | Locale::Pt => ".",
        Locale::Fr => "\u{202F}",
        _ => ",",
    };
    let digits = n.unsigned_abs().to_string();
    let grouped = group_digits(&digits, separator);
    if n < 0 { format!("-{grouped}") } else { grouped }
}

/// Inserts `separator` between groups of three digits, counting from the right.
fn group_digits(digits: &str, separator: &str) -> String {
    let len = digits.len();
    let mut out = String::with_capacity(len + len / 3 * separator.len());
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (len - i).is_multiple_of(3) {
            out.push_str(separator);
        }
        out.push(c);
    }
    out
}
