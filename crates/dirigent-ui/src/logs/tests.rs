//! Native unit tests of the Logs viewer's pure logic. Acceptance tests 1 to 3 of TERM14 are the first three tests of
//! the section below; the browser checks 4 to 6 are not run here (no browser on this host).

use dirigent_types::{LogEntry, LogEvent, LogLevel};

use super::download::first_line_is_json;
use super::filter::{Filter, TextMatch, parse_text, query_string};
use super::list::{format_time, rendered_rows};
use super::{Debounce, Follow, LogsState, MAX_ENTRIES};

fn entry(seq: u64, level: LogLevel, message: &str) -> LogEntry {
    LogEntry {
        seq,
        time_ms: i64::try_from(seq).unwrap_or(0) * 1_000,
        level,
        target: "dirigent::test".to_owned(),
        message: message.to_owned(),
        fields: std::collections::BTreeMap::new(),
    }
}

// Acceptance test 1: the query string of level warn and text `db x`, and no `q` key for an empty filter.
#[test]
fn query_string_for_level_and_text() {
    let filter = Filter::new(Some(LogLevel::Warn), "db x");
    assert_eq!(query_string(&filter, None, 200).as_deref(), Some("level=warn&q=db%20x&limit=200"));
}

#[test]
fn empty_filter_builds_no_q_key() {
    let qs = query_string(&Filter::default(), None, 200).expect("empty filter is valid");
    assert_eq!(qs, "limit=200");
    assert!(!qs.contains("q="));
}

#[test]
fn since_is_sent_when_paging() {
    let qs = query_string(&Filter::default(), Some(41), 200).expect("valid");
    assert_eq!(qs, "since=41&limit=200");
}

#[test]
fn regex_text_is_applied_locally_and_not_sent() {
    let filter = Filter::new(None, "/db\\s+x/");
    assert!(matches!(filter.matcher.kind(), TextMatch::Regex(_)));
    assert_eq!(query_string(&filter, None, 200).as_deref(), Some("limit=200"));
    assert!(filter.matches(&entry(1, LogLevel::Info, "db  x ready")));
    assert!(!filter.matches(&entry(2, LogLevel::Info, "dbx")));
}

#[test]
fn invalid_regex_matches_nothing_and_sends_nothing() {
    let filter = Filter::new(None, "/(unclosed/");
    assert!(matches!(filter.matcher.kind(), TextMatch::Invalid(_)));
    assert_eq!(query_string(&filter, None, 200), None);
    assert!(!filter.matches(&entry(1, LogLevel::Error, "anything")));
}

#[test]
fn text_longer_than_the_cap_is_invalid() {
    let long = "a".repeat(super::filter::MAX_PATTERN_CHARS + 1);
    assert!(matches!(parse_text(&long), TextMatch::Invalid(_)));
    let at_cap = "a".repeat(super::filter::MAX_PATTERN_CHARS);
    assert!(matches!(parse_text(&at_cap), TextMatch::Literal(_)));
}

#[test]
fn text_filter_is_case_insensitive_and_checks_fields() {
    let mut e = entry(1, LogLevel::Info, "Connected to DB");
    e.fields.insert("host".to_owned(), "Primary".to_owned());
    assert!(Filter::new(None, "db").matches(&e));
    assert!(Filter::new(None, "primary").matches(&e));
    assert!(!Filter::new(None, "replica").matches(&e));
}

// Acceptance test 2: 10,000 entries in a 600 px viewport with 20 px rows render at most 60 rows (overscan included).
#[test]
fn ten_thousand_rows_render_at_most_sixty() {
    let top = rendered_rows(10_000, 0.0, 600.0);
    assert!(top.len() <= 60, "rendered {} rows", top.len());
    let middle = rendered_rows(10_000, 100_000.0, 600.0);
    assert!(middle.len() <= 60, "rendered {} rows", middle.len());
    assert!(middle.contains(&5_000));
}

// Acceptance test 3: an appended `info` entry while the filter is `error` is not added; an `error` entry is added.
#[test]
fn appended_entry_outside_the_level_filter_is_ignored() {
    let mut state =
        LogsState { open: true, filter: Filter::new(Some(LogLevel::Error), ""), ..LogsState::default() };
    state.apply_event(&LogEvent::Appended(entry(1, LogLevel::Info, "routine")));
    assert_eq!(state.entries, Vec::new());
    state.apply_event(&LogEvent::Appended(entry(2, LogLevel::Error, "boom")));
    assert_eq!(state.entries.len(), 1);
    assert_eq!(state.entries[0].seq, 2);
}

#[test]
fn appended_entry_is_ignored_while_the_viewer_is_closed() {
    let mut state = LogsState::default();
    state.apply_event(&LogEvent::Appended(entry(1, LogLevel::Error, "boom")));
    assert_eq!(state.entries, Vec::new());
}

#[test]
fn duplicate_or_older_live_entries_are_not_added_twice() {
    let mut state = LogsState { open: true, ..LogsState::default() };
    state.apply_event(&LogEvent::Appended(entry(5, LogLevel::Info, "a")));
    state.apply_event(&LogEvent::Appended(entry(5, LogLevel::Info, "a")));
    state.apply_event(&LogEvent::Appended(entry(4, LogLevel::Info, "old")));
    assert_eq!(state.entries.len(), 1);
}

#[test]
fn list_is_capped_at_ten_thousand_entries() {
    let mut state = LogsState { open: true, ..LogsState::default() };
    for seq in 1..=(MAX_ENTRIES as u64 + 5) {
        state.apply_event(&LogEvent::Appended(entry(seq, LogLevel::Info, "x")));
    }
    assert_eq!(state.entries.len(), MAX_ENTRIES);
    assert_eq!(state.entries[0].seq, 6, "the oldest five entries are dropped first");
}

#[test]
fn follow_tail_resumes_only_at_the_bottom() {
    assert_eq!(Follow::default(), Follow::Tail);
    assert!(!Follow::after_scroll(false).scrolls_on_append());
    assert_eq!(Follow::after_scroll(false), Follow::Paused);
    assert_eq!(Follow::after_scroll(true), Follow::Tail);
    assert!(Follow::Tail.scrolls_on_append());
    assert!(!Follow::Paused.scrolls_on_append());
}

#[test]
fn debounce_applies_only_the_latest_input() {
    let mut debounce = Debounce::default();
    let first = debounce.bump();
    let second = debounce.bump();
    assert!(!debounce.is_current(first));
    assert!(debounce.is_current(second));
}

#[test]
fn time_is_formatted_as_utc_clock() {
    assert_eq!(format_time(0), "00:00:00.000");
    assert_eq!(format_time(3_723_456), "01:02:03.456");
    assert_eq!(format_time(86_400_000 + 1), "00:00:00.001");
}

#[test]
fn download_first_line_must_be_json() {
    assert!(first_line_is_json("{\"seq\":1}\n{\"seq\":2}\n"));
    assert!(!first_line_is_json("not json\n"));
    assert!(!first_line_is_json(""));
}
