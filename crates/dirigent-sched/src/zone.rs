//! Time zones: IANA name resolution and the DST gap and overlap rules for local times.

use chrono::{DateTime, Duration, LocalResult, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;

use crate::SchedError;

/// Resolves an IANA zone name such as `Europe/Berlin` or `UTC`.
///
/// Only the `Area/Location` form and `UTC` are accepted. Legacy tzdb names that look like offset shorthands (`CET`,
/// `EST`, `GMT+1`), offsets (`+01:00`), empty strings and unknown names are refused with
/// [`SchedError::InvalidZone`].
pub fn resolve_zone(name: &str) -> Result<Tz, SchedError> {
    let invalid = || SchedError::InvalidZone(name.to_owned());
    if name.is_empty() || name != name.trim() {
        return Err(invalid());
    }
    if name != "UTC" && !name.contains('/') {
        return Err(invalid());
    }
    name.parse::<Tz>().map_err(|_| invalid())
}

/// Converts a local wall-clock time in `zone` to a UTC instant, applying the D3 rules.
///
/// - A local time in a spring gap (it does not exist) maps to the first instant after the gap: the UTC instant at
///   which the wall clock jumps past the missing time.
/// - A local time in an autumn overlap (it occurs twice) maps to its first occurrence.
/// - Any other local time maps to its single instant.
///
/// Returns `None` only if the search for the gap end leaves the representable range.
#[must_use]
pub fn local_to_utc(local: NaiveDateTime, zone: Tz) -> Option<DateTime<Utc>> {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(dt) => Some(dt.with_timezone(&Utc)),
        LocalResult::Ambiguous(first, _second) => Some(first.with_timezone(&Utc)),
        LocalResult::None => first_instant_after_gap(local, zone),
    }
}

/// Finds the smallest UTC instant whose wall-clock time in `zone` is at or after `local`.
///
/// Inside a spring gap the wall clock is monotone in UTC, so bisection finds the exact transition instant.
fn first_instant_after_gap(local: NaiveDateTime, zone: Tz) -> Option<DateTime<Utc>> {
    // A gap is shorter than a day, so the transition lies within one day either side of `local` read as UTC.
    let mut lo = local.and_utc().checked_sub_signed(Duration::days(1))?;
    let mut hi = local.and_utc().checked_add_signed(Duration::days(1))?;
    let reaches = |t: DateTime<Utc>| t.with_timezone(&zone).naive_local() >= local;
    if !reaches(hi) || reaches(lo) {
        return None;
    }
    while (hi - lo) > Duration::seconds(1) {
        let mid = lo + (hi - lo) / 2;
        if reaches(mid) {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    Some(hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    #[test]
    fn resolves_iana_names_only() {
        assert!(resolve_zone("Europe/Berlin").is_ok());
        assert!(matches!(resolve_zone("CET"), Err(SchedError::InvalidZone(_))));
        assert!(matches!(resolve_zone(""), Err(SchedError::InvalidZone(_))));
        assert!(matches!(resolve_zone("Mars/Olympus"), Err(SchedError::InvalidZone(_))));
    }

    #[test]
    fn gap_maps_to_first_instant_after_gap() {
        let local =
            NaiveDate::from_ymd_opt(2027, 3, 28).and_then(|d| d.and_hms_opt(2, 30, 0)).expect("valid");
        let zone: Tz = "Europe/Berlin".parse().expect("zone");
        let utc = local_to_utc(local, zone).expect("gap resolves");
        assert_eq!(utc.to_rfc3339(), "2027-03-28T01:00:00+00:00");
    }

    #[test]
    fn overlap_maps_to_first_occurrence() {
        let local =
            NaiveDate::from_ymd_opt(2027, 10, 31).and_then(|d| d.and_hms_opt(2, 30, 0)).expect("valid");
        let zone: Tz = "Europe/Berlin".parse().expect("zone");
        let utc = local_to_utc(local, zone).expect("overlap resolves");
        assert_eq!(utc.to_rfc3339(), "2027-10-31T00:30:00+00:00");
    }
}
