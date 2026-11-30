//! Timestamps as agents write them, turned into milliseconds since the Unix epoch.

use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// Parses an RFC 3339 timestamp (`2026-03-01T10:00:00.123Z`, `2026-03-01T11:00:00+01:00`).
#[must_use]
pub fn parse_rfc3339_ms(text: &str) -> Option<i64> {
    let parsed = OffsetDateTime::parse(text.trim(), &Rfc3339).ok()?;
    i64::try_from(parsed.unix_timestamp_nanos() / 1_000_000).ok()
}

/// A JSON value as a timestamp: an RFC 3339 string, or a number of seconds (below 10^11) or milliseconds.
#[must_use]
pub fn value_ms(value: &serde_json::Value) -> Option<i64> {
    match value {
        serde_json::Value::String(text) => parse_rfc3339_ms(text),
        serde_json::Value::Number(number) => {
            let raw = number.as_f64()?;
            if !raw.is_finite() || raw < 0.0 {
                return None;
            }
            let ms = if raw < 1e11 { raw * 1000.0 } else { raw };
            // INVARIANT: the range check below keeps the cast in range; fractions of a millisecond are dropped.
            #[allow(clippy::cast_possible_truncation)]
            let whole = ms as i64;
            (ms < 9.0e15).then_some(whole)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc3339_with_fraction_and_offset() {
        assert_eq!(parse_rfc3339_ms("1970-01-01T00:00:01.250Z"), Some(1250));
        assert_eq!(parse_rfc3339_ms("1970-01-01T01:00:00+01:00"), Some(0));
        assert_eq!(parse_rfc3339_ms("yesterday"), None);
        assert_eq!(parse_rfc3339_ms(""), None);
    }

    #[test]
    fn numbers_are_seconds_or_milliseconds() {
        assert_eq!(value_ms(&serde_json::json!(1_772_359_200)), Some(1_772_359_200_000));
        assert_eq!(value_ms(&serde_json::json!(1_772_359_200_123_i64)), Some(1_772_359_200_123));
        assert_eq!(value_ms(&serde_json::json!(1_780_980_974.5)), Some(1_780_980_974_500));
        assert_eq!(value_ms(&serde_json::json!(-1)), None);
        assert_eq!(value_ms(&serde_json::json!(null)), None);
    }
}
