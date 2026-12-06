//! Native tests of the find engine (ED23 acceptance tests 2 to 5 and the edge cases of the section).

use dirigent_editor::buffer::Buffer;
use dirigent_editor::history::History;
use dirigent_editor::lines::Position;

use super::FindBar;
use super::search::{FindError, FindOptions, Progress, Search, replace_all_command};

fn run(buf: &Buffer, query: &str, options: FindOptions) -> Vec<(u32, u32, u32, u32)> {
    let mut search = Search::new(query, options, buf.revision()).expect("query compiles");
    while search.step(buf) == Progress::More {}
    search.matches().iter().map(|m| (m.start.line, m.start.col, m.end.line, m.end.col)).collect()
}

fn lit() -> FindOptions {
    FindOptions { case_sensitive: true, ..FindOptions::default() }
}

#[test]
fn find_foo_in_three_lines_gives_two_matches_and_enter_goes_to_the_second() {
    let buf = Buffer::from_text("foo one\nbar\nfoo two\n");
    assert_eq!(run(&buf, "foo", lit()), vec![(0, 0, 0, 3), (2, 0, 2, 3)]);
    let mut bar = FindBar::default();
    let mut search = Search::new("foo", lit(), buf.revision()).unwrap();
    while search.step(&buf) == Progress::More {}
    bar.set_matches(search.matches().to_vec(), Position { line: 0, col: 0 });
    let next = bar.next().unwrap();
    assert_eq!(next.start, Position { line: 2, col: 0 });
}

#[test]
fn replace_all_then_undo_restores_in_one_step() {
    let original = "foo a\nfoo b\nfoo c\n";
    let mut buf = Buffer::from_text(original);
    let mut history = History::new();
    let matches = {
        let mut s = Search::new("foo", lit(), buf.revision()).unwrap();
        while s.step(&buf) == Progress::More {}
        s.matches().to_vec()
    };
    let cmd = replace_all_command(&buf, &matches, "bar").expect("three matches");
    history.apply(&mut buf, cmd, 0).unwrap();
    assert_eq!(buf.to_text_body(), "bar a\nbar b\nbar c\n");
    assert_eq!(history.depth(), 1);
    history.undo(&mut buf).unwrap();
    assert_eq!(buf.to_text_body(), original);
    assert_eq!(history.depth(), 0);
}

#[test]
fn regex_option_matches_fo_plus_and_literal_mode_only_the_literal_text() {
    let buf = Buffer::from_text("fo+ foo fooo\n");
    let regex = FindOptions { regex: true, ..lit() };
    assert_eq!(run(&buf, "fo+", regex).len(), 3);
    assert_eq!(run(&buf, "fo+", lit()), vec![(0, 0, 0, 3)]);
}

#[test]
fn invalid_regex_gives_an_error_not_a_panic() {
    let opts = FindOptions { regex: true, ..lit() };
    assert!(matches!(Search::new("fo(", opts, 0), Err(FindError::InvalidRegex(_))));
}

#[test]
fn regex_over_the_size_limit_gives_an_error() {
    let opts = FindOptions { regex: true, ..lit() };
    assert!(matches!(Search::new("(?:\\w{1000}){1000}", opts, 0), Err(FindError::InvalidRegex(_))));
}

#[test]
fn empty_query_gives_no_matches_and_is_done_at_once() {
    let buf = Buffer::from_text("foo\n");
    let mut s = Search::new("", lit(), 0).unwrap();
    assert_eq!(s.step(&buf), Progress::Done);
    assert_eq!(s.matches().len(), 0);
}

#[test]
fn chunked_search_over_fifty_thousand_lines_yields_at_least_ten_times() {
    let mut text = String::new();
    for i in 0..50_000 {
        // Writing into a String cannot fail.
        let _ = std::fmt::Write::write_fmt(&mut text, format_args!("line {i} foo\n"));
    }
    let buf = Buffer::from_text(&text);
    let mut s = Search::new("foo", lit(), buf.revision()).unwrap();
    let mut yields = 0;
    while s.step(&buf) == Progress::More {
        yields += 1;
    }
    assert!(yields >= 10, "only {yields} yields");
    assert_eq!(s.matches().len(), 50_000);
}

#[test]
fn matches_across_multibyte_text_use_char_columns() {
    let buf = Buffer::from_text("é€ foo 😀 foo\n");
    assert_eq!(run(&buf, "foo", lit()), vec![(0, 3, 0, 6), (0, 9, 0, 12)]);
}

#[test]
fn crlf_buffer_matches_stop_before_the_terminator() {
    let buf = Buffer::from_text("foo\r\nbar foo\r\n");
    assert_eq!(run(&buf, "foo", lit()), vec![(0, 0, 0, 3), (1, 4, 1, 7)]);
    assert_eq!(run(&buf, "\\r", FindOptions { regex: true, ..lit() }), Vec::new());
}

#[test]
fn overlapping_text_is_matched_without_overlap() {
    let buf = Buffer::from_text("aaa\n");
    assert_eq!(run(&buf, "aa", lit()), vec![(0, 0, 0, 2)]);
}

#[test]
fn match_at_the_end_of_the_buffer_is_found() {
    let buf = Buffer::from_text("x\nend");
    assert_eq!(run(&buf, "end", lit()), vec![(1, 0, 1, 3)]);
}

#[test]
fn replacing_with_longer_and_shorter_text_shifts_later_matches_correctly() {
    let mut buf = Buffer::from_text("a foo b foo c\n");
    let mut history = History::new();
    let matches = {
        let mut s = Search::new("foo", lit(), buf.revision()).unwrap();
        while s.step(&buf) == Progress::More {}
        s.matches().to_vec()
    };
    let cmd = replace_all_command(&buf, &matches, "barbaz").unwrap();
    history.apply(&mut buf, cmd, 0).unwrap();
    assert_eq!(buf.to_text_body(), "a barbaz b barbaz c\n");
    let shorter = {
        let mut s = Search::new("barbaz", lit(), buf.revision()).unwrap();
        while s.step(&buf) == Progress::More {}
        s.matches().to_vec()
    };
    let cmd = replace_all_command(&buf, &shorter, "x").unwrap();
    history.apply(&mut buf, cmd, 0).unwrap();
    assert_eq!(buf.to_text_body(), "a x b x c\n");
}

#[test]
fn replacement_text_is_literal_even_with_regex_on() {
    let mut buf = Buffer::from_text("abc\n");
    let mut history = History::new();
    let opts = FindOptions { regex: true, ..lit() };
    let matches = {
        let mut s = Search::new("(b)", opts, buf.revision()).unwrap();
        while s.step(&buf) == Progress::More {}
        s.matches().to_vec()
    };
    let cmd = replace_all_command(&buf, &matches, "$1$1").unwrap();
    history.apply(&mut buf, cmd, 0).unwrap();
    assert_eq!(buf.to_text_body(), "a$1$1c\n");
}

#[test]
fn no_matches_gives_no_replace_command() {
    let buf = Buffer::from_text("abc\n");
    assert!(replace_all_command(&buf, &[], "x").is_none());
}
