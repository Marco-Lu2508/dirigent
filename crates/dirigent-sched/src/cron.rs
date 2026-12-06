//! Cron expressions: parsing of the five-field syntax and next-run computation.
//!
//! Parsing and next-run computation are pure functions: no function here reads the clock. The next occurrence is
//! computed by `croner` in the automation's time zone; `croner` applies the DST gap and overlap rules of D3 itself
//! (a fixed-time job in a spring gap fires at the first instant after the gap, and in an autumn overlap it fires once,
//! on the first occurrence).

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use croner::Cron;
use croner::parser::{CronParser, Seconds, Year};

use crate::SchedError;

/// A parsed five-field cron expression (minute hour day month weekday).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronSchedule {
    inner: Cron,
}

/// Parses a five-field standard cron expression.
///
/// Aliases such as `@daily`, expressions with a seconds field (six fields), and expressions with any other field count
/// are refused with [`SchedError::InvalidCron`].
pub fn parse(expr: &str) -> Result<CronSchedule, SchedError> {
    let trimmed = expr.trim();
    if trimmed.contains('@') {
        return Err(SchedError::InvalidCron(format!(
            "aliases are not supported, use five fields: {trimmed}"
        )));
    }
    let fields = trimmed.split_whitespace().count();
    if fields != 5 {
        return Err(SchedError::InvalidCron(format!(
            "expected 5 fields (minute hour day month weekday), found {fields}"
        )));
    }
    let parser = CronParser::builder().seconds(Seconds::Disallowed).year(Year::Disallowed).build();
    parser
        .parse(trimmed)
        .map(|inner| CronSchedule { inner })
        .map_err(|err| SchedError::InvalidCron(err.to_string()))
}

/// Returns the first occurrence strictly after `after`, evaluated in `zone`.
///
/// Returns `None` when the expression never fires (for example `0 0 31 2 *`).
#[must_use]
pub fn next_after(s: &CronSchedule, after: DateTime<Utc>, zone: Tz) -> Option<DateTime<Utc>> {
    let start = after.with_timezone(&zone);
    s.inner.find_next_occurrence(&start, false).ok().map(|next| next.with_timezone(&Utc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_five_fields() {
        assert!(parse("*/15 * * * *").is_ok());
    }

    #[test]
    fn rejects_four_fields() {
        assert!(matches!(parse("0 0 * *"), Err(SchedError::InvalidCron(_))));
    }

    #[test]
    fn rejects_six_fields() {
        assert!(matches!(parse("* * * * * *"), Err(SchedError::InvalidCron(_))));
    }

    #[test]
    fn rejects_alias() {
        assert!(matches!(parse("@daily"), Err(SchedError::InvalidCron(_))));
    }
}
