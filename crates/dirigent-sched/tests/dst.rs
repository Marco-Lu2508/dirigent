//! Acceptance tests for CS2: time zone resolution and the DST gap and overlap rules.
#![allow(clippy::expect_used, clippy::panic)]

use chrono::{DateTime, NaiveDate, Utc};
use chrono_tz::Tz;
use dirigent_sched::SchedError;
use dirigent_sched::cron::{next_after, parse};
use dirigent_sched::zone::{local_to_utc, resolve_zone};

fn instant(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).expect("RFC 3339").with_timezone(&Utc)
}

fn berlin() -> Tz {
    resolve_zone("Europe/Berlin").expect("zone")
}

#[test]
fn test1_zone_resolution() {
    assert!(resolve_zone("Europe/Berlin").is_ok());
    assert!(matches!(resolve_zone("CET"), Err(SchedError::InvalidZone(_))));
    assert!(matches!(resolve_zone(""), Err(SchedError::InvalidZone(_))));
    assert!(matches!(resolve_zone("Mars/Olympus"), Err(SchedError::InvalidZone(_))));
}

#[test]
fn test2_spring_gap_fires_at_first_instant_after_gap() {
    let expr = parse("30 2 * * *").expect("cron");
    let local = NaiveDate::from_ymd_opt(2027, 3, 28).and_then(|d| d.and_hms_opt(2, 30, 0)).expect("valid");
    // The rule itself: the local 02:30 that does not exist maps to the transition instant.
    assert_eq!(local_to_utc(local, berlin()), Some(instant("2027-03-28T01:00:00Z")));
    // The cron layer: the job fires at 03:00 CEST, which is 01:00 UTC.
    let after = instant("2027-03-27T12:00:00Z");
    assert_eq!(next_after(&expr, after, berlin()), Some(instant("2027-03-28T01:00:00Z")));
}

#[test]
fn test3_autumn_overlap_fires_once_at_first_occurrence() {
    let expr = parse("30 2 * * *").expect("cron");
    let local = NaiveDate::from_ymd_opt(2027, 10, 31).and_then(|d| d.and_hms_opt(2, 30, 0)).expect("valid");
    assert_eq!(local_to_utc(local, berlin()), Some(instant("2027-10-31T00:30:00Z")));
    let first = next_after(&expr, instant("2027-10-30T12:00:00Z"), berlin()).expect("fire");
    assert_eq!(first, instant("2027-10-31T00:30:00Z"));
    // No second fire on the same local date: the next one is the following day.
    let second = next_after(&expr, first, berlin()).expect("fire");
    assert_eq!(second, instant("2027-11-01T01:30:00Z"));
}

#[test]
fn test4_utc_zone_has_no_dst_shift() {
    let expr = parse("30 2 * * *").expect("cron");
    let utc = resolve_zone("UTC").expect("zone");
    let first = next_after(&expr, instant("2027-03-27T12:00:00Z"), utc).expect("fire");
    assert_eq!(first, instant("2027-03-28T02:30:00Z"));
    let second = next_after(&expr, instant("2027-10-30T12:00:00Z"), utc).expect("fire");
    assert_eq!(second, instant("2027-10-31T02:30:00Z"));
    let local = NaiveDate::from_ymd_opt(2027, 3, 28).and_then(|d| d.and_hms_opt(2, 30, 0)).expect("valid");
    assert_eq!(local_to_utc(local, utc), Some(instant("2027-03-28T02:30:00Z")));
}
